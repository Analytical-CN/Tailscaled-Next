# Tailscaled Next beta1006 — 适用范围与验收条件（版本化）

版本：`beta1006`（2026-12-23，基于 beta1001 的验证记录；新增断连自愈增强、启动环境归一化、USB 调试开关开机/充电恢复）。任何失败先对照本文判定。

## 1. 适用范围（已知支持与限制）

| 维度 | 声明 |
|---|---|
| 架构 | arm64-v8a（AArch64）Android，bionic；`bin/nextd`、内置引擎、登录助手 APK 均仅 arm64 |
| 系统 | Android 16（API 36），KernelSU / SukiSU root；参考设备 Lenovo Y700 TB322FC（实测机型） |
| 根管理器 | KernelSU 系（`/data/adb/ksu/bin/busybox`、`/data/adb/modules`、`webroot/`）；Magisk / APatch 未验证 |
| 网络模式 | `MODE=native` 完整支持（root TUN `tailscale0` + 兼容引擎 `TS_FORCE_LINUX_BIND_TO_DEVICE=true` + `KST_LOCAL_LAN_TUN/KST_LAN_MODE`）；`MODE=userspace` 起 `tailscaled --tun=userspace-networking --socks5-server` + 自研 Rust `nextd _tun-bridge` 子进程：自建 TUN `tailscale0`（MTU 1280，地址 100.100.100.1/32），把 `100.64.0.0/10` 写入 table 52（rule 5270，metric 5）并经本地 SOCKS5 转发 TCP（smoltcp 0.12）/ UDP（UDP ASSOCIATE） |
| 引擎 | 内置 1.106.5-kst2（带 Android dnsproxyd/接口发现/局域网重叠网段补丁）；手动更新官方引擎（≥ 内置版本）可用，官方引擎不保证 Android 补丁；失败自动回滚 |
| 状态目录 | `/data/adb/tailscaled-next`；首次启动仅在自身无 `tailscaled.state` 且 `/data/adb/kernelsu-tailscaled/tailscaled.state` 存在时复制一次（不移动、不删除旧数据） |
| 与旧模块共存 | 不允许两个使用同一节点身份的 tailscaled 并发：安装脚本会停止并 `disable` 旧的 `kernelsu-tailscaled`；回滚脚本会恢复它 |
| 登录自动恢复 | 需要：① 登录助手 APK 已安装且用户至少主动打开过一次（桌面图标或 WebUI 按钮），使其常驻前台服务存活；② WebView 中已保存有效的登录提供方会话（支持 Microsoft / Google / GitHub，按序尝试；不自动点击 Apple 与 Passkey；首次绑定后由 CookieManager 持久化）；③ 网络可达 Tailscale 与对应登录服务。遇到密码/邮箱/验证码/多因素认证页面时不自动填写凭据，自动切到下一个提供方，全部失败后转为提示手动登录 |
| 自动恢复限制 | 登录助手进程被系统杀死、设备重启后未再次打开登录助手时，后台自动恢复不可用（状态页会提示"登录助手未在后台运行"）；单次尝试超时 80 s（服务）/60 s（守护），3 次失败后停止自动重试并由用户手动打开登录助手；ZUI 等 ROM 阻止从 root 拉起未运行组件（已用常驻服务 + 显式广播规避，但首次启动需用户操作） |
| 状态查询 | 依赖 `tailscaled` 本地 unix socket `/localapi/v0/status`（失败时退回 CLI）；守护进程未运行时仍可只读查询 |
| 不宣称 | 不修改系统 DNS、不接管系统 VPN 槽位、不承诺重启后到 Running 的时延（由 Tailscale 控制面握手决定，实测 9–15 s）；不承诺省电百分比；不支持无障碍/屏幕交互自动化 |

## 2. 目标条件（本次验收锁定的条件）

- 设备：Y700 TB322FC，Android 16，USB `HA2A00BA`，SukiSU root，屏幕使用状态不影响只读测试。
- 状态：已从旧模块复制有效的 `tailscaled.state`（节点 `localhost-0.tailc0baf6.ts.net`，`100.115.103.14`），本地时间为 2026-12-19 17:30–17:45。
- 网络：双 Wi-Fi 在线（WHUT-DORM + 热点），Tailscale 控制面可达，健康字段为空。
- 命令路径：`/data/adb/modules/tailscaled-next/bin/nextd <cmd>` 由 root 执行（与 WebUI `ksu.exec` 同一执行身份）。
- 成功定义：命令退出码 0；`status` 返回合法 JSON 且 `schemaVersion=3`；操作后最终 `backendState=Running`（时延指标另计）；无崩溃/超时/状态残留。

