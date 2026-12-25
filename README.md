# Tailscaled Next

[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Android%20arm64%20%2F%20KernelSU-3ddc84.svg)
![Core](https://img.shields.io/badge/core-Rust%20nextd-dea584.svg)

**无 VPN 图标的 root Tailscale 模块。** Rust 控制面 + 中文 WebUI + 登录过期自动恢复。
在 KernelSU / SukiSU 环境下直接以 root 运行 `tailscaled`（原生 TUN），不注册 `VpnService`，状态栏没有 VPN 图标；登录过期时自动使用登录助手里保存的会话静默重连；`MODE=userspace` 由自研 Rust 转发桥接管 TUN 与 SOCKS5。

> 模块 ID：`tailscaled-next` · 版本：`beta1006` · 作者：[Analytical_CN](https://github.com/Analytical-CN) · 仅 arm64-v8a · [AGPL-3.0](LICENSE)
>
> 如果这个项目对你有帮助，希望你能支持作者继续开发（见文末「支持开发」）。

## 它是怎么工作的（诚实说明）

| 层 | 来源 | 说明 |
|---|---|---|
| 控制面（生命周期、状态聚合、看门狗、自愈、引擎更新、日志脱敏） | **本仓库 Rust 自研 `nextd`** | 直接通过 unix socket 调 tailscaled 本地 API，不再用 shell 热路径 |
| WebUI | **本仓库自研静态中文页面** | 无框架、无外链，约 80 KB，暗/亮主题 |
| 登录助手（可选） | **本仓库 Java 自研 APK** | WebView 保存登录会话，隐藏桌面入口，常驻低优先级前台服务，收到广播后静默完成 auth URL |
| 原生数据面 / TUN / WireGuard | **Tailscale 官方引擎 + WayneShao/KernelSU-Tailscaled 的 Android 兼容补丁（1.106.5-kst2）** | 原生模式复用上游 `tailscaled` 二进制的内建 TUN；原生数据面未重写 |
| 用户空间转发桥（`MODE=userspace`） | **本仓库 Rust 自研 `nextd _tun-bridge` 子模式**（同一二进制，smoltcp 0.12，0BSD） | 自建 TUN（默认 `tailscale0`，MTU 1280，本地地址 `100.100.100.1`），接管 `100.64.0.0/10`（table 52 / rule 5270 / metric 5），TCP 经 smoltcp 转本地 SOCKS5 `CONNECT`，UDP 走 `UDP ASSOCIATE`；随包不再包含 hev-socks5-tunnel；以子进程运行保留崩溃隔离 |

上游来源与许可见 [NOTICE](NOTICE)、[Tailscale-LICENSE.txt](Tailscale-LICENSE.txt)。

## 特性

- **无 VPN 图标**：root 直接运行原生 TUN，`--tun=tailscale0`，不占系统 VPN 槽位。
- **秒开 WebUI**：`status` p50 **11 ms**（旧模块 608 ms），`web-ensure` 9 ms，`web-restart` 40 ms；首屏先用本地快照绘制再刷新。
- **结论式状态页**：直接显示「运行正常 / 登录已过期 / 正在自动恢复登录… / 网络连接异常 / 服务未运行」及原因；并在连接信息里给出一行**问题归因**（网络 / DNS / 账号 / 引擎 / 配置 / ADB / 启动中 / 正常，基于 Health 原文与诊断项，匹配不了就标「未归类」不硬猜）；复杂检查收进「设置 → 详细诊断与日志」。
- **登录过期自动静默恢复**：支持 **Microsoft / Google / GitHub**（Apple、Passkey 不参与自动点击）；按提供方顺序尝试，遇到密码/邮箱输入页自动切换下一个，不会代填凭据；失败退避重试，全部失败才提示手动登录。每次恢复成功累计计数（`status.auth.successCount`），第 5 次成功后在 WebUI 自动弹出一次支持开发提示。
- **手动更新引擎**：检查官方最新版本 → 下载并 SHA-256/版本校验 → 原子切换 → 失败自动回滚；可一键恢复内置兼容引擎。
- **局域网模式**：`自动` / `本地优先` / `Tailscale` 三选一（依赖兼容引擎的 `KST_LOCAL_LAN_TUN` / `KST_LAN_MODE`）。
- **用户空间模式可用（Rust 转发桥）**：`MODE=userspace` 时 `tailscaled` 以 `--tun=userspace-networking --socks5-server` 运行，自研 `nextd _tun-bridge` 子进程建 TUN、把 `100.64.0.0/10` 路由（table 52，rule 5270，metric 5）接进来并在本地转成 SOCKS5 连接；桥退出自动删路由/网卡，崩溃由 `nextd` 看门狗 1–60 s 退避重启；配置改动可热切换模式（守护重载并重启运行时）。
- **尾网节点列表**：状态页列出 Tailnet 内其他设备（在线状态、尾网 IPv4、直连/中继节点、系统），可一键复制 IP；只读投影 `status.peers`，不写日志、不进缓存。
- **稳定与自愈**：SIGCHLD 事件驱动 + 健康巡查（稳态 10 s，重启/登录恢复等过渡态 1 s）；托管子进程统一固定工作目录为模块数据目录并注入可写的 `TS_LOGS_DIR`/`HOME`/`TMPDIR`（避免部分 ROM 以无效 cwd/TMPDIR 启动守护导致 Tailscale 日志初始化 panic）；登录助手被杀后守护按「存活进程广播 → root 直接拉起前台服务（带 auth_url）→ 广播后校验进程 → LoginActivity 兜底」自动重启，并每 5 分钟检查保活（被 ROM 拦截时退避 15 分钟），登录助手 APK 增加开机/更新后自启接收器；自动恢复登录 3 次失败后 5 分钟自动重试；tailscaled 后端卡在 Starting/NoState 或本地 API 不可用超过 60 s 自动重启（退避 60–600 s）；tailscaled 启动带 `TS_DISABLE_FEATURE=captiveportal`，跳过每次完整 netcheck 里阻塞 `Starting → Running` 的 HTTP 门户探测（不使用 Tailscale 的门户告警）；tailscaled 崩溃 1–60 s 退避重启；web 面板自动拉起；Android 无 `/etc/resolv.conf` 时自动关闭 `accept-dns`，不再误报网络异常。服务停止并发执行（全部子进程先 SIGTERM 再统一等待），重启命令约 0.3 s 内返回。
- **旧状态复用**：首次启动自动复制旧 `kernelsu-tailscaled` 的 `tailscaled.state`，沿用原节点身份与 IP；旧数据不删，可回滚。
- **维持 ADB 调试（可选，默认关闭）**：在 ADB 页开启后，守护让 adbd 固定在设定端口（默认 `5354`）TCP 监听；重启或系统停掉 adbd 后自动恢复（2–60 s 退避重试）；默认仍由系统弹窗授权，开启「仅特权（Tailscale）」静默调试后仅经本模块 Tailscale 地址进入的连接自动授权（可设长期/一次/关闭，见下）；关闭时清除端口并重启 adbd。
- **跨账号调试（ADB 页）**：分享方在 Tailscale 管理页（Machines → Share）手动分享本机，或在面板保存用户 API token（`tskey-api-`，Owner 级，最多 90 天，0600 存 `config/pair-token`，不写日志/状态）后一键「生成邀请链接」并复制、按邮箱发送、查看/撤销邀请；不保存 token 时用「打开分享页」在登录助手里手动复制。接受方把邀请链接或邀请码粘到面板「跨账号调试」卡，点「打开确认页」用登录助手一步打开邀请页，登录后点一次 Accept。OAuth client 不能创建设备分享邀请（Tailscale 拒绝：API token must be user-owned）。授权模式：`长期`（默认，自动追加公钥长期有效）/ `一次`（连接断开即从 `adb_keys` 精确删除该公钥并标已失效，需重新放行）/ `关闭`（恢复系统弹窗）；已授权主机列表可逐条撤销（只影响新连接，已建立连接需关闭「维持 ADB 调试」或重启 adbd 才断开）。
- **默认 USB 配置（ADB 页）**：直接读写系统 `UsbDeviceManager` 的默认 USB 偏好（与开发者选项「默认 USB 配置」同一项，`svc usb setScreenUnlockedFunctions` / `UsbManager.setScreenUnlockedFunctions`），可选仅充电 / 文件传输 MTP / 照片传输 PTP / MIDI / USB 网络共享 RNDIS（所选值同时保存到 `next-settings.json` 的 `usbDefault`）；由系统持久化并在插线解锁时应用；守护用 `NETLINK_KOBJECT_UEVENT` 监听 `power_supply` 的 battery/usb 事件，电池进入 `Charging` 时自动再应用一次已保存配置；守护启动与充电边沿重应用前，若系统 USB 调试开关（`adb_enabled`）被 ROM 明确清零则先恢复，再应用默认配置（仅当已保存 `usbDefault` 时；读不到开关状态不动作）。本模块不常驻轮询、不接管 configfs。
- **USB 调试与静默授权（ADB 页）**：系统 USB 调试总开关（`adb_enabled`）；三段式静默 USB 调试 `off / privileged / all`——`privileged` 仅让经本模块 Tailscale 地址的连接免弹窗（USB 与局域网仍弹系统确认），`all` 关闭 adbd 密钥认证（高风险，仅建议临时使用）；默认 `off` 沿用系统 RSA 授权弹窗。
- **隐藏登录助手**：默认无桌面图标、无最近任务；WebUI「打开登录助手」通过 root 显式启动；若 ROM 拦截后台拉起，会临时显示桌面图标兜底，打开后自动收起。

## 安装

1. 从 [Releases](https://github.com/Analytical-CN/Tailscaled-Next/releases/latest) 下载 `Tailscaled-Next-beta1006.zip`。
2. 在 KernelSU / SukiSU 管理器中刷入并重启（或直接用 `scripts/deploy.sh` 热部署到已连接设备）。
3. 模块内置 `update.json` 更新通道，KernelSU 管理器可直接检查更新；支持 KernelSU 热安装协议（`KSU_HAS_HOT_INSTALL=true`，YukiSU / SukiSU Ultra 等）的管理器刷入后会立即切换模块并重启守护，无需重启设备。其它管理器仍走「镜像到活动目录 + 立即启动」流程。
4. 旧 `kernelsu-tailscaled` 会被停止并标记 `disable`，其数据 `/data/adb/kernelsu-tailscaled` 保留；新数据在 `/data/adb/tailscaled-next`。

## 登录助手（自动恢复登录）

**首次使用需要绑定一次：**

1. 打开模块 WebUI → 状态页点「打开登录助手」。
   - 正常会直接弹出登录助手（无桌面图标）。
   - 若系统拦截后台拉起，会自动启用临时桌面图标「Tailscaled Next 登录助手」，从桌面点开即可；打开后图标自动隐藏。
2. 在登录窗口完成一次登录（Microsoft / Google / GitHub 均可；页面上的其他登录方式也可手动点击）。成功后窗口自动关闭，通知栏保留一条低优先级常驻通知「自动恢复已就绪」。
3. 之后 Tailscale 登录过期（`NeedsLogin` 或密钥到期）时，守护自动获取 auth URL → 向已运行的登录助手发广播 → 1 px 隐藏 WebView 用已保存会话完成登录并点击账号/保持登录确认 → 恢复 `Running`。

注意事项：

- 登录助手需要至少打开过一次以启动常驻前台服务（ZUI 等 ROM 会拦截 root 冷启动组件；助手用「常驻服务 + 显式广播」规避，并设置 `START_FOREGROUND` / `RUN_IN_BACKGROUND` / `RUN_ANY_IN_BACKGROUND` / `SYSTEM_ALERT_WINDOW` / `WAKE_LOCK` AppOps 与 Doze 白名单）。
- 静默认证期间助手持有时限性 `PARTIAL_WAKE_LOCK`，结束即释放。
- 重启设备或系统清理掉助手进程后，后台自动恢复会失败并提示；从 WebUI 再打开一次登录助手即可。
- 登录助手包含 WebView 保存的登录 cookie，属敏感数据；不收集、不上传。

## WebUI 页面

- **状态**：结论卡 + 原因 + 主操作（打开面板 / 重启 / 登录 / 启动；有「重启服务」时旁边提供「禁用服务」——停止 Tailscale 服务并取消开机自启，之后可点「启动服务」恢复）、自动恢复登录卡（状态胶囊 + 总开关 + 重试 / 打开助手 / 浏览器登录）、连接信息（设备名、tailnet、在线节点、密钥到期、局域网模式、引擎版本）。
- **引擎**：当前/内置/最新/待应用版本，检查更新、下载并校验、应用并重启、恢复内置引擎。
- **ADB**：USB 调试总开关（`adb_enabled`）、三段式静默 USB 调试（点选即应用，无独立应用按钮；关闭 / 仅特权（Tailscale）/ 一律允许，危险模式仍有确认）、默认 USB 配置（仅充电 / 照片传输 / 网络共享 / MIDI / 文件传输，点选即写入系统默认偏好）、维持 ADB 调试（开关 / 端口 / 连接命令复制）、跨账号调试（接受邀请链接/邀请码、授权模式长期/一次/关闭、已授权主机列表与撤销）。
- **设置**：局域网访问模式、详细诊断与日志（慢路径检查收在这里）、关于卡（版本、作者、支持开发亮色入口、GitHub、AGPL-3.0、致谢）。「支持开发」入口点开后是独立微信收款码弹层。页面服务控制已移除（重启/禁用服务在状态页主操作旁，禁用模块在 KernelSU 管理器中操作）。

## 命令与数据

```sh
M=/data/adb/modules/tailscaled-next/bin/nextd
$M status          # 快速状态 JSON（schemaVersion 3）
$M restart|start|stop|enable|disable|toggle
$M web-ensure      # 确保 127.0.0.1:8088 就绪并返回 JSON
$M auth-retry      # 立即重试自动恢复
$M auth-open       # 打开登录助手
$M auth-url        # 当前登录链接（JSON）
$M adbd-on|adbd-off
$M adbd-port <端口>  # 1024–65535；已开启时立即应用
$M adb-usb-on|adb-usb-off        # 系统 USB 调试总开关（adb_enabled）
$M adb-silent off|privileged|all # 静默调试三段：关闭 / 仅特权（Tailscale）/ 一律允许
$M adb-grant long|once|off       # Tailscale 来源 ADB 授权模式（默认 long）
$M adb-grant allow <fp>          # 重新放行已失效/已撤销的授权指纹
$M adb-revoke <fp>               # 撤销单条授权（删 adb_keys 行，只影响新连接）
$M adb-grants                    # 授权记录 JSON（脱敏，不含完整公钥）
$M pair-accept <url|code>        # 用登录助手打开设备分享邀请确认页
$M pair-share-open               # 用登录助手打开 Tailscale 管理页（手动分享）
$M pair-token-set <token|clear>  # 保存/清除用户 API token（tskey-api-，0600）
$M pair-share [email]            # 生成设备分享邀请（返回 inviteUrl，仅输出一次）
$M pair-invites                  # 列出本机邀请（不含 inviteUrl）
$M pair-revoke <inviteId>        # 撤销邀请
$M usb-pref        # 系统默认 USB 配置状态（JSON：default / current / connected）
$M usb-default <none|mtp|ptp|midi|rndis> # 写入系统默认 USB 配置
$M engine-status|engine-check|engine-prepare|engine-apply|engine-reset
$M logs            # 脱敏日志（含 tun-bridge.log）
$M diagnostics     # 详细诊断（慢路径）
```

数据目录 `/data/adb/tailscaled-next`：`tailscaled.state`、`config/module.conf`、`config/next-settings.json`、`config/lan-mode`、`config/pair-token`（可选用户 API token，0600）、`logs/`（`nextd.log` / `tailscaled.log` / `tun-bridge.log` / `web.log`）、`run/`、`engines/`、`engine-current` 等。配置文件格式与旧模块兼容；`status` 里 `diagnosis` 给出问题归因（`cause / label / summary / advice / evidence`），`peers` 给出尾网节点列表（`name / host / online / ipv4 / direct / relay / os / lastSeen`），`pair` 给出 `tokenReady`（是否已保存用户 API token，不回显 token），`userspaceTun` 字段给出桥的运行状态、TUN 名、路由与 PID，`adbd` 字段给出 `enabled / port / listening / state / pid / connectCommand / lastError` 以及 USB 调试/静默策略字段 `usbDebugging / silent / silentActive / proxyRunning / backendPort / secureOverride / autoAuthorized / lastAutoHost / lastAutoAt / policyError / grantMode / grants`（`grants` 为脱敏指纹列表 `fp/host/mode/state/addedAt/expiresAt`）。

## 维持 ADB 调试（可选，默认关闭）

在 WebUI「ADB → 维持 ADB 调试」打开开关，或使用命令：

```sh
$M adbd-on           # 开启维持，必要时设置 service.adb.tcp.port 并重启 adbd
$M adbd-port 5354    # 保存端口（1024–65535）；已开启时立即应用
$M adbd-off          # 关闭维持：清除 TCP 端口并重启 adbd
```

- 守护每 10 s 读 `/proc/net/tcp`、`/proc/net/tcp6` 判断目标端口是否在 LISTEN（不建连接、不额外起 shell）；未监听时按需 `setprop service.adb.tcp.port <端口>` 并执行 `setprop ctl.restart adbd`（服务被停用则以 `ctl.start adbd` 兜底），失败按 2–60 s 退避重试。
- 端口已在监听且属性一致时**不重启** adbd，开启开关通常不打断当前 adb 会话；改端口或从停用恢复会短暂重启 adbd，USB / 无线 adb 会自动重连。
- **授权边界（仅「维持 ADB 调试」本身）**：adbd 监听所有网络接口，默认访问受 adbd RSA 授权保护；不自动点授权弹窗、不执行无线调试配对（`adb pair`）。首次连接请在设备上点「允许」。静默授权由下方独立的「静默 USB 调试」三段开关控制，默认关闭。
- `status.adbd`：`{enabled, port, listening, state, pid, ipv4, connectCommand, lastError}` 及静默策略字段（见上文数据目录说明）；诊断项 `adbd-not-listening`（已开启但未监听，warning）、`adbd-listening-external`（未开启但端口被外部开启，info）与 `adb-silent-not-ready`（静默模式尚未生效，warning）。
- 与其它会修改 adbd 端口的脚本/模块共用时避免同时作为写者（会互相重启 adbd）。

## USB 调试与静默模式

WebUI「ADB」页提供两个独立开关（第二个是三段式，点选即应用）：

1. **USB 调试**（总开关，`switch`）：写系统 `Settings.Global.ADB_ENABLED`（`settings put global adb_enabled 1/0`），等同开发者选项里的 USB 调试开关。关闭会立即停止 `adbd` 并清除 `service.adb.tcp.port`，USB、无线与 Tailscale 上的 ADB 全部断开；`维持 ADB 调试` 在总开关关闭期间暂停。可在设备本机面板重新开启。
2. **静默 USB 调试**（三段式选择）：`off` / `privileged` / `all`。
   - `off`（默认）：沿用系统 adbd RSA 授权与确认弹窗；
   - `privileged`（仅特权，Tailscale）：只让**经过本模块 Tailscale 地址**（本地地址属于 `100.64.0.0/10`）进入的 ADB 连接免弹窗。实现：模块启动 `nextd _adb-proxy`，对外仍发布配置的 `adbdPort`（默认 5354），adbd 内部改监听 5355（若端口设为 5355 则内部用 5356）；代理在 ADB 握手中拦截 `AUTH(RSAPUBLICKEY)`，校验主机公钥格式（524 字节 Android 公钥）后追加到 `/data/misc/adb/adb_keys`，然后断开该连接；标准 adb 客户端会自动重连（~250 ms），用同一密钥签名认证，adbd 每次校验都会重读 `adb_keys`，因此不出现确认弹窗。USB 与局域网/其他地址的连接不经过该自动授权逻辑，仍走系统 RSA 弹窗。首次连接时 `adb connect` 可能先打印一次 `failed to authenticate`，随后自动重连成功。
   - `all`（一律允许）：通过 `resetprop -n ro.adb.secure 0` 后重启 adbd，关闭密钥认证；任意公钥从 USB 或网络连接都免弹窗直接进入 shell。安全风险最高，仅建议临时使用；关闭时恢复原始 `ro.adb.secure`（记录在 `config/adb-secure-orig`），总开关关闭或模块停用时也会恢复。重启后由守护首个 tick 重新应用。
- 选 `privileged` 会自动开启「维持 ADB 调试」（依赖 TCP 监听）；该模式下直接关闭「维持 ADB 调试」会被拒绝，需先把静默模式切回 `off`。切换模式会重启 adbd，现有 ADB 连接短暂断开并自动重连。
- 边界：不使用 UI 自动化/模拟点击、不做 `adb pair`、不读取其他应用密钥；仅对 **Tailscale 来源连接实际提交**的公钥做白名单追加；`TUN_NAME` 必须保持 `tailscale0`（Tailscale `ts-input` 链会丢弃从其他接口进入的 `100.64.0.0/10` 报文，见验证文档 §14）。仅支持 IPv4 Tailscale 地址；`MODE=userspace` 时入站尾网 ADB 本来就不可达。
- 已知：`all` 模式下由模块重启 adbd 后无认证生效；模块被强制杀死（`kill -9`）时 `ro.adb.secure` 不会自动恢复，需切回 `off` 或重启设备。`status.adbd.silentActive` 指示策略是否真正生效，`autoAuthorized` / `lastAutoHost` / `lastAutoAt` 来自 `run/adb-proxy.json`。

## 用户空间模式（Rust 转发桥）

在 `/data/adb/tailscaled-next/config/module.conf`（优先）或模块内 `tailscale/config/module.conf` 设置：

```ini
MODE=userspace
TUN_NAME=tailscale0
SOCKS_LISTEN=127.0.0.1:1055
```

保存后执行 `nextd restart`（或等守护下一轮巡查自动切换）：`tailscaled` 以 `--tun=userspace-networking --socks5-server=127.0.0.1:1055` 运行，`nextd _tun-bridge`（与守护同一二进制，子进程运行）创建 TUN、配置地址 `100.100.100.1/32` 与 MTU 1280，把 `100.64.0.0/10` 写入 table 52（rule 5270，metric 5）接管 Tailscale 地址段流量，并在本地经 SOCKS5 转发 TCP/UDP。桥退出会清理路由与网卡；桥崩溃由 `nextd` 自动重启并在状态页标记「转发桥未就绪」。`status` 的 `userspaceTun` 字段可直接查看运行状态。

> `TUN_NAME` 应保持默认 `tailscale0`。Tailscale 的 `ts-input` iptables 链包含 `-s 100.64.0.0/10 ! -i tailscale0 -j DROP`；若改成其他网卡名，桥写回的 SYN-ACK 与入站报文会被本机防火墙丢弃（实测连接停在对端重传 SYN）。

## 性能（实测，同机 Y700 / Android 16 / 双 Wi-Fi）

| 指标 | kernelsu-tailscaled 2.0.7 | Tailscaled Next |
|---|---:|---:|
| `status` p50 | 608.5 ms | **11 ms** |
| `web-restart` p50 | 939 ms | **40 ms** |
| 打开面板 `web-ensure` | 无等价快路径 | **9 ms** |
| `restart` 命令 p50 | 1126 ms（n=3） | **364 ms**（n=9） |
| 空载控制层进程 | 3（sh + 2×awk） | **1（nextd）** |
| 控制层 PSS / 120 s CPU | 3.1 MB / 27 ticks | **1.3–1.4 MB / 8 ticks** |

`restart` 后真正回到 `Running` 约 9–15 s，取决于 Tailscale 控制面握手，新旧模块同量级；稳态对照是 120 s 短窗，未做 30 min 长跑。

**服务重启 / 重连感知 / 稳态（2026-12-21，dev.8–dev.11，Y700 同机有限样本）**：`stop` 272→110–111 ms（并发 SIGTERM 全部子进程）；`restart` 295→270–295 ms 中位 271 ms（-8%，未达明显线；剩余主要是 tailscaled 自身 Go 启动 159–204 ms）；`status` 热态中位 37→12 ms（冷态 39 ms，TTL 缓存 `run/probe-cache.json` 免去每次 fork `settings`）；守护 60 s 空载窗 CPU 25→9 ticks、syscr 19,283→269、`runtime.json` 从每 10 s 重写变为 0 次；重连检测（tailscaled 切到 `Running` → 守护记录）由 2 s 降到同秒（≤1 s），WebUI 非稳态轮询 6→2 s、稳态 6→12 s。实际 tailscaled 控制面握手仍约 7–9 s（引擎内部未改）；60 s 单窗非 30 min 长跑，自动恢复登录与真机画面未端到端实测。

**重连本身（2026-12-21，dev.12–dev.13，Y700 同机）**：tailscaled 启动默认 `TS_DISABLE_FEATURE=captiveportal`，跳过 netcheck 里阻塞报告的 HTTP `generate_204` 门户探测（不使用 Tailscale 门户告警）。3 次 `restart` 从 `spawned tailscaled` 到 `backend -> Running` 均为 3 s（实测 19:09:25→28、19:09:30→33、19:09:34→37），改前同日基线为 7–9 s（18:34:05→14、18:35:07→16、18:41:04→13、18:43:31→38、18:48:53→18:49:01），约 **-60%**；`Starting -> Running` 在同一秒完成，日志无 `DetectCaptivePortal`、extensions 不含 captiveportal。剩余约 2 s 为控制面 TLS/RegisterReq/netmap RTT、159–212 ms 为引擎就绪。强制 `kill -9 tailscaled`：同秒记录退出、1 s 后重启、4 s 回到 Running（原有 SIGCHLD 路径，未变；dev.12 曾试探 pidfd 属重复机制，dev.13 已移除）。

用户空间转发桥（`MODE=userspace`）空闲稳态：30 s 采样 CPU ticks **0**、自愿上下文切换 **0**（优化前同条件 14 ticks / 5835 次），常驻内存约 4.5 MB；真实 tailscaled 下 TCP 与 UDP 均通过（DERP 中继路径吞吐波动大，不作数据面结论）。完整证据与限制见 [docs/verification-beta1001.md](docs/verification-beta1001.md)。

**转发桥瓶颈修复与复测（2026-12-19 晚–20 凌晨，`nextd _tun-bridge`）**：修复主循环在 smoltcp 可推进状态（待喂数据/待排空/CloseWait/Closed/TimeWait）下仍休眠到 60 s 定时器、应用侧 FIN 未半关闭上游 SOCKS 连接、TUN 写队列满时静默丢包，以及 SOCKS 写线程消费数据后不唤醒主循环导致上传在 32 KB 窗口边界停等 ~200 ms 四处缺陷。Y700 隔离基准（本机 TUN + 本机 SOCKS5，`performance` 调频，32 MiB 单流，n=24/方向）：下载中位 **0.170 s（约 189 MB/s，桥 CPU 17 ticks/32 MiB）**，上传中位 **0.048 s（约 667 MB/s，最大 0.057 s，0/24 超过 0.1 s）**；修复前上传 p75 0.257 s、最大 0.727 s（6/16 超过 0.1 s，窗口停在 528 B 等对端探针）。缓冲扫描（8/16/32/64/128 KB，每档 n=16 交错分块）显示下载中位 144→161→192→213→218 MB/s、上传中位 26→194→653→800→877 MB/s，属本地隔离上限而非端到端瓶颈。simpleperf（带符号构建）：桥进程 70–80% 周期在 kernel、24%/9% 在 libc，nextd 用户态仅 5.9%/11.3%（其中 smoltcp 校验和 3.4%/8.0%）；真实 tailscaled 端到端本轮因 DERP 中继（`hkg` 323–459 ms）无法取得有效吞吐，仅完成 userspace 模式功能性验证（`status=ok / userspaceTun.running=true`，经真实 tailscaled SOCKS 的 HTTP ping 返回 200，0.193 s；随后已恢复 native 模式）。完整证据见 [docs/verification-beta1001.md](docs/verification-beta1001.md) §14。

## 适用范围

详见 [docs/scope.md](docs/scope.md)。要点：Y700 TB322FC / Android 16 / SukiSU 实测；arm64 only；`MODE=native` 走官方引擎内建 TUN；`MODE=userspace` 由自研 Rust 桥接管 `100.64.0.0/10`（仅 IPv4；UDP 依赖 tailscaled 的 SOCKS5 `UDP ASSOCIATE` 支持）；手动更新的官方引擎不带本项目的 LAN 兼容补丁（失败自动回滚，可恢复内置引擎）；自动恢复依赖登录助手保存的会话与网络可达登录服务。

## 构建 / 开发

```sh
# 依赖：Rust 1.100 + aarch64-linux-android target + Android NDK + JDK17 + Android build-tools + Node
bash scripts/build.sh          # 产物 build/Tailscaled-Next-beta1006.zip
(cd core && cargo test)        # Rust 单测 40 条（控制面/生命周期/缓存/转发桥/ADB/USB/事件）
node --test tests/*.test.mjs   # WebUI/模块/多提供方/DNS/隐藏/品牌/转发桥/adbd/USB 调试/自动恢复合并/ADB 页/支持开发/自适应轮询/自愈/启动环境/标签平衡断言 50 条
bash scripts/deploy.sh         # 热部署到 USB 设备（默认 HA2A00BA）
bash scripts/rollback.sh       # 回滚到 kernelsu-tailscaled
```

`vendor/` 需要放置上游 v2.0.7 Release 的引擎文件（`tailscale-arm64`、`tailscaled-arm64` 与 `VERSION.txt`），SHA-256 记录在 `vendor/upstream-sha256.txt`（源码仓库不提交二进制）。用户空间转发桥与守护在同一 `core` 工程内编译为单个 `nextd` 二进制，由 `nextd _tun-bridge` 子进程模式运行（不再分发第二个二进制）。登录助手 APK 位于 `auth-app/`，用 `auth-app/build.sh` 手工构建（aapt2 + javac + d8 + apksigner，无 Gradle）。

## 关于

- **项目**：Tailscaled Next —— KernelSU / SukiSU 环境下的 root Tailscale 模块（无 VPN 图标、中文 WebUI、登录过期自动静默恢复、USB 调试与静默授权）。
- **作者**：Analytical_CN（[GitHub](https://github.com/Analytical-CN)）
- **仓库**：[Analytical-CN/Tailscaled-Next](https://github.com/Analytical-CN/Tailscaled-Next) · 问题反馈请到 [Issues](https://github.com/Analytical-CN/Tailscaled-Next/issues)，附机型和 Android 版本、模块版本、复现步骤与相关日志。
- **许可**：AGPL-3.0-only，第三方组件许可见 [NOTICE](NOTICE)。
- **隐私**：状态与配置仅保存在设备本地；不收集、不上传登录凭据或流量。

## 支持开发

如果 Tailscaled Next 对你有帮助，希望你能支持作者继续开发和维护。WebUI「设置 → 关于」卡里有一个亮绿色的「支持开发」入口，点开后是独立弹层与微信收款码，用另一台设备微信扫一扫即可。自动恢复登录每成功一次会计数，累计到第 5 次时面板会自动弹出一次支持开发提示。赞助完全自愿，不影响模块任何功能。

## 致谢

- [Tailscale](https://github.com/tailscale/tailscale)：daemon / CLI / 协议（BSD-3-Clause）
- [WayneShao/KernelSU-Tailscaled](https://github.com/WayneShao/KernelSU-Tailscaled)：Android 兼容引擎、配置字段与产品思路（BSD-3-Clause）
- [ryukora/Magisk-Tailscaled](https://github.com/ryukora/Magisk-Tailscaled)、ANASFANANI 等原作者
- [smoltcp](https://github.com/smoltcp-rs/smoltcp)：用户空间 TCP/IP 栈（0BSD）
- KernelSU / SukiSU 管理器

## 许可

本项目以 **AGPL-3.0-only** 发布，全文见 [LICENSE](LICENSE)。随包分发的第三方组件保留各自许可与版权声明，见 [NOTICE](NOTICE)。
