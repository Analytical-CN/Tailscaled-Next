# Changelog

本文件记录每个版本的变更内容与升级注意事项。安装与使用说明见 README，版本演进摘要见各节。

## beta1001 — 2026-12-19

首个公开版本（versionCode `1001`，模块 ID `tailscaled-next`，作者 Analytical_CN，AGPL-3.0-only）。

### 核心（Rust `nextd`）

- 新增 Rust 控制守护与 CLI：unix socket 直连 tailscaled 本地 API 聚合状态；管理 tailscaled / web 子进程；SIGCHLD 事件 + 10 s 健康巡查；tailscaled 崩溃 1–60 s 指数退避重启；web 面板看门狗。
- 状态聚合与结论判定：`ok / stopped / disabled / starting / needs-login / login-expired / needs-machine-auth / network-issue / degraded / daemon-down`。
- 引擎管理：`engine-check / engine-prepare / engine-apply / engine-reset`，含官方 tarball SHA-256 与版本校验、状态备份、失败自动回滚。
- 日志脱敏与 512 KB 截断轮转；`AuthURL` 与密钥/token 不进入状态输出与日志。

### 登录恢复

- 新增独立登录助手 APK（`com.analyticalcn.tailscalednext`）：可见 WebView 绑定 + 常驻低优先级前台服务 + 1 px 隐藏 WebView 自动完成 auth URL。
- 静默登录支持 **Microsoft / Google / GitHub**（默认顺序 `microsoft → google → github`）；遇到密码/邮箱/用户名输入页即判定该提供方无会话并切换下一个，不自动填写凭据；全部失败回到手动提示。Apple 与 Passkey 不参与自动点击。
- 登录失效自动恢复状态机：尝试中/冷却/失败（3 次后停自动），退避 15→30→60→120→240→300 s；恢复成功后记录 `lastSuccessAt`；`auth-retry` 可手动重置。
- 隐藏助手（参考 dualwifi 做法）：默认无桌面图标、无最近任务、组件带 `DUMP` 权限；`LoginActivity` 通过自定义 action `com.analyticalcn.tailscalednext.OPEN` 启动；若 ROM 拦截后台拉起，守护会临时启用桌面别名图标兜底，打开后自动收起。
- 系统豁免：安装/守护自动授予 `POST_NOTIFICATIONS`，设置 AppOps `START_FOREGROUND / RUN_IN_BACKGROUND / RUN_ANY_IN_BACKGROUND / SYSTEM_ALERT_WINDOW / WAKE_LOCK` 并加入 `deviceidle` 白名单；静默认证期间持时限性 `PARTIAL_WAKE_LOCK`。

### 界面

- 全新自研中文 WebUI（纯静态、无框架、无外链，约 47 KB）：状态 / 引擎 / 设置三页；暗/亮跟随系统；首屏 localStorage 快照立即绘制。
- 顶栏突出显示模块版本、作者 Analytical_CN 与 `Rust` 徽标。
- 关于卡按 dualwifi 风格重写（hero 品牌缩略图 + 开发者 + 项目信息 + 致谢 + 说明），使用与 WebUI 左上角相同的盾牌图标；链接包含 GitHub 仓库、Issues、AGPL-3.0 许可。
- 登录助手使用与关于页相同的盾牌缩略图（自适应应用图标、通知图标、登录窗口顶栏）。
- 登录助手标题与 WebUI 文案完成去 Microsoft 化（"完成登录后将自动返回" / "登录一次，保存会话以便以后自动恢复"）；支持提供方在设置说明中列出。

### 修复

- 修复子进程 stdout/stderr 管道未排空导致 tailscaled 写日志阻塞、启动耗时拖到 10 s+ 的问题（改为拉起读取线程并落盘）。
- 修复首次启动路径漏迁移旧 `tailscaled.state` 的问题；迁移移入 `spawn_tailscaled` 入口，复用原节点身份。
- 修复重新认证后 `CorpDNS=true` 且 Android 无 `/etc/resolv.conf` 导致的「网络连接异常」误报：此类 Health 视为 Android 预期提示（info），并在 `Running ∧ corpDNS=true ∧ 无 /etc/resolv.conf` 时自动执行 `tailscale set --accept-dns=false` 自愈。
- 修复登录链接获取仅依赖 CLI stdout 缓冲的问题：改为轮询本地 API 的 `AuthURL` 并落盘 0600。
- 兼容含空格工程路径的 APK 构建（javac/d8 改为 bash 数组传参）。