## 3. 稳定性判定（beta1001）

- 目标条件：设备 Y700 TB322FC / Android 16 / 上述状态与网络。
- 适用范围：本文 §1（目标条件 ⊆ 适用范围：是）。
- 实际执行：Rust 单测 12/12；Node WebUI/模块测试 13/13；设备 `status/restart/web-ensure/web-restart/engine-check/engine-prepare/engine-apply/engine-reset/diagnostics/logs` 全部成功；`engine-apply`（官方 1.106.6）→ Running 成功，`engine-reset` → 内置 1.106.5 成功。
- 登录过期端到端自动恢复：2026-12-19 17:55–17:57 已在设备上实际发生并成功恢复（日志：NeedsLogin → 自动触发登录助手 → 首次 62s 超时 → 17:57:01 自动重试 → 17:57:29 backend Running / auto login recovered）。首次超时原因未定位，退避重试后成功。
- 结论：功能、性能与登录自动恢复端到端均已通过（单次事件样本）。


## 4. beta1001 补充（18:18 修订）

- 登录助手默认隐藏（无 MAIN/LAUNCHER）；从 WebUI「打开登录助手」由 `nextd` 用 `am start --user current -n pkg/.LoginActivity -a com.analyticalcn.tailscalednext.OPEN` 拉起。若 ROM 拦截后台 Activity 启动，守护会执行 `pm enable pkg/.LaunchAlias` 临时显示桌面图标（打开后 LoginActivity 自禁用别名恢复隐藏）；仍不可用时属适用范围外并给出手动提示。
- 已为登录助手配置 POST_NOTIFICATIONS + AppOps（START_FOREGROUND / RUN_IN_BACKGROUND / RUN_ANY_IN_BACKGROUND / SYSTEM_ALERT_WINDOW / WAKE_LOCK）+ deviceidle 白名单；静默认证期间持时限 120 s 的 PARTIAL_WAKE_LOCK。ZUI 对 root 冷启动组件的拦截不受这些豁免影响（实测）；仍需用户至少打开一次助手以启动常驻前台服务。
- 许可：项目代码及本仓库分发的登录助手/WebUI 为 AGPL-3.0-only；Tailscale 引擎（含修改版）为 BSD-3-Clause，hev-socks5-tunnel 为 MIT（上游 NOTICE 误写为 BSD-3-Clause，已按 hev 仓库 LICENSE 更正）；详见 NOTICE / Tailscale-LICENSE.txt。
- 原生数据面/TUN 未重写：复用 Tailscale 引擎；`MODE=userspace` 的 TUN→SOCKS5 转发桥为自研 Rust（`nextd _tun-bridge` 子进程模式，smoltcp 0.12 0BSD）。


## 5. 用户空间转发桥（Rust `nextd _tun-bridge`，2026-12-19 增补）

