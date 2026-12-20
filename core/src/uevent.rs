//! Charging event source for the default USB preference.
//!
//! Event-driven (no periodic polling): listen to the kernel's
//! `NETLINK_KOBJECT_UEVENT` multicast group and filter `power_supply`
//! battery/usb events. The daemon blocks in `poll()` on this socket together
//! with the control socket and signal pipe, so idle wakes stay at zero.

use std::fs;
use std::mem::size_of;
use std::os::unix::io::RawFd;

const BATTERY_STATUS_PATH: &str = "/sys/class/power_supply/battery/status";

pub struct ChargeEvents {
    fd: RawFd,
}

impl ChargeEvents {
    pub fn open() -> Option<Self> {
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                libc::NETLINK_KOBJECT_UEVENT,
            )
        };
        if fd < 0 {
            return None;
        }
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as u16;
        addr.nl_groups = 1; // KOBJ_UEVENT
        let rc = unsafe {
            libc::bind(
                fd,
                &addr as *const libc::sockaddr_nl as *const libc::sockaddr,
                size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            unsafe {
                libc::close(fd);
            }
            return None;
        }
        Some(ChargeEvents { fd })
    }

    pub fn fd(&self) -> RawFd {
        self.fd
    }

    /// Drain every queued uevent datagram. Returns true when at least one
    /// power_supply battery/usb event was seen in this batch.
    pub fn drain(&self) -> bool {
        let mut triggered = false;
        let mut buf = [0u8; 8192];
        loop {
            let n = unsafe {
                libc::recv(
                    self.fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n <= 0 {
                break;
            }
            let msg = String::from_utf8_lossy(&buf[..n as usize]);
            if uevent_relevant(&msg) {
                triggered = true;
            }
        }
        triggered
    }
}

impl Drop for ChargeEvents {
    fn drop(&mut self) {
        if self.fd >= 0 {
            unsafe {
                libc::close(self.fd);
            }
        }
    }
}

/// Only power_supply events for the battery or usb node are relevant.
pub fn uevent_relevant(msg: &str) -> bool {
    msg.contains("power_supply") && (msg.contains("battery") || msg.contains("usb"))
}

pub fn charging_from_status(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("Charging")
}

pub fn is_charging() -> bool {
    fs::read_to_string(BATTERY_STATUS_PATH)
        .map(|s| charging_from_status(&s))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_power_supply_battery_and_usb_events() {
        assert!(uevent_relevant(
            "change@/devices/virtual/power_supply/usb\0ACTION=change\0SUBSYSTEM=power_supply\0POWER_SUPPLY_NAME=usb"
        ));
        assert!(uevent_relevant(
            "change@/devices/virtual/power_supply/battery\0ACTION=change\0SUBSYSTEM=power_supply\0POWER_SUPPLY_NAME=battery"
        ));
        assert!(!uevent_relevant(
            "change@/devices/virtual/power_supply/ac\0ACTION=change\0SUBSYSTEM=power_supply\0POWER_SUPPLY_NAME=ac"
        ));
        assert!(!uevent_relevant("change@/devices/virtual/input/input3\0SUBSYSTEM=input"));
    }

    #[test]
    fn charging_status_matches_only_charging() {
        assert!(charging_from_status("Charging\n"));
        assert!(!charging_from_status("Discharging\n"));
        assert!(!charging_from_status("Not charging\n"));
        assert!(!charging_from_status("Full\n"));
        assert!(!charging_from_status(""));
    }
}