### 用户空间转发桥（`MODE=userspace`，Rust 自研）

- 新增 Rust 转发桥（smoltcp 0.12 0BSD；集成后作为 `nextd _tun-bridge` 子进程模式，与守护同一二进制）：自建 TUN（默认 `tailscale0`，MTU 1280，地址 `100.100.100.1/32`），写入 table 52 路由 `100.64.0.0/10 metric 5`（必要时添加 rule 5270 lookup 52；适配 Android per-network fwmark 规则绕过 main 表的行为），SIGTERM/SIGINT 时删除路由/规则并关闭 TUN。
- TCP：smoltcp `any_ip` 透明接收任意目的地址（按新 SYN 为每条流建监听 socket），32 KB 缓冲、最多 32 并发流，逐流转本地 SOCKS5 `CONNECT`；UDP：按应用源端点建立 SOCKS5 `UDP ASSOCIATE`，组装 SOCKS5 UDP 头并经 TUN 写回原始 IPv4/UDP 回包。
- `nextd` 集成：启动/停止/看门狗/就绪探测（防既有同网卡误判）、崩溃退避重启、`userspaceTun` 状态字段、诊断项 `userspace-bridge-down`、`tun-bridge.log`、`MODE` 变更热切换（`restart`/`dispatch` 先重载配置，tick 检测模式变化并重启运行时）。
- 移除随包的 `hev-socks5-tunnel` 二进制、YAML 与致谢；构建/安装/测试/文档同步更新。
- **集成度**：桥并入 `nextd` 单二进制（`nextd _tun-bridge` 子进程，保留崩溃隔离与看门狗），直接复用 `config::load()` 与路由常量（`status.userspaceTun` 同源）；模块 `bin/` 从 4 个文件减为 3 个，Rust 产物 1,048,928 → 726,112 字节（−31%）。
- **性能**：主循环从 5 ms 固定轮询改为 `poll(TUN, eventfd)` 事件驱动（泵线程、拨号线程在数据/结果到达时 eventfd 唤醒；信号处理不设 `SA_RESTART` 保证立即退出），并复用入站/接收缓冲；空闲 30 s 从 14 ticks / 5835 次自愿上下文切换降为 **0 ticks / 0 次**。
- **修复**：事件驱动版空闲后首个新连接被误杀——循环在 `poll` 返回后仍使用睡眠前的时间戳，导致新流 `created_ms` 被回填、下一轮即被判“拨号超时”并复位；改为 `poll` 返回后刷新时间戳（真机 25 s/35 s 空闲后 10/10 连接成功，UDP 与自愈复测通过）。

### 维持 ADB 调试（可选，默认关闭）

- 新增可选的 adbd TCP 维持：命令 `adbd-on / adbd-off / adbd-port <端口>` 与 WebUI 设置页卡片；配置保存在 `next-settings.json`（`adbdKeep` 默认 false、`adbdPort` 默认 5354，范围 1024–65535）。
- 守护每 10 s 读 `/proc/net/tcp{,6}` 判断监听（不建连接、不额外起 shell）；未监听时按需 `setprop service.adb.tcp.port <端口>` 并 `setprop ctl.restart adbd`（停用回落 `ctl.start adbd`），失败 2–60 s 退避重试；关闭时清除端口并重启 adbd 移除 TCP 监听。
- 已在目标端口监听且属性一致时不重启 adbd；PID 缓存在 `runtime.json` 供状态查询，`status` 新增 `adbd{enabled,port,listening,state,pid,ipv4,connectCommand,lastError}`，诊断项 `adbd-not-listening` / `adbd-listening-external`。
- 授权边界：不改 `adb_keys`、不自动点授权弹窗、不执行 `adb pair`；首次连接仍需系统 RSA 授权。不要与其它修改 adbd 端口的脚本同时作为写者。
- 已知限制：Y700 实测；其它 ROM 的 `ctl.restart adbd` 行为未验证；系统关闭 USB 调试或拦截属性写入时进入 `failed` 退避。