- 适用范围：`MODE=userspace`、Android arm64、root、`/dev/net/tun` 可用；IPv4 only（不处理 IPv6、ICMP、分片包）。仅接管 `100.64.0.0/10`（Tailscale 地址段与 MagicDNS），不接管默认路由/全网流量。
- 路由：写入 table 52（`100.64.0.0/10 dev <TUN_NAME> metric 5`），如无 `5270: from all lookup 52` 规则则添加；退出（SIGTERM/SIGINT）删除自己添加的路由与规则。若同前缀路由或目标 TUN 名已被占用则拒绝启动（不覆盖既有路由）。Android 的 per-network fwmark 规则（priority 10000+）会绕过 main 表，因此不能只写 main 表（实测 root `ip route get` 仍走 wlan1）。
- 数据通道：TCP 由 smoltcp 终止并逐一拨号本地 SOCKS5（`CONNECT`），每流 32 KB 收发缓冲，最多 32 并发流；UDP 按应用源端点建立 SOCKS5 `UDP ASSOCIATE`，回包按 SOCKS5 UDP 头还原 IPv4/UDP 包写回 TUN（单包 ≤ MTU 1280）；UDP 关联失败后 30 s 内不再重试。若 tailscaled 的 SOCKS5 服务不支持 `UDP ASSOCIATE`，仅 UDP 受影响，TCP 正常。
- 生命周期：由 `nextd` 以 `current_exe() _tun-bridge` 作为子进程拉起（同一二进制；配置经共享 `config::load()` 读取），就绪条件 = 子进程存活且 TUN 网卡存在；崩溃由看门狗按 1→60 s 退避重启；`status.userspaceTun` 显示 `running/pid/tun/route/routeMetric`，桥未运行时状态判定为 `degraded`（“转发桥未就绪”）并在诊断项报 `userspace-bridge-down`。模式切换（`MODE` 改动）由 tick 或 `restart` 重载配置后重启运行时。
- 清理：正常停止会删路由并关闭 TUN（接口与地址随 fd 关闭消失）；进程被 SIGKILL 时内核关闭 fd 也会销毁接口及 dev 路由，守护随后重启桥。
- 已真机验证（2026-12-19）：真实 tailscaled userspace 模式下 TCP（curl 访问尾网主机，44–124 ms）与 UDP（`UDP ASSOCIATE` 回显 `ECHO:` 成功）均可用；停/启清理、`kill -9` 子进程 1 s 内自愈、切回 native 无残留。
- 未验证：经由 `100.100.100.100:53` 的 MagicDNS 查询（系统 DNS 不经该 TUN；需应用显式向该地址发 UDP DNS）、长时间大流量吞吐、IPv6/ICMP/分片。
- 空闲行为：主循环阻塞在 `poll(TUN, eventfd)`，泵线程/拨号线程通过 eventfd 唤醒；无活跃流/定时器时不轮询（实测 30 s 空闲 0 ticks / 0 次自愿上下文切换）。


## 6. 维持 ADB 调试（可选，2026-12-19 增补）

- 适用范围：arm64 Android / root（KernelSU 系）；通过 `setprop service.adb.tcp.port` 与 `setprop ctl.restart|ctl.start adbd` 控制 adbd TCP 监听。默认关闭（`adbdKeep=false`），端口默认 5354（1024–65535）。
- 行为：启用后守护每 10 s 检查目标端口是否 LISTEN；未监听则设置属性并重启 adbd；失败按 2–60 s 退避并在 `status.adbd.state=failed` / `lastError` 暴露。关闭后清除 `service.adb.tcp.port` 并重启 adbd 停止 TCP 监听。该属性重启后不持久，由守护下次启动重新应用。端口已监听且属性一致时不重启 adbd。
- 授权边界：`off` 模式下 RSA 授权完全由 adbd 与 `/data/misc/adb/adb_keys` 管理（不写入密钥、不自动操作授权弹窗、不做 `adb pair`）；`privileged` 模式下仅对 Tailscale 来源自动追加其提交的公钥（见 §8），按 `adb-grant long|once|off` 管理生命周期，可逐条撤销；`all` 模式关闭 adbd 认证。adbd 监听所有接口，用户应只信任自己的调试机。
- 验证（Y700 TB322FC / Android 16）：`adbd-on` 在已监听时不重启（PID 不变）；`adbd-port` 5355↔5354 切换 2 s 内重启 adbd 并切换监听；`adbd-off` 清除属性并停止 TCP 监听；`setprop ctl.stop adbd` 模拟系统停用后 4.2 s 自动恢复并重连 USB adb；`adb connect 100.115.103.14:5354` 成功。
- 未验证：其它 ROM（荣耀 / vivo）上 `ctl.restart adbd` 与属性行为；长时间守护运行；系统关闭 USB 调试时的表现（预期进入 `failed` 退避）。


## 7. 转发桥事件循环修复与吞吐（2026-12-19 晚）

