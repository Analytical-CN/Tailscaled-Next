# Tailscaled Next

在 root 的 Android 上运行 Tailscale 守护进程，**不占用系统 VPN 槽位（无 VPN 图标）**；核心逻辑用 Rust 重写，WebUI 为自包含中文界面。

| 项 | 值 |
|---|---|
| 模块 ID | `tailscaled-next`（KernelSU 模块 ID 不允许空格，用户可见名称仍为 Tailscaled Next） |
| 版本 | `beta1001`（versionCode `1001`） |
| 作者 | Analytical_CN |
| 持久数据 | `/data/adb/tailscaled-next`（与旧 `kernelsu-tailscaled` 隔离） |
| 模块目录 | `/data/adb/modules/tailscaled-next` |
| 支持架构 | arm64-v8a（AArch64） |
| 引擎 | 内置 Android 兼容引擎 `1.106.5-kst2`；支持在 WebUI 手动更新官方引擎 |
| 许可 | BSD-3-Clause；第三方许可见 `LICENSE`、`NOTICE`、`Tailscale-LICENSE.txt` |

## 相比 kernelsu-tailscaled 的保留项

- 原生 TUN 模式（`--tun=tailscale0`），root 直接运行 tailscaled，没有 `VpnService`，状态栏无 VPN 图标。
- 中文 WebUI（默认中文，暗/亮跟随系统），访问官方 Tailscale 面板（`http://127.0.0.1:8088/`）。
- 手动更新引擎：检查官方最新版本 → 下载并校验 SHA-256 → 应用并自动回滚失败。
- 局域网模式：`auto` / `local` / `tailscale`，通过兼容引擎的 `KST_LOCAL_LAN_TUN` / `KST_LAN_MODE` 生效。
- 保留 `module.conf` 中旧模块字段：`MODE`、`TUN_NAME`、`LAN_MODE`、`TAILSCALE_PORT`、`WEB_LISTEN`、`SOCKS_LISTEN`、`CONTROL_PROXY`、`DEVICE_HOSTNAME`。
- 首次启动自动复用 `/data/adb/kernelsu-tailscaled/tailscaled.state`（复制，不改动旧数据）；旧模块身份/登录可直接接续。
- 日志脱敏、Taildrop、独立状态目录、不修改别的模块/系统路由。

## Next 特性

1. **Rust 核心 `nextd`**（约 0.6 MB 静态逻辑，无 shell 热路径）
   - 直接通过 unix socket 请求 tailscaled 本地 API，状态查询不再 fork 进程链：`status` 中位数约 11 ms（原版约 609 ms）。
   - 进程生命周期、web 面板、看门狗、登录恢复、引擎更新、日志读取都在一个进程内完成。
   - 事件驱动主循环：SIGCHLD 自管道 + 10 s 健康巡查（登录异常时 2 s），无高频轮询。
2. **直观状态结论**
   - 主界面只显示一句结论 + 原因（运行正常 / 登录已过期 / 登录助手恢复中 / 网络异常 / 服务未运行 / 正在启动等），不需要读英文诊断码。
   - 复杂检查（网卡地址、Peer 路由探测、配置、日志）收进「设置 → 详细诊断与日志」。
   - 首屏先用 localStorage 快照立即绘制，再异步刷新；WebUI 资源全部本地、无外链、无框架（约 47 KB）。
3. **登录过期自动静默恢复**
   - 检测到 `BackendState=NeedsLogin`（或设备密钥到期）时，守护自动获取登录链接并通知已就绪的登录助手进程，用其 WebView 中保存的账户会话自动重连（按 `microsoft → google → github` 顺序尝试，凭据页出现即自动切换到下一个，不填密码）；成功后自动清理、记录上次成功时间。
   - 失败有 15 s → 30 s → 60 s → 120 s → 240 s → 300 s 退避，3 次失败后提示用户打开登录助手手动认证一次。
   - `AuthURL` 不写入状态 JSON、不写日志；日志里的 URL/密钥/token 统一替换为占位符。
4. **连接稳定性 / 自愈**
   - tailscaled 异常退出：SIGCHLD 事件即时感知 + 1–60 s 指数退避重启。
   - web 面板消失：每 10 s 巡查（或操作时立即）拉起。
   - 状态读写分离；守护短暂异常时 `nextd status` 仍可读取 tailscaled 本地 API 给出准确结论。
5. **响应速度**
   - 打开面板：`web-ensure` 9–10 ms（面板已在运行）或约 40 ms（重启面板）；不再阻塞在多次 shell 状态查询上。
   - 重启命令：中位数约 0.36 s（原版约 1.13 s）；会话恢复 Running 的时间取决于 Tailscale 控制面握手（实测 9–15 s，新旧模块同量级，受网络影响，非本模块开销）。
6. **登录助手 APK**
   - `com.analyticalcn.tailscalednext`：一个可见 WebView（首次绑定/手动修复）+ 常驻低优先级前台服务（保存 cookie、接收守护广播、隐藏 1 px WebView 自动点击登录）。
   - 首次需要在桌面打开一次「Tailscaled Next 登录助手」并完成一次登录（Microsoft / Google / GitHub 均可，Apple 与 Passkey 不参与自动点击）；之后登录过期可由守护自动恢复（无需打开界面）。

## 首次使用 / 登录绑定