### 用户空间转发桥事件循环修复与吞吐（2026-12-19 晚）

- 修复主循环 `poll` 超时遗漏：新增 `can_drain`（smoltcp 可读且通道可写）、`can_push`（待推送远端数据且发送缓冲有空）、`need_close`（CloseWait 待半关闭处理）、`need_cleanup`（Closed/TimeWait）唤醒条件；此前在数据收完/FIN 到达后循环可休眠到最长 60 s（keep-alive）定时器，表现为上传 EOF 卡 3–11 s 甚至不返回、下载挂起。
- 修复应用侧 FIN 未传播：`app_eof` 在 smoltcp 进入 CloseWait 且接收缓冲排空后丢弃 `out_tx`，让 pump 写线程排空队列并 `shutdown(SHUT_WR)` 到 SOCKS 上游，上游 EOF 再回传 FIN 给应用（半关闭语义）。
- 修复 `write_packet` 在 TUN 写队列满（`EAGAIN`）时当作成功静默丢包：改为 `poll(POLLOUT)` 100 ms 重试，超时返回错误由调用方处理，避免 smoltcp 误以为已发送导致 RTO 重传或丢 FIN/ACK。
- 真机隔离基准（Y700 TB322FC / Android 16 / SukiSU，`tsbench0` 独立 TUN + 本机 SOCKS5，performance 调频，32 MiB 单流，warm-up 后 3 次）：下载 0.170/0.176/0.174 s（中位 0.174 s ≈184 MB/s；桥 CPU 17–18 ticks/32 MiB）；上传 0.046/0.256/0.049 s（中位 0.049 s ≈658 MB/s，偶发 0.256 s 长尾）；64 KiB 上传 write 0 ms + EOF 1 ms；8 并发下载 64 MiB 0.514 s（124 MB/s）、8 并发上传 32 MiB 0.046 s。修复前：1 MiB 上传数据 2 ms 收完但 EOF 卡 3.1 s，32 MiB 下载 >60 s 超时未完成。
- 未保留的尝试（A/B 未达 ≥10% 显著收益，均已回退）：TUN 写缓冲复用（-3% 内）、读批量 16 vs 128、数据块 16 KiB vs 64 KiB、关闭 smoltcp 延迟 ACK/Nagle。上传偶发 0.25 s 左右长尾未定位（TCP 重传/调度）；本轮未复测真实 tailscaled userspace 路径。

### 用户空间转发桥写线程唤醒与可复现复测（2026-12-20 凌晨）