- 修复范围：`nextd _tun-bridge` 主循环唤醒条件（`can_drain/can_push/need_close/need_cleanup`）、应用 FIN→SOCKS 半关闭传播（`app_eof`）、TUN 写 `EAGAIN` 重试（`poll(POLLOUT,100ms)`）。协议、路由、安全边界不变。
- 隔离基准结果（Y700 TB322FC/Android 16/SukiSU，独立 `tsbench0` + `10.99.0.0/24` table 52，本机 SOCKS5 127.0.0.1，performance 调频，warm-up 后 3 次 32 MiB 单流）：下载 0.174 s 中位（~184 MB/s，17–18 ticks/32 MiB）；上传 0.049 s 中位（~658 MB/s，偶发 0.256 s）；64 KiB 上传关闭 1 ms；8 流下载 64 MiB/0.514 s（124 MB/s）、8 流上传 32 MiB/0.046 s。原始 `a218730` 在同基准下 32 MiB 下载 >60 s 未完成、上传 EOF 关闭挂起（1 MiB 数据 2 ms 收完后等待 3.1 s 或更久）。
- 测量限制：仅 Y700、单机隔离基准（不经 tailscaled/尾网）；样本 3 次/配置，未达 L2 的 ≥16 独立复制；绝对吞吐不代表真实 `userspace-networking` 端到端上限。真实 tailscaled userspace 路径本轮未复测。
- 遗留：32 MiB 上传偶发约 0.25 s 长尾（约 1/3–1/4 次数），根因未定位（疑 TCP 重传/调度）；不影响正确性（`bad=0`）。


## 8. USB 调试控制与三段式静默授权（2026-12-20 增补）

- 适用范围：arm64 Android / root（KernelSU/SukiSU）/ 原生模式（`privileged` 的 Tailscale 入站检测仅对 native `tailscale0` 有效）；IPv4 only。
- 开关语义：`USB 调试` 总开关＝系统 `Settings.Global.ADB_ENABLED`（关闭停 adbd 并清 `service.adb.tcp.port`，现有 `维持 ADB 调试` 暂停）；`静默 USB 调试` 为三段：`off`（默认，系统 RSA 弹窗）/ `privileged`（仅本地地址属于 `100.64.0.0/10` 的 Tailscale 入站连接免弹窗）/ `all`（`resetprop ro.adb.secure=0`，任意公钥免认证，高风险管理操作，切回/停用/退出时恢复原值）。
- `privileged` 机制：adbd 移到内部端口（5355，冲突时 5356），对外 `adbdPort` 由 `nextd _adb-proxy` 监听；代理只对 Tailscale 来源解析 ADB 握手，在 `AUTH(RSAPUBLICKEY)` 校验公钥（524 字节 Android 公钥 base64）并追加 `/data/misc/adb/adb_keys` 后关闭该连接，标准 adb 自动重连并签名通过；USB/LAN 保持透传与系统弹窗。不使用 UI 自动化/模拟点击/无线配对/读取其他应用密钥；公钥只在 Tailscale 连接实际提交时写入，去重、不记录完整公钥到状态/日志。
- 依赖与边界：`privileged` 自动启用 `维持 ADB 调试`，该模式下不允许直接关闭维持；`TUN_NAME` 必须为 `tailscale0`（`ts-input` 规则）；不保证 `MODE=userspace` 下入站尾网 ADB；`all` 若守护被 `kill -9` 不会自动恢复认证属性。
- 实测（Y700 TB322FC / Android 16 / SukiSU，2026-12-20）：三态切换状态字段一致；`privileged` 新密钥免弹窗自动授权（首次 `adb connect` 可能先报一次认证失败，随后自动重连成功）；`all` 新密钥直连成功；`off`/总开关关闭恢复 `ro.adb.secure=1`/5354/无代理；总开关关闭时 en=0、adbd 与端口清空。详见 verification §15。

- WebUI（2026-12-20）：设置页的自动恢复登录开关已合并进状态页自动恢复登录卡（状态胶囊 + 总开关 + 操作）；其余页面归属未变（服务控制、详细诊断与日志仍在设置页）。

- WebUI（2026-12-20 02:10）：新增第 4 页签「ADB」（USB 调试总开关 + 三段静默点选即应用 + 维持 ADB 调试）；设置页移除服务控制（状态页主操作在「重启服务」旁提供「禁用服务」，禁用模块交给管理器）。

- WebUI（2026-12-20 02:23）：四页签顺序调整为 状态 / 引擎 / ADB / 设置（ADB 在设置之前）。

