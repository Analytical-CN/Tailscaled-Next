#![recursion_limit = "512"]

mod adbd;
mod adbproxy;
mod config;
mod daemon;
mod engine;
mod health;
mod localapi;
mod pair;
mod paths;
mod probe;
mod status;
mod tunbridge;
mod uevent;
mod usbpref;
mod util;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    // Internal child mode: the userspace tunnel bridge re-executes this same
    // binary so the daemon can supervise/crash-isolate it without a second
    // target or deployment artifact.
    if cmd == "_tun-bridge" {
        return ExitCode::from(tunbridge::main_entry() as u8);
    }
    if cmd == "_adb-proxy" {
        let listen = args.get(1).and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
        let backend = args.get(2).and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
        if listen < 1024 || backend < 1024 || listen == backend {
            eprintln!("usage: nextd _adb-proxy <listen_port> <backend_port>");
            return ExitCode::from(2);
        }
        return ExitCode::from(adbproxy::run(listen, backend) as u8);
    }
    match cmd {
        "daemon" => {
            let boot = args.iter().any(|a| a == "--boot");
            ExitCode::from(daemon::run(boot) as u8)
        }
        "boot" => ExitCode::from(daemon::cli_boot() as u8),
        "status" | "status-json" => {
            let value = status::collect();
            if args.iter().any(|a| a == "--pretty") {
                util::print_stdout_line(&serde_json::to_string_pretty(&value).unwrap_or_default());
            } else {
                util::print_stdout_line(&value.to_string());
            }
            ExitCode::SUCCESS
        }
        "logs" => {
            util::print_stdout_raw(&status::collect_logs());
            ExitCode::SUCCESS
        }
        "diagnostics" => {
            util::print_stdout_raw(&status::diagnostics_report());
            ExitCode::SUCCESS
        }
        "engine-status" => {
            util::print_stdout_line(&engine::status_json().to_string());
            ExitCode::SUCCESS
        }
        "version" => {
            util::print_stdout_line(&paths::module_version());
            ExitCode::SUCCESS
        }
        "help" | "--help" | "-h" => {
            util::print_stdout_line("Tailscaled Next nextd\n\n用法: nextd <command>\n  status               快速状态 JSON\n  logs                 查看脱敏日志\n  diagnostics          详细诊断（较慢）\n  restart|start|stop   服务生命周期\n  enable|disable|toggle\n  web-ensure|web-restart\n  lan-auto|lan-local|lan-tailscale\n  auto-auth-on|auto-auth-off|auth-retry|auth-open|auth-url\n  adbd-on|adbd-off|adbd-port <port>\n  usb-pref             默认 USB 配置状态（JSON）\n  usb-default <none|mtp|ptp|midi|rndis>\n  engine-status|engine-check|engine-prepare|engine-apply\n  boot|shutdown|version");
            ExitCode::SUCCESS
        }
        other => {
            // Join all remaining args so two-word extras (e.g. `adb-grant allow <fp>`) work.
            let extra = if args.len() > 1 { Some(args[1..].join(" ")) } else { None };
            ExitCode::from(daemon::cli_command(other, extra.as_deref()) as u8)
        }
    }
}