- 定位并修复上传 200 ms 级长尾：`spawn_tcp_pumps` 写线程从有界 `out_rx`（容量 8）取走并写入 SOCKS 后不调用 `waker.wake()`；通道满时主循环把待发块留在 `out_retry` 并休眠，smoltcp 窗口停在 528 字节，对端直到 ~206 ms 的 persist 探针才重新唤醒（tsbench0 抓包证实），表现为上传 p75 0.257 s / 最大 0.727 s。写线程成功写出后补 `waker.wake()`，修复后 n=24 上传中位 0.048 s、最大 0.057 s、0/24 超 0.1 s，32 MiB CPU 约 7 ticks。
- 按可复现方法重做基准：基线 n=16 双向交错；TCP 缓冲 8/16/32/64/128 KiB 各 n=16、4 个分块交替顺序轮换（`tsbench0` 独立 TUN + 本机 SOCKS5，`performance` 调频，warm-up 4 MiB 后 32 MiB 单流）。下载中位 0.222/0.199/0.167/0.150/0.146 s（144/161/192/213/218 MB/s）；上传中位 1.220/0.165/0.049/0.040/0.036 s（26/194/653/800/877 MB/s；修复前含写线程停顿）。结论：缓冲大小确实影响本地桥上限（32→128 KiB 下载 +14%），但只作为上限证据，**不**据此改生产默认 32 KiB。
- simpleperf（剥离关闭 + debuginfo 构建，`-f 4000`）：下载 70% kernel / 24% bionic / 5.9% nextd，上传 80% kernel / 9% libc / 11.3% nextd；用户态最高单项为 smoltcp 校验和（下载 3.4%、上传 8.0%）。说明桥的热点主要是 TUN/回环/防火墙的拷贝与逐包系统调用，继续微调 Rust 参数空间有限。剖析构建仅用于测量，不随模块发布。
- 环境限制与修正：当前 Y700↔主机（100.123.176.30）尾网路径为 DERP `hkg`、RTT 323–459 ms，Y700→荣耀为 DERP `lax`、ping 4.86 s，原生 1 MiB curl 15 s 仅收到 69,996 B，无法做可信端到端吞吐对照；userspace 模式功能性验证通过（`verdict=ok / mode=userspace / userspaceTun.running=true`，经真实 tailscaled SOCKS 的 HTTP ping 200、0.193 s），随后恢复 native。另外发现 Tailscale `ts-input` 链会丢弃从非 `tailscale0` 接口进入的 `100.64.0.0/10` 报文，隔离测试的 `tsbench0` 需临时加 `INPUT -i tsbench0 -j ACCEPT`（测试后删除），生产 `TUN_NAME` 应保持 `tailscale0`。
- 部署：Y700 已更新 `nextd`（md5 `b632b26e…`），manifest 校验通过；最终状态 `verdict=ok / mode=native / Running / 100.115.103.14`、`adbd=ok`，调频恢复 `schedutil`，测试目录与临时防火墙规则已清理，模块备份 `/data/local/tmp/tsnext-backup-r3-20261220.tar.gz`。

### USB 调试控制与三段式静默授权（2026-12-20 凌晨）

- 新增系统 USB 调试总开关：WebUI「设置 → USB 调试」开关与命令 `adb-usb-on / adb-usb-off`，读写 `Settings.Global.ADB_ENABLED`；关闭时停止 adbd、清空 `service.adb.tcp.port`，USB/无线/尾网 ADB 全部断开，`维持 ADB 调试` 暂停。总开关状态由 `status.adbd.usbDebugging` 实时读取。
- 新增三段式「静默 USB 调试」：`adb-silent off|privileged|all`（默认 `off`）。
  - `privileged`（仅特权 / Tailscale）：新增独立子进程 `nextd _adb-proxy <对外端口> <内部端口>`（`core/src/adbproxy.rs`）。模块把 adbd TCP 端口移到内部端口（默认 5355，对外仍为 `adbdPort` 5354），代理只对本地地址属于 Tailscale `100.64.0.0/10` 的连接解析 ADB 握手：遇到 `AUTH(RSAPUBLICKEY)` 时校验 524 字节 Android 公钥格式并追加到 `/data/misc/adb/adb_keys`，随后断开该连接；标准 adb 自动重连（~250 ms）并用同一密钥签名，adbd 每次校验重读 `adb_keys` 后直接放行，无弹窗。USB 与局域网连接走原始透明转发，保持系统 RSA 弹窗。选该模式自动开启「维持 ADB 调试」；该模式下关闭维持会被拒绝。不使用 UI 自动化/模拟点击/配对/读取其他应用密钥。
  - `all`（一律允许）：`resetprop -n ro.adb.secure 0` 后重启 adbd，任意公钥免认证；记录原始值到 `config/adb-secure-orig`，切回 `off`、总开关关闭、模块停止或守护退出时恢复并重启 adbd。