- WebUI（2026-12-20 03:05）：设置页关于卡上方内嵌支持作者开发的微信收款码图片（`web/assets/donate-wechat.png`，点击全屏放大；自愿赞助不影响功能）；同时修复上一轮页签换位遗留的 section 嵌套错误。

- 热安装（2026-12-20）：支持 KernelSU 热安装协议。安装器导出 `KSU_HAS_HOT_INSTALL=true` 时，`customize.sh` 请求 `MODULE_HOT_INSTALL_REQUEST=true` / `MODULE_HOT_RUN_SCRIPT=hotinstall.sh`；管理器替换活动模块目录后运行 `hotinstall.sh` 停止旧 `nextd` 并启动新版本，无需重启。不导出该变量时保持原有手动镜像与启动流程。

- WebUI（2026-12-21）：设置页大收款码卡收成关于卡内「支持开发」亮色入口；二维码换成 CurrentFish 关于页同款 660×660 紧凑图（`web/assets/donate-wechat.png`），点入口打开独立弹层；`status.auth.successCount` 记录自动恢复成功次数，第 5 次时 WebUI 自动弹出一次支持开发提示（`localStorage` 每浏览器只提示一次）。

- 默认 USB 配置（2026-12-21 增补）：ADB 页通过系统 `UsbDeviceManager`/`UsbManager.setScreenUnlockedFunctions`（shell `svc usb setScreenUnlockedFunctions`）读取/写入系统「默认 USB 配置」，可选顺序（仅充电 `none`、照片传输 `ptp`、网络共享 `rndis`、MIDI `midi`、文件传输 `mtp`）；状态来自 `dumpsys usb` 的 `screen_unlocked_functions`、`current_functions`、`connected`。由系统按用户持久化并插线解锁应用；不读取/写入 configfs，不常驻轮询或锁定重写。`rndis` 仅写默认组合，实际 USB 共享仍需系统 Tethering 服务配合；`status` 快路径不调用 `dumpsys usb`。

- 默认 USB 配置充电重应用（2026-12-21 增补）：守护 `nextd` 以 `NETLINK_KOBJECT_UEVENT`（groups=1）监听 `power_supply` 的 battery/usb uevent，与监听 socket、信号管道一起 `poll`；检测到电池状态从非 Charging 变为 Charging（或守护启动时正在充电）时，在后台线程调用 `usbpref::apply_mode` 再应用一次配置值（仅使用 `next-settings.json` 中已保存的 `usbDefault`；未保存时跳过，避免擅自改变系统默认 USB 组合），写 `nextd.log`。`usb-default` 成功后持久化 `usbDefault`；`usb-pref` 增加 `configured`、`chargeReapply`。无常驻轮询、无 configfs 改写。

- 性能优化（2026-12-21）：服务停止并发化（`stop_all_components` 先全部 SIGTERM，再统一 5 ms 轮询等各自宽限期，超时单独 SIGKILL）；重启/登录恢复等过渡态 `tick` 间隔 1 s（稳态保持 10 s）；`auth_success/auth_fail` 先落盘再异步广播 STOP；WebUI 自适应轮询（`ok/stopped/disabled` 12 s，其余状态 2 s，隐藏暂停）。`nextd status` 慢探测 TTL 缓存于 `run/probe-cache.json`（USB 开关 30 s、登录助手 60 s、引擎 60 s、prefs 15 s），守护控制命令成功后清空；prefs 经 `status_prefs_from` 只缓存状态快照字段（不含私有节点/锁密钥），缓存 schema v2 忽略旧文件；`adbd_tick` 稳态用缓存 PID 快路径；`runtime.json` 仅内容变化时写入；DNS 自愈 prefs 查询 60 s 节流；登录助手包扫描 30 s 缓存。
- 性能实测（2026-12-21，Y700 / Android 16 / 同机小样本，非 30 min 长跑）：`stop` 272→110–111 ms；`restart` 295→270–295 ms（中位 271 ms，剩余受 tailscaled 自身启动 159–204 ms 主导）；`status` 热态 37→12 ms 中位、冷态 39 ms；守护 60 s 空载窗 CPU 25→9 ticks、syscr 19,283→269、`runtime.json` 重写 6→0 次；重连检测由 2 s 降至 ≤1 s（与 tailscaled 状态切换同秒），WebUI 非稳态轮询 6→2 s、稳态 6→12 s。实际 tailscaled 控制面握手仍约 7–9 s；自动恢复登录与真机画面未端到端实测。
- 重连恢复加速（2026-12-21 二轮，dev.12–13）：`service_env` 为 tailscaled 设置 `TS_DISABLE_FEATURE=captiveportal`，跳过 netcheck 中 `GET http://controlplane.tailscale.com/generate_204` 的门户探测及其 `<-captivePortalDone` 等待（不使用 Tailscale 门户告警，系统连通性检查保留）。实测 Y700：3 次 `restart` 的 `spawned tailscaled`→`backend -> Running` 均 3 s，改前同日 7–9 s（约 -60%）；剩余约 2 s 控制面 RTT、159–212 ms 引擎就绪。dev.12 试验的 pidfd 监听与既有 SIGCHLD 管道重复、无额外收益，dev.13 已移除（`kill -9 tailscaled` 仍为同秒发现、1 s 重启、4 s 回 Running）。