1. 在 KernelSU 管理器中安装 `Tailscaled-Next-beta1001.zip` 并重启（或使用 `scripts/deploy.sh` 直接热部署到设备）。
2. 打开模块 WebUI，确认状态为「运行正常」。若复用旧模块状态，设备名与 Tailscale IP 保持不变。
3. **绑定自动登录**（仅第一次）：在桌面打开「Tailscaled Next 登录助手」图标（或在 WebUI 点「打开登录助手」），在 WebView 中完成一次登录（Microsoft / Google / GitHub / Apple 等页面按钮均可手动选择；静默自动恢复支持 Microsoft / Google / GitHub）。登录成功后窗口自动关闭，系统会保留一条低优先级常驻通知「Tailscaled Next 登录助手 · 自动恢复已就绪」。
   - 小米/联想 ZUI 等 ROM 会拦截从 root/shell 自动拉起未在前台的组件（`ZuiAutoRunManager: isAllowStart not allow start callingPackage=com.android.shell`）。因此登录助手必须由用户在桌面手动打开一次来启动常驻服务；之后守护通过显式广播触发，不再需要启动组件。
   - 如果系统回收了登录助手进程（重启/清理后台后），后台自动恢复会失败并提示"登录助手未在后台运行"，再次打开一次登录助手即可。
4. 登录过期时：状态页会显示「登录已过期 → 正在自动恢复登录…」，成功后自动回到「运行正常」。

## 构建

需要：Linux 主机、devkit（Rust 1.100 + aarch64-linux-android target + NDK + JDK17 + Android build-tools）。

```sh
cd "Tailscaled Next/Tailscaled Next-src"
bash scripts/build.sh          # 产物 build/Tailscaled-Next-beta1001.zip
rust_env... ; (cd core && cargo test)      # Rust 单测 12 条
node --test tests/*.test.mjs               # WebUI/模块测试 13 条
```

`vendor/` 内的引擎载荷来自 `WayneShao/KernelSU-Tailscaled` v2.0.7 Release（`tailscale-arm64` / `tailscaled-arm64` / `hev-socks5-tunnel-linux-arm64`），SHA-256 与上游 `files/manifest.sha256` 一致。

## 部署与回滚

```sh
bash scripts/deploy.sh        # 推送、停用旧 kernelsu-tailscaled、安装新模块与登录助手、启动
bash scripts/rollback.sh      # 停止 Next，重新启用并启动 kernelsu-tailscaled
```

`deploy.sh` 不会删除旧模块的数据（`/data/adb/kernelsu-tailscaled` 与 `/data/adb/modules/kernelsu-tailscaled` 保留，只写 `disable` 文件）；新模块数据在 `/data/adb/tailscaled-next`。回滚后旧模块可继续使用原身份。

## 诊断与命令

```sh
M=/data/adb/modules/tailscaled-next/bin/nextd
$M status          # 快速状态 JSON（schemaVersion 3）
$M restart|start|stop|enable|disable|toggle
$M web-ensure      # 确保 127.0.0.1:8088 就绪并返回 JSON（url/ready/ms）
$M auth-retry      # 立即重试自动恢复登录
$M auth-open       # 尝试打开登录助手界面
$M auth-url        # 获取当前登录链接（JSON）
$M engine-status|engine-check|engine-prepare|engine-apply|engine-reset
$M logs            # 脱敏日志
$M diagnostics     # 详细诊断（慢路径，WebUI 设置页调用）
```

配置：`/data/adb/tailscaled-next/config/module.conf`（首次启动从内置模板复制）；局域网覆盖 `/data/adb/tailscaled-next/config/lan-mode`；Next 设置 `/data/adb/tailscaled-next/config/next-settings.json`（`autoAuth`）。

## 适用范围与限制（beta1001）

详见 `docs/scope.md`。要点：

- 目标设备：arm64 Android 16（Y700 TB322FC）KernelSU/SukiSU，root 权限；其它 Android 版本/机型未验证。
- `MODE=native` 完整支持；`MODE=userspace` 仅启动 `tailscaled --tun=userspace-networking` 与本地 SOCKS5（1055），不自动配置 hev-socks5-tunnel TUN 路由（较原版降级）。
- 登录助手依赖 WebView 保存的账户会话（静默重试顺序 Microsoft → Google → GitHub，不自动点击 Apple/Passkey）；首次绑定及进程被回收后需手动打开一次应用。ZUI/其它 ROM 的后台启动限制可能阻止从 root 自动拉起界面。
- 自动恢复依赖网络可达 `login.tailscale.com` 与对应登录服务；需要验证码/密码时不会自动填写凭据，会切换到下一个提供方或提示手动登录。
- 手动更新为官方引擎，默认不带本项目的 `KST_LOCAL_LAN_TUN` 兼容补丁（"自动/本地优先"局域网模式仅在引擎实现或兼容该开关时生效）；更新失败自动回滚，并可一键恢复内置兼容引擎。

## 目录结构

```
core/        Rust nextd（config/localapi/health/engine/status/daemon）
auth-app/    Android WebView 登录助手（Java，手工构建）
web/         静态中文 WebUI（index.html + app.js/logic.js/style.css）
scripts/     build.sh / deploy.sh / rollback.sh
tests/       node:test 静态与逻辑测试
vendor/      上游引擎二进制（SHA-256 锁定）
docs/        适用范围、验证记录
```

## 致谢与许可

- Tailscale 官方引擎与协议（BSD-3-Clause）
- [WayneShao/KernelSU-Tailscaled](https://github.com/WayneShao/KernelSU-Tailscaled)（本项目的兼容引擎、配置字段与产品思路来源）
- ryukora/Magisk-Tailscaled、ANASFANANI 等上游作者
- hev-socks5-tunnel（MIT，随包附带，用于兼容配置；beta1001 暂未接线用户空间 TUN）
- KernelSU / SukiSU WebUI 桥