- 生命周期与自愈：代理为守护子进程（`PR_SET_PDEATHSIG` 防孤儿），崩溃/退出由 SIGCHLD 回收并按 1→60 s 退避重启；`status.adbd` 增加 `usbDebugging / silent / silentActive / proxyRunning / backendPort / secureOverride / autoAuthorized / lastAutoHost / lastAutoAt / policyError`，新增诊断 `adb-silent-not-ready`；代理统计落盘 `run/adb-proxy.json`、日志 `logs/adb-proxy.log`（不含完整公钥）。
- 真机验证（Y700 / Android 16 / SukiSU，经尾网 adb）：`privileged` 下新密钥首次连接在代理写入公钥后自动重连成功（`adb shell` `privileged-silent-ok`，`adb_keys` 2→3 行后清理回 2，`autoAuthorized=1`）；`all` 下新密钥 `adb connect` 直接成功（`allow-all-ok`，`adb_keys` 不变）；`off` 恢复 `ro.adb.secure=1`、adbd 5354、无代理；总开关关闭（带 root cgroup 守护脚本）实测 `adb_enabled=0`、adbd/端口清空、代理退出，重新开启后恢复；`status` 新增字段齐全，`queryMs` 约 22 ms（多一次 `settings get`）。
- 测试：Rust 29/29（新增 `proxy_backend_port`、公钥格式/Tailscale 网段判定、配置解析断言），Node 33/33（新增三段式 helper、UI 卡片、代理边界断言）。测试中发现并修复：`config::load()` 漏接 `adbSilent`（导致设置后回退 off）；总开关关闭处理器等待/报错导致清理 timer 未立即触发（改为非阻塞停止并由策略 tick 先停代理）。详细记录见 `docs/verification-beta1001.md` §15。
- 限制：`privileged` 仅支持 IPv4 Tailscale 来源；`MODE=userspace` 入站尾网 ADB 本来不可达；`all` 下若守护被 `kill -9` 不会自动恢复 `ro.adb.secure`；首次 `adb connect` 在 `privileged` 下可能先显示一次 `failed to authenticate` 后自动重连成功；`status` 因实时查询 `adb_enabled` 略增耗时（~11 ms → ~22 ms）。

### WebUI：回滚搬动、自动恢复登录合并到状态页（2026-12-20 凌晨）

- 回滚上一轮把「自动恢复登录」「服务控制」「详细诊断与日志」挪进引擎页的调整（revert `1b43805`），页面归属回到：状态（结论 + 自动恢复登录 + 连接信息）/ 引擎（版本与更新）/ 设置（局域网 + ADB 卡 + 服务控制 + 诊断日志 + 关于）。
- 将设置页的「自动恢复登录」开关卡合并到状态页的自动恢复登录卡：标题行「标题 + 状态胶囊 + 总开关」（新增 `.card-title .pill { margin-left: auto; }`），操作区共用 `auth-actions`（打开登录助手 / 立即重试自动恢复 / 在浏览器打开登录页），移除 `settings-auth-actions`；设置页不再有自动恢复登录卡。服务控制与诊断日志暂留设置页未动（待讨论）。
- 测试 Node 34/34（新增合并归属断言）；README/CHANGELOG/scope/verification §16 同步。

### WebUI：ADB 独立页、静默模式点选即应用、服务控制精简（2026-12-20 凌晨）

- 新增底部第四个页签「ADB」（`#page-adb`）：原设置页的「USB 调试」卡与「维持 ADB 调试」卡整体迁入，`app.js` 新增 `renderAdbPage()`，底部导航改 4 列（`repeat(4, 1fr)`）。
- 三段式「静默 USB 调试」去掉「应用静默模式」按钮（`adb-silent-apply`）：点选「关闭 / 仅特权（Tailscale）/ 一律允许」后直接按原确认流程应用（危险模式仍二次确认，取消则回到当前值），操作结束以实际状态回填选中项。
- 删除设置页「服务控制」卡（不再提供 `停止服务` / `禁用模块` / `启用模块` 按钮，禁用模块交给 KernelSU 管理器）：Home 状态页主操作区在「重启服务」旁新增「禁用服务」（`stop`：停止服务并取消开机自启，带确认，随后主操作变为「启动服务」）；顺带消除 `starting / daemon-down` 时主/次操作重复出现「重启服务」的问题。
- 布局现状：状态（结论 + 自动恢复登录合并卡 + 连接信息）/ 引擎（版本与更新）/ 设置（局域网访问模式 + 详细诊断与日志 + 关于）/ ADB（USB 调试 + 三段静默 + 维持 ADB 调试）。
- 测试 Node 35/35（更新 `secondary actions` 断言新增 `stop/禁用服务`，USB 卡断言改为无 `adb-silent-apply` 且存在即时 `handleAction("apply-adb-silent")`，新增 ADB 页归属与服务控制移除断言）；README / scope / verification §17 同步。