- 断连自愈增强（2026-12-21）：登录助手进程/服务被 ROM（荣耀 MagicOS 等）杀掉后，`start_helper` 依次尝试存活进程 TRIGGER 广播 → root `am start-foreground-service -n pkg/.SilentAuthService --es auth_url ... --es providers ...` 并轮询 pidof 校验 → 再次广播并等待进程 → `LoginActivity`（带 auth_url，auto.js 有已存 cookie 时自动完成并关闭）兜底；守护 `ensure_helper_service` 每 300 s 检查助手存活并在被杀时自动拉起（ROM 拦截组件启动时退避 900 s 并记日志）；`AuthReceiver` 在服务实例为空时自行 `startForegroundService`，助手 APK 新增 `BootReceiver`（BOOT_COMPLETED / MY_PACKAGE_REPLACED）；自动恢复登录在 `failed`（3 次失败）后每 300 s 自动重新尝试；`maybe_restart_stuck_backend` 在 tailscaled 后端持续 60 s 处于 Starting/NoState 或本地 API 不可用时重启 tailscaled（退避 60→600 s）。`auto.js` 页面轮询 500/400→250/200 ms。

- 启动环境归一化（2026-12-21）：`escaped_command` 为所有托管子进程设置 `current_dir=<data>` 并注入 `TS_LOGS_DIR=<data>/logs`、`HOME=<data>`、`TMPDIR=<data>/run/tmp`（目录自动创建）；`run()` 启动时同样归一化守护自身 cwd 与环境。修复模块管理器以已删除工作目录 / 无效 TMPDIR / 无 HOME 启动 `nextd` 时 Tailscale `logpolicy.LogsDir` 触发 `panic: no safe place found to store log state`、tailscaled 永不就绪的问题（荣耀 PPG-AN00 MagicOS 实测）。

- USB 偏好保留 ADB（2026-12-21 增补）：`usbpref::apply_mode` 应用前检测当前组合是否含 `adb`；若应用后当前组合丢失 ADB 且 `adb_enabled=1`，通过 `svc usb setFunctions <mode>,adb`（`none` 为 `adb`）恢复当前组合，不改写保存的默认偏好。热部署 `lib/deploy-device.sh` 等待旧 `nextd` 退出释放 flock 后再以 `setsid` 启动新守护。

- USB 调试开关恢复（2026-12-23，beta1006）：`reapply_usb_default_on_charge` 在重应用默认 USB 配置前，若 `adbd::usb_enabled()` 明确返回 `Some(false)`（ROM 重启清零 `adb_enabled`），先 `set_usb_enabled(true)` 再 `usbpref::apply_mode`（顺序不可反，`apply_mode` 仅在 `adb_enabled=1` 时补 ADB 接口）；`run_loop` 启动时无条件调用一次（不再只在充电时），覆盖不充电开机；护栏为已保存 `usbDefault` 非空，读不到开关状态不动作。代价：用户主动关闭 USB 调试后，只要设备启动或开始充电且曾保存过默认 USB 配置，会被重新打开。Y700 dev.3 实测日志 `charging event (startup): re-applying default USB preference mtp` → `charging re-apply ok: mtp`。

- 尾网节点列表（2026-12-23，beta1007-dev.1）：`status.peers` 从 Tailscale 本地状态 `Peer` 投影（`name/host/online/ipv4/direct/relay/os/lastSeen`；在线在前、名称升序；`CurAddr` 非空记为直连），WebUI 状态页「尾网节点」卡渲染并支持复制 IP；字段只用 `textContent` 写入 DOM；不进 `probe-cache.json`、不写 `nextd.log`。

- 问题归因诊断（2026-12-23，beta1007-dev.2）：`status.diagnosis` 为纯函数归类（`cause` 取 ok/network/dns/account/engine/config/adb/starting/unknown/none，附 `label/summary/advice/evidence`），不主动探测网络；顺序为配置 → 引擎（守护/进程/API/网卡/转发桥/引擎无效）→ DNS（`lookup`、`no such host`、`server misbehaving`、`name resolution`）→ 网络（`health_is_network` 关键词 + `x509`、`intercepted`、`connection refused`、`controlplane`）→ 账号（`NeedsLogin`/密钥过期/待审批）→ 启动中 → ADB → 未归类；`ok/stopped/disabled` 不算故障。局限：依赖 Tailscale Health 文案，文案大改时可能退化为「未归类」；`Starting/NoState` 且无 Health 时归「启动中」而非网络。

- 跨账号调试与授权生命周期（2026-12-25，dev 实现）：`status.adbd` 新增 `grantMode`（`long|once|off`，默认 `long`）与 `grants`（`fp/host/mode/state/addedAt/expiresAt`，`fp` 为公钥 token 的 sha256 前 12 位十六进制，不回显完整公钥）。`once`：首次 `AUTH(RSAPUBLICKEY)` 追加后记 `pending`，对端重连时转 `active`，对端连接全部关闭时从 `/data/misc/adb/adb_keys` 原地截断删行并标 `used`，之后同一指纹再提交直接拒绝（需 `adb-grant allow <fp>` 或切回 `long`）；`pending` 超过 15 s 未转 `active` 由守护每 30 s 清理。`off`：不拦截，Tailscale 来源 AUTH 原样转发给 adbd，恢复系统 RSA 弹窗。`adb-revoke <fp>` 删行并标 `revoked`（只影响新连接，已建立连接需 `adbd-off`/重启 adbd 才断开）。记录存 `run/adb-grants.json`（0600），守护与代理用 `run/adb-grants.lock` flock 串行。`silent=all` 时 adbd 不认证，grants 不生效（面板提示）。
- 接受邀请（`pair-accept <url|code>`）：只接受 `https://login.tailscale.com/admin/invite/...` 或纯邀请码；经 `open_login_url` 用登录助手 `LoginActivity` 打开（`--ez pair true` 不注入 auto.js，用户手动点 Accept 后关闭），`auto.js` 的 `maybeDone` 同时对 `/admin/invite` 路径豁免。分享方不存任何 Tailscale API 凭据，仍在 Tailscale 管理页（Machines → Share）手动分享；OAuth client 创建 device-invite 实测被 Tailscale 拒绝（`API access token must be user-owned`）。`status` 无 pair 凭据字段，`inviteUrl` 不落日志/status。
- 分享侧邀请（2026-12-25，dev 实现）：`pair-token-set <tskey-api-…|clear>` 将用户 API token 存 `config/pair-token`（0600，不写日志/状态）；`pair-share [email]` 通过 `GET /tailnet/-/devices` 按本机 `Self.PublicKey` 匹配 deviceID 后 `POST /device/{id}/device-invites`（body `[{"email":…}]` 或 `[{}]`），`inviteUrl` 只在 stdout 返回一次、不落日志/状态/缓存；`pair-invites` 列出邀请（不含 inviteUrl）；`pair-revoke <id>` 调 `DELETE /device-invites/{id}`（204，已接受的分享可能仍需管理页 Revoke）；`pair-share-open` 用登录助手打开 `admin/machines`（`--ez pair true` 不注入 auto.js）。token 经 `curl --config -` 的 stdin 传递，不进 argv；`status.pair.tokenReady` 只暴露是否已保存。OAuth client 创建设备分享邀请实测被拒（`400 API access token must be user-owned`）。