### WebUI：ADB 与设置页签换位（2026-12-20 凌晨）

- 底部导航与页面文档顺序由「状态 / 引擎 / 设置 / ADB」调整为「状态 / 引擎 / ADB / 设置」（`index.html` 交换两个页签按钮与两个页面区块，`app.js` 逻辑不变）。
- 测试 Node 35/35（在 ADB 页断言中新增 tab 顺序与 section 顺序断言）。

### WebUI：新增「支持开发」醒目入口 + 修复页面嵌套（2026-12-20 凌晨）

- 设置页「关于」卡上方新增绿色高亮「支持开发」卡（`#donate-card`）：微信支付收款码 `web/assets/donate-wechat.png`（原图 1308×1781，174 KB，md5 `7cd5a083…`，收款方 `Analytical(**字)`），含「支持开发」徽标、标题/说明、最大 320 px 二维码按钮（右下角「点击放大」角标）与扫码提示；纯自愿赞助、不影响功能、无外链。
- 新增全屏放大浮层 `#donate-modal`（`role="dialog"`、`aria-modal`、`hidden` 默认隐藏）：点二维码打开并锁定页面滚动；点遮罩、右上角 × 或按 Esc 关闭。实现只用 `hidden` + `overflow`，未用 `backdrop-filter`（遵守单页离线与低开销断言）。
- 修复上一轮页签换位造成的 section 嵌套错误（`#page-adb` 后多一个 `</section>`、`#page-settings` 缺闭合，根因是用带缩进前缀的 `</section>` 字符串做块提取误配到 8 空格缩进的关于卡闭合）：已恢复 4 个并列 page section，并新增标签开闭计数回归断言。
- 测试 Node 37/37（新增 `page section tags stay balanced`、`donate card is prominent and opens a zoomable WeChat QR overlay`：PNG 签名/体积、卡内图片与文案、唯一 `data-donate` 交互、Esc/遮罩关闭、CSS 规则）；README/scope/verification §19 同步。

### 打包与发行

- 模块元数据：`updateJson` 指向本仓库 `update.json`；新增 `update.json` 更新通道。
- 许可切换为 **AGPL-3.0-only**（`LICENSE`、`module.yaml`、关于卡、APK `assets/LICENSE`），第三方组件许可保留在 `NOTICE` / `Tailscale-LICENSE.txt`。
- 新增构建/部署/回滚脚本与测试：Rust 29 条、Node 37 条。
- 登录助手 APK 随模块包分发，安装脚本与守护自动完成授权与豁免配置。

### 已知限制

- 仅 arm64-v8a；Y700 TB322FC / Android 16 / SukiSU 实测，其它机型与管理器未验证。
- `MODE=userspace` 由 `nextd _tun-bridge` 接管 `100.64.0.0/10`（仅 IPv4、不处理 ICMP/分片；UDP 经 tailscaled `UDP ASSOCIATE` 转发，真机已验；100.100.100.100:53 的 MagicDNS 未验证；最多 32 并发 TCP 流）。
- 原生模式数据面与 TUN 复用 Tailscale 引擎（含上游 Android 兼容补丁），未自行重写；手动更新官方引擎后不带 `KST_LOCAL_LAN_TUN` 兼容补丁。
- `restart` 后恢复 `Running` 约 9–15 s，由 Tailscale 控制面握手决定。
- 登录助手需至少手动打开一次；被系统清理或重启后需重新打开一次；静默恢复需要已保存会话且网络可达登录服务。
