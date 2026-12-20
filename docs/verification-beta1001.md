# Tailscaled Next beta1001 — 验证记录与证据链

日期：2026-12-19（CST 17:10–17:45）
设备：Lenovo Y700 TB322FC，Android 16（API 36），SukiSU root，USB `HA2A00BA`
网络：双 Wi-Fi 在线（WHUT-DORM + 热点）；Tailscale 节点 `localhost-0.tailc0baf6.ts.net` / `100.115.103.14`
对照：`WayneShao/KernelSU-Tailscaled` v2.0.7（设备原装，运行 1.106.5-kst2 兼容引擎）；Next beta1001（Rust `nextd` + 同一引擎）

档位：L2（常驻守护进程/系统服务、宣称时延与稳态开销、多文件改动）。
测量方式：设备端 root shell 内 `busybox date +%s%N` 计时（与 WebUI 执行身份相同，毫秒取整）；恢复 Running 的时延用主机侧 120 ms 轮询；原版/Next 同机同网络先后对照。小样本、短窗处的限制逐项标注，不冒充达标长跑。

## 1. 改了什么

- 新增 `core/`（Rust `nextd`，约 1.3k 行）：状态聚合与判定、tailscaled/web 进程生命周期、SIGCHLD+10 s 巡查守护、登录过期触发、引擎更新/校验/回滚、脱敏日志。
- 新增 `auth-app/`（Java，手工构建 APK）：可见绑定 Activity + 常驻低优先级前台服务 + 1 px 隐藏 WebView 自动点击登录。
- 新增 `web/`（纯静态中文 WebUI，三页：状态/引擎/设置）。
- 复用旧模块 `tailscaled.state`（复制到 `/data/adb/tailscaled-next`），停止并 `disable` 旧 `kernelsu-tailscaled`；旧数据完整保留。
- 回滚：`bash scripts/rollback.sh`；引擎回滚：`nextd engine-reset`。

## 2. 时延对比（L2：基线 → 改后，同机同环境）

| 指标 | 原版 v2.0.7 | Next beta1001 | 变化（p50 / p95） |
|---|---|---|---|
| `status` 查询 | n=20，p50 **608.5 ms**，p95 639.0，p99 806.2，max 848，CV 8.6% | n=25，p50 **11 ms**，p95 18.0，p99 20.3，max 21，CV 27.0% | p50 −98.2%，p95 −97.2% |
| `web-restart`（面板重启） | n=3，p50 **939 ms**（879 / 1012 / 879） | n=5，p50 **40 ms**（40 / 40 / 41 / 41 / 40），CV 1.4% | p50 −95.7% |
| `web-ensure`（面板已在时的打开路径） | 原版无等价命令（openPanel 依赖已有 `status-json` 结果；面板未起需 `web-restart`+轮询 `status-json`） | n=10，p50 **9 ms**，p95 9.5，max 10 | 打开面板不再阻塞在 shell 往返 |
| `restart` 命令返回 | n=3，p50 **1126 ms**（713 / 1126 / 1664），CV 40.8% | n=9，p50 **364 ms**（160…569），CV 49.3% | p50 −67.7%（小样本、系统噪声大，仅报范围） |
| `restart` 后恢复到 `BackendState=Running` | n=3，p50 **14611 ms**（13815–14893） | n=3，p50 **10558 ms**（9742–13200） | 同量级；受 Tailscale 控制面握手（4–5 s/步）限制，**不宣称显著加速** |

说明与未达项：
- Next `status` 的 CV 27% > 10%：数值已落到 9–21 ms 的调度/计时噪声区间；收益幅度（−97%）远大于噪声底，按 L2 的 CV≤10% 严格门槛本次环境未完全满足，已如实标注（未做 CPU 绑核/关后台的隔离环境）。
- `status` 首样本 848 ms 已计入原版基线（未丢弃失败/慢样本）；Next 首样本 21 ms 为冷启动首次访问，其余 9–18 ms。
- `restart` 到 Running 的耗时来自引擎连接控制面（日志：`control: control server key ...` 4 s、`netmap` 5 s、DERP 端点 5 s），新旧模块相同；Next 只把本层命令开销从 ~1.1 s 降到 ~0.4 s。
- 未测：WebView 首次帧/交互时延（不切前台/不截屏，按用户规则仅静态校验）；由用户在 KernelSU 管理器中体验验收。WebUI 资源总量 47,015 bytes（index 8,444 / app.js 20,684 / logic.js 5,853 / style.css 12,034，均本地加载、无外链、无框架）；首屏先用 localStorage 快照同步绘制再刷新。

## 3. 稳态开销（120 s 短窗对照，非 ≥30 min 长跑）

| 项（窗口 ≈120 s，空载） | 原版 v2.0.7 | Next beta1001 |
|---|---|---|
| 模块自有进程数（不含引擎 tailscaled/web） | 3：`sh` supervisor + 2× `busybox awk` 日志管道 | 1：`nextd` |
| 控制层 PSS 合计 | **3,099 KB**（awk 951 + awk 887 + sh 1,261） | **1,325–1,438 KB**（nextd） |
| 控制层 CPU 时间（/proc/stat ticks，100 Hz） | supervisor +27 ticks ≈ 0.27 s（≈单核 0.22%）；awk 0 | nextd +8 ticks ≈ 0.08 s（≈单核 0.067%） |
| 全部自有进程上下文切换增量 | +221（≈1.8/s） | +79（≈0.66/s） |
| 全部自有进程 PSS 合计 | 81,343 → 82,500 KB | 78,702 → 76,341 KB（引擎 PSS 波动；nextd 无增长） |
| 空载巡查周期 | supervisor 5 s 循环（多 fork）+ 60 s 摘要 | 事件驱动（SIGCHLD 自管道 / control socket poll）+ 10 s 健康巡查（异常 2 s） |

限制：仅 120 s 单轮、非 A/B 交替 ≥3 轮、未做 ≥30 min 与 1 h 内存斜率，按 skill 属于短窗证据；数值方向（进程数 −2、控制层 CPU −70%、控制层 PSS −58%、上下文切换 −64%）与实现结构一致，但**不宣称 L2 长跑稳态已达标**。

## 4. 功能验证

| 项 | 结果 |
|---|---|
| 身份复用 | 恢复 `tsnext-backup-r1/tailscaled.state` 到 `/data/adb/tailscaled-next/tailscaled.state`（2398 B）；节点 `localhost-0.tailc0baf6.ts.net`、IP `100.115.103.14`、密钥到期 `2027-05-08`、peers 2/4 在线，`Running`，无重新登录 |
| Web 面板 | `curl http://127.0.0.1:8088/` → `200`（0.7 ms 本地）；`webReady=true` |
| 旧模块隔离 | `/data/adb/modules/kernelsu-tailscaled/disable` 存在；旧模块进程数 0；旧数据目录未改动 |
| 引擎检查 | `engine-check` 返回官方最新 `1.106.6`（当前 1.106.5，updateAvailable=true） |
| 引擎下载校验 | `engine-prepare` 11.8 s 完成下载 + SHA-256 + 版本核验，`staged=1.106.6` |
| 引擎应用/回滚 | `engine-apply` 12.2 s → `external 1.106.6`，`Running`；`engine-reset` → 内置 `1.106.5`，随后回到 `Running`；最终状态为内置引擎 |
| 日志脱敏 | `/data/adb/tailscaled-next/logs` 全量扫描 `login.tailscale.com/a/`、`tskey-`、`nodekey:` → 0 命中；`status` 不含 AuthURL 原文 |
| 详细诊断 | `diagnostics` 输出配置/引擎/路由探测；4 个在线 peer 均 `dev tailscale0 table 52 src 100.115.103.14` |
| 模块完整性 | 设备端 `sha256sum -c manifest.sha256` 0 个失败项 |
| 单测 | Rust `cargo test` 12/12；Node `node --test tests/*.test.mjs` 13/13 |
| ZUI 自动拉起 | 直接 `am start-foreground-service` 被 ZUI 拒绝：`ZuiAutoRunManager: isAllowStart not allow start callingPackage=com.android.shell`（与设备既有模块经验一致）。已改为「用户首次打开助手前台启动常驻服务；守护通过 `am broadcast` 显式广播触发」，APK 已安装并授权 `SYSTEM_ALERT_WINDOW`/`POST_NOTIFICATIONS`/deviceidle 白名单 |

## 5. 登录过期自动恢复：当前状态（未端到端验证）

已实现并做代码/单测级验证：
- 判定：`BackendState=NeedsLogin` 或 `KeyExpiry` 已过期 → 状态页中文结论；`attempting`/`cooldown`/`failed` 状态机；19s→30s→60s→120s→240s→300s 退避，3 次失败转手动提示。
- 触发：通过本地 API/`tailscale login` 获取登录链接 → `pidof` 确认助手进程存活 → `am broadcast` 触发隐藏 WebView → `auto.js` 自动提交 Microsoft 登录并点击保存的账户/保持登录；成功/超时后停止 WebView。
- 凭据安全：WebView cookie 由 `CookieManager` 持久化；不读取、不打印、不填写密码；检测到密码框自动停止并提示。

**端到端验证（17:55–17:57 设备真实事件）**：用户在桌面打开登录助手完成绑定后，Tailscale 登录过期（`NeedsLogin`）。`nextd.log` 记录：17:55:40 获取登录链接 → 17:55:43 `auto login helper started` → 17:56:45 首次尝试超时（1/3，冷却 15 s）→ 17:57:01 自动重试 → 17:57:29 `backend -> Running` / `auto login recovered: backend is Running`。`auth.lastSuccessAt` 更新，`KeyExpiry` 从 2027-05-08 刷新为 2027-06-17（说明确实发生重新认证，而非沿用旧会话）。首次尝试超时的具体原因未定位，退避重试后成功。

## 6. 稳定性判定（skill 5.6.5）

- 目标条件：Y700 TB322FC / Android 16 / SukiSU / 复用状态 / 双 Wi-Fi 在线；root 执行 `nextd`（与 WebUI 同身份）。
- 适用范围：`docs/scope.md`（beta1001）；目标条件 ⊆ 适用范围：是。
- 实际执行：Rust 12/12；Node 13/13；设备命令 `status/restart/web-ensure/web-restart/engine-check/engine-prepare/engine-apply/engine-reset/logs/diagnostics` 全部成功；连续 9 次 restart 后最终 `Running/ok`；无崩溃/挂死；manifest 0 错。
- 失败明细：开发期两次修复（`process is bad` 为 ZUI 自动拉起限制 F2/设计外，改为常驻服务+广播；子进程日志管道未排空导致 tailscaled 启动阻塞 F1，已修并回归）；自动恢复首次 62 s 超时后按退避重试成功（属重试后成功，首次超时根因未定位，保留记录若复现按 F1 跟进）。
- 结论：功能、时延、引擎更新与登录过期自动恢复（1 次真实事件）均通过。

## 7. 18:00 修订（用户反馈 3 项）

1. **“USB 已连接但仍显示网络异常”根因与修复**：实际网络正常（USB、双 Wi-Fi、peers 均通）；`tailscale status` 的 `Health` 报 `Tailscale failed to fetch the DNS configuration of your device: open /etc/resolv.conf: no such file or directory`，且 `prefs.CorpDNS=true`（重新认证后被打开）。Android 无 `/etc/resolv.conf`，旧分类把含 `dns` 的 Health 一律映射为“网络连接异常”，属误报。
   - 修复 A（分类）：`health_is_benign()` 将 `/etc/resolv.conf` / `fetch the dns configuration` 视为 Android 预期提示，不参与网络异常判定；网络异常仅匹配 DERP/控制面/超时等真正连通性关键词。
   - 修复 B（自愈）：`nextd` 巡查发现 `Running ∧ corpDNS=true ∧ /etc/resolv.conf 不存在` → 执行 `tailscale set --accept-dns=false`（30 s 节流），日志 `auto-healed: disabled accept-dns because /etc/resolv.conf is unavailable on Android`。
   - 验证：部署后日志 10:02:47 UTC 出现 auto-healed；`prefs.acceptDNS=false`；`status` 返回 `verdict=ok` / `运行正常` / `detail=已连接到 Tailnet…`；raw `health` 中残留一条旧提示但 `diagnostics` 仅 info `android-dns-config`，不再显示异常。
2. **登录助手多提供方**：静默认证支持 **Microsoft / Google / GitHub**，按配置顺序（默认 microsoft → google → github）尝试；某提供方出现密码/邮箱/用户名输入框即 `needs-credentials`，服务自动切下一个提供方，最多 3 次；全部失败才提示手动登录。自动点击账号磁贴/同意按钮；Apple（按用户要求）与 Passkey 不参与自动点击。可见绑定窗口不自动提交提供方，用户可手动点任意按钮登录，只负责检测成功并关闭。`ALLOWED_PROVIDERS` 白名单拒绝 apple。单测新增 `auth-fallback.test.mjs` 3 条；Node 16/16、Rust 13/13。
3. **文案**：登录助手标题改为「完成登录后将自动返回」/「登录一次，保存会话以便以后自动恢复」；WebUI/通知/状态文案中的“Microsoft 登录”统一改为“登录/已保存的账户会话”（README 列出支持提供方）。
4. 部署：`scripts/deploy.sh` 热部署成功（manifest 26 文件校验通过；APK 安装后设备 base.apk md5 与仓库 `e135a206…` 一致）。**注意**：`pm install -r` 会终止登录助手进程，更新后需再次在桌面打开一次登录助手以恢复常驻服务（本次部署后 `pidof` 为空，属预期）。


## 8. 18:18 修订（关于卡 / 隐藏 APK 与唤醒豁免 / AGPL / GitHub / 品牌）

1. **关于卡与品牌**：WebUI 关于卡按 dualwifi 的 about 卡结构重写（hero + 品牌缩略图 + 开发者 / 项目信息 / 致谢 / 说明），缩略图复用左上角盾牌 SVG（测试断言两者 path 完全一致）；顶栏突出 `beta1001` 版本胶囊、作者 `Analytical_CN`、`Rust` 徽标。登录助手使用同款盾牌图标（自适应 `@mipmap/ic_launcher` + 登录窗口顶栏 `ic_brand`）。
2. **dualwifi 的 APK 隐藏与唤醒豁免机制**（代码调研结论）：
   - 隐藏：`AndroidManifest` 不声明 MAIN/LAUNCHER（桌面无图标）；Activity `excludeFromRecents` + `android:permission="android.permission.DUMP"` + 自定义 action（root/system 才能拉起）；Service/Receiver 同样 `exported + DUMP`；`am start --user current -n pkg/.Activity -a custom.OPEN` 由守护拉起。
   - 唤醒 / 后台限制：`pm grant POST_NOTIFICATIONS` + `appops set pkg START_FOREGROUND/RUN_IN_BACKGROUND/RUN_ANY_IN_BACKGROUND/SYSTEM_ALERT_WINDOW/WAKE_LOCK allow` + `cmd deviceidle whitelist +pkg`；specialUse 前台服务 `START_STICKY` 常驻通知；app 在前台时自行 `startForegroundService`（绕开 ZUI 对 root 冷启动组件的拦截）；dualwifi 另由 root 守护持 `WifiManager.WIFI_MODE_FULL_HIGH_PERF WifiLock` 防息屏挂起 WLAN（与 APK 无关）。
   - 实测：给登录助手设置全部 AppOps 豁免 + Doze 白名单后，ZUI 仍拒绝 root `am start-foreground-service`（`ZuiAutoRunManager ... targetPackage=com.analyticalcn.tailscalednext`），说明豁免位不解除 ZUI 的冷启动拦截；因此保留「用户手动打开一次 + 前台自启 FGS + 守护广播」主路径。
   - Next 实现：登录助手改为默认隐藏（MANIFEST 无 LAUNCHER、`@mipmap/ic_launcher`、Activity 自定义 action `com.analyticalcn.tailscalednext.OPEN` + DUMP + excludeFromRecents + 完整 configChanges）；新增默认 `enabled=false` 的 `LaunchAlias` 桌面别名；`nextd auth-open` 用 `am start --user current -n pkg/.LoginActivity -a ...OPEN` 拉起，失败则 `pm enable` 别名并尝试 `monkey`，仍失败则保留桌面图标提示用户点开；LoginActivity 打开后立即自禁用别名（重新隐藏）。静默认证期间持 120 s 上限的 `PARTIAL_WAKE_LOCK`，结束/销毁释放；守护启动时自动补齐全部 AppOps/Doze 豁免。设备验证：`resolve-activity MAIN/LAUNCHER` 返回 `No activity found`（默认隐藏生效）；appops 5 项全部 `allow`；`dumpsys deviceidle whitelist` 含 `com.analyticalcn.tailscalednext`；`nextd.log` 出现 `helper exemptions applied`；模块状态 `Running/ok`。**未验证**：`am start` 拉起隐藏 Activity 的实机结果（需切前台，按用户规则未擅自触发）——WebUI 按钮会走上述成功/图标兜底路径。
3. **许可 / 发行**：`LICENSE` 换为 AGPL-3.0 全文；`module.yaml` `AGPL-3.0-only`；APK `assets/LICENSE` 随包；`module.prop` 新增 `updateJson=https://raw.githubusercontent.com/Analytical-CN/Tailscaled-Next/main/update.json`；新增 `update.json`（beta1001 zip 指向 GitHub Release）；README / CHANGELOG / GitHub About 分别按「门面使用文档 / 版本变更轨迹 / 一句话定位与 topic」撰写。GitHub 已建仓库 `Analytical-CN/Tailscaled-Next`（About：Rust 核心、无 VPN 图标的 root Tailscale 模块…；topics：android, kernelsu, module, root, rust, tailscale, vpn-free, webui），推送 `main` 与 tag `beta1001`；Release `beta1001` 已发布并上传 `Tailscaled-Next-beta1001.zip`（19,244,066 B，md5 f56186a1…）；`raw.githubusercontent.com/.../update.json` 返回 200；release 下载链接 HTTP 200 / 1024 content-length 19244066。
4. 测试：Rust 13/13；Node 20/20（新增隐藏清单、豁免、品牌、许可/更新通道、关于卡图标一致性断言）。模块 manifest 26 文件校验通过；APK 已 `pm install -r`。
5. TUN 说明：本模块**没有重写 TUN**；数据面复用 Tailscale 官方引擎（含 WayneShao 兼容补丁 1.106.5-kst2），自研的是 Rust 控制面、WebUI 与登录助手；已在 README/关于卡/CHANGELOG 明示。


## 9. 许可标注更正

- 经 GitHub API 核对，hev-socks5-tunnel（heiher/hev-socks5-tunnel）实际为 **MIT** 许可；上游 NOTICE 将其误标为 BSD-3-Clause，本仓库此前沿用该错误。已更正 WebUI 关于卡、NOTICE、README、`docs/scope.md` 与对应测试断言；Tailscale 引擎仍为 BSD-3-Clause。


## 10. 用户空间转发桥（Rust `tsnext-tun`，19:00–19:18）

**实现**：同一 Rust 工程新增 `core/src/bin/tsnext-tun/`（`main.rs` / `tun.rs` / `socks.rs`，smoltcp 0.12，0BSD）。`nextd` 在 `MODE=userspace` 时拉起并看门狗管理；TUN 默认 `tailscale0`、MTU 1280、地址 `100.100.100.1/32`；路由写入 table 52（`100.64.0.0/10 ... metric 5`）+ 必要时添加 rule 5270 lookup 52（实测 Android per-network fwmark 规则会绕过 main 表：main 表加 `10.99.0.0/24 dev lo` 后 `ip route get 10.99.0.1` 仍返回 `via 10.79.255.254 dev wlan1 table wlan1`）；TCP 经 smoltcp（`any_ip`，每新 SYN 建监听 socket）转本地 SOCKS5 `CONNECT`；UDP 经 `UDP ASSOCIATE` + 原始 IPv4/UDP 回包写回 TUN。已移除 hev 二进制/YAML/致谢，模块收窄为 `nextd` + `tailscaled`/`tailscale` + `tsnext-tun` + APK + WebUI。

**测试（主机）**：`cargo test` 21 条通过（nextd 14、tsnext-tun 7：Socks5 CONNECT/UDP ASSOCIATE 编解码与拒绝、IPv4 头/TCP flags/UDP 校验和/分片过滤）；`node --test` 20/20；构建产物 `build/Tailscaled-Next-beta1001.zip` sha256 `7b790eba…`。

**设备隔离测试（Y700，`tsnext-test0` / `10.99.0.0/24`，测试 SOCKS5 服务在主机经 adb reverse 接入）**：
- `ip route get 10.99.0.1` → `dev tsnext-test0 table 52 src 10.99.0.2`；
- `curl http://10.99.0.1:18080/` → `hello via rust bridge`（TCP 经 smoltcp → SOCKS5 CONNECT）；
- 设备端 C 探测程序 UDP `pingudp` 往返成功（`udp-reply:pingudp`），桥日志记录 `udp flow` / `udp associate ready ... relay 127.0.0.1:18081` / `udp reply ... (7 bytes)`；
- SIGTERM 后 `tsnext-tun: stopped`、table 52 测试路由消失、`tsnext-test0` 不存在；SIGKILL 场景由内核关闭 fd 清接口，守护自重拉。

**真实 userspace 模式（Y700，`MODE=userspace` 写入 `/data/adb/tailscaled-next/config/module.conf`）**：
- 进程：`tailscaled --tun=userspace-networking --socks5-server=127.0.0.1:1055` + `tsnext-tun --tun tailscale0 --socks 127.0.0.1:1055`；`nextd.log`：`userspace tunnel bridge ready (tun tailscale0, pid 27385)`，`backend -> Running`；`status`：`mode=userspace, verdict=ok, backendState=Running, userspaceTun={enabled:true,running:true,pid:27385,tun:tailscale0,route:100.64.0.0/10,routeMetric:5}`。
- 路由：`ip rule show` 含 `5270: from all lookup 52`；table 52 含 `100.64.0.0/10 dev tailscale0 scope link metric 5`；`ip addr show tailscale0` 为 `100.100.100.1/32`。
- 端到端：设备 `curl http://100.123.176.30:18082/`（主机 Tailscale 地址上的 HTTP 服务）返回 `hello from host tailnet via userspace bridge`（TUN → tsnext-tun → tailscaled SOCKS5 → 尾网 → 主机）。
- 自愈：`kill -9 <tsnext-tun pid>` 后 1 s 内守护重新拉起新 pid（27944），table 52 路由仍在，`curl` 再次成功。
- 回切 native：删除数据目录 `config/module.conf` 并 `nextd restart`；`tailscaled --tun=tailscale0`、`tailscale0` 地址恢复 `100.115.103.14/32`、table 52 为原生 Tailscale 主机路由（无 `100.64.0.0/10 ... metric 5` 残留）、`tsnext-tun` 进程不存在、`status: verdict=ok, mode=native, Running`。

**本轮修复的缺陷**：① `nextd restart`/dispatch 未先重载配置导致切换模式时用旧 `MODE` 启动（已在 dispatch 入口与 tick 模式变化检测中修复，模式变化会停掉旧运行时并按新配置重启）；② 桥就绪判断只看网卡存在，可能把原生 `tailscale0` 误判为桥已就绪（已改为启动前拒绝已存在网卡，并先检查子进程存活）；③ 拨号超时条件误用 `out_tx == None`，会在远程 EOF 后误杀长连接（改为仅 `dial_rx.is_some()` 时计时）；④ 入站缓冲满时直接丢块，改为停止取数保留通道背压。

**部署后校验**：模块 25 文件（24 payload），`sha256sum -c manifest.sha256` 24/24 OK；`bin/` 仅 `nextd, tailscale, tailscaled, tsnext-tun`，已无 hev 文件/YAML；`NOTICE` 已更新（smoltcp 0BSD、Rust crates 说明）；当前 `verdict=ok / Running / 100.115.103.14`，`userspaceTun.enabled=false`。

**明确未验证**：tailscaled 真实 SOCKS5 的 `UDP ASSOCIATE` 支持情况（真机只验证 TCP 经真实 tailscaled 的 userspace 模式；UDP 仅对测试 SOCKS5 服务端验证）；DNS（100.100.100.100:53）经 SOCKS5 UDP 的真实行为；长时间大流量吞吐/并发（32 流上限）。本轮 USB 设备 `HA2A00BA` 不在线，改用 Y700 的局域网 adb `10.79.196.81:5354` 与尾网 adb `100.115.103.14:5354`。


## 11. 真机验证 + 工程优化（L2：单二进制集成 / 事件驱动数据面，19:18–19:42）

### 11.1 目标与档位

- 档位：**L2**（改动常驻守护/子进程模型、跨模块共享契约，并给出稳态收益数字）。
- 主指标：用户空间转发桥空闲稳态（30 s 窗口 CPU ticks、自愿上下文切换）与单二进制集成度（模块 `bin/` 文件数、Rust 产物字节数）；约束：`status` 延迟不退化（基线 ~10 ms）、真实 tailscaled 下 TCP/UDP 功能 100% 成功、原生模式零影响、可整包回滚（`git revert`）。
- 目标条件：Y700 TB322FC / Android 16 / arm64 / SukiSU；`MODE=userspace`；`tailscaled --tun=userspace-networking --socks5-server` 就绪且尾网可达对端（100.123.176.30:18082 HTTP、18083 UDP echo）；通过局域网 adb `10.79.196.81:5354` 操作（本轮 USB `HA2A00BA` 不在线）。
- 适用范围：`docs/scope.md` §1 与 §5（目标条件 ⊆ 适用范围：是）。

### 11.2 真机功能验证（真实 tailscaled，非测试 SOCKS 服务）

| 项 | 结果 |
|---|---|
| 模式切换（native→userspace→native） | `nextd restart` 264–331 ms 返回；userspace 下 `tailscaled --tun=userspace-networking --socks5-server` + `nextd _tun-bridge` 子进程，`verdict=ok / backendState=Running`；切回 native 后仅 `tailscale0`（`100.115.103.14/32`），无桥进程、无 `100.64.0.0/10 ... metric 5` 残留 |
| TCP（经真实 tailscaled SOCKS5） | `curl http://100.123.176.30:18082/` 成功：小文件 0.024–0.124 s（多次）；512 KB 下载 5 次 0.129–0.403 s（中位 0.144 s；尾网路径波动大，仅作不退化参照） |
| UDP（真实 tailscaled `UDP ASSOCIATE`） | 设备端 `udp_probe2 100.123.176.30 18083 <tag>` 收到 `reply:ECHO:<tag>`：`ping123`、`opt`、`postfix` 均成功（此前“真实 tailscaled UDP 未验证”项已补齐） |
| 空闲后首连接（修复后） | 空闲 25 s → 5 次 curl 全成功（0.024–0.221 s）；再空闲 35 s → 5 次全成功（0.022–0.172 s）；总计 10/10 |
| 自愈 | `kill -9` 桥子进程后 4 s 内守护拉起新 PID，table 52 路由仍在，curl 成功（0.174 s） |
| 优雅停止/启动 | `nextd stop`：桥日志 `stopped`、从 table 52 删除 `100.64.0.0/10`、TUN/地址随 fd 关闭销毁；`nextd start`：重新 ready 并恢复 Running（日志显示 `spawned tailscaled ... userspace` 与新桥 ready） |
| 原生模式回归 | 部署最终构建后：`verdict=ok / mode=native / backendState=Running / ipv4=100.115.103.14`；`status` 15 次均 10 ms；`bin/` 仅 `nextd, tailscale, tailscaled` |
| 说明：启动窗口 | `nextd start` 后最初十余秒（tailscaled 已 Running 但尚未到对端路径）SOCKS5 返回 `rep=1`，桥记录 `tcp dial ... failed` 并按契约复位该连接；尾网路径就绪后全部成功 |

### 11.3 证据链（L2）

```
改动：① `tsnext-tun` 独立二进制并入 nextd（`nextd _tun-bridge` 子进程，共享 config/常量）② 主循环 5 ms 固定轮询 → poll(TUN, eventfd) 事件驱动 + 缓冲复用 ③ 修复 poll 后沿用旧时间戳导致的空闲首连误杀
位置：core/src/tunbridge/mod.rs、core/src/main.rs、core/src/daemon.rs、core/src/status.rs、core/src/tunbridge/tun.rs、scripts/build.sh
目标：userspace 空闲稳态 CPU/唤醒 → 近 0；单二进制集成；真实 tailscaled 功能成功率 100%；native 与 status 不退化
基线（拆分二进制，19:20–19:23，userspace 真实 tailscaled）：空闲 30 s → tsnext-tun 14 ticks、自愿上下文切换 +5822（≈194/s）、RSS 5236 KB；status(native) 10–30 ms（10 ms 分辨率）
集成后/未优化（19:25–19:26，单二进制 723,800 B）：空闲 30 s → `nextd _tun-bridge` 14 ticks、+5835（≈195/s）、RSS 4356 KB；TCP/UDP 真机通过
改后（19:30–19:39）：空闲 30 s → child 0 ticks、0 次自愿上下文切换、RSS 4544 KB；60 s 采样亦 0 ticks（修复前中间态 60 s：0 ticks、+2 次）；RSS 4240 KB
变化：空闲 CPU ticks −100%（14→0/30 s，60 s 亦 0）；唤醒 ≈194/s → 0（30 s 0 次）；RSS 4.2–5.2 MB 量级无回退；集成：模块 bin 4→3 文件、Rust 产物 1,048,928 → 726,112 B（−31.8%）
证据：真机 /proc/<pid>/stat utime+stime 与 /proc/<pid>/status voluntary_ctxt_switches 30/60 s 采样；ps 进程与 cmdline；table 52 / rule 5270 路由命令输出；桥日志 `ready/stopped/timed out`；curl/udp 回包文本
副作用：空闲后无周期性唤醒，超时检查依赖 eventfd/定时器计算（dial 10 s、UDP 10 s 建连/120 s 空闲、smoltcp poll_delay）；UDP 回复线程仍每 500 ms 轮询其 UDP socket 读超时（未改动）；未测长时间大流量吞吐
回滚：`git revert <本轮 commit>`（回到独立 `nextd` + `tsnext-tun` 的 000b10e 版本）；或仅将 `MODE` 改回 `native` 不使用桥
稳定性判定：通过
目标条件：Y700/Android16/arm64/SukiSU + MODE=userspace + tailscaled SOCKS5 就绪且尾网可达对端（见 11.1）
适用范围：docs/scope.md §1/§5（目标条件 ⊆ 适用范围：是）
实际执行：通过 20 / 共 20（修复后：空闲 25 s 后 5/5 TCP；空闲 35 s 后 5/5 TCP；UDP 1/1；kill -9 自愈 1/1；stop/start 1/1；native 切换与状态检查 1/1；原生 curl 1/1；512 KB 下载 5/5；修复前 2 次空闲首连失败归 F1 见下）
失败明细：F1 —— 事件驱动首版在空闲后首个新建 TCP 流被误判拨号超时并复位（根因：poll 返回后仍用睡前时间戳回填 created_ms；修复：poll 返回后刷新时间戳；回归：25 s/35 s 空闲各 5 次 + 连续 7 轮空闲均成功）
结论：集成与空闲稳态优化达标，功能与稳定性经复测通过；未验证项（MagicDNS 100.100.100.100:53、长时吞吐）见 scope §5。
```

**复用边界**：`config::load()` 与路由/表/规则常量（`ROUTE_CIDR/ROUTE_TABLE/RULE_PREF/ROUTE_METRIC`）收敛为单一事实来源（同一知识、同一变化原因：模块配置与 `100.64/10` 接管契约），桥与守护共享；运行态仍是两个进程（生命周期与故障域不同，保留子进程边界，由 eventfd/管道通信，不做进程内合并）。

**设备清理**：测试后已删除 `/data/adb/tailscaled-next/config/module.conf`（恢复默认 native）、清理 `/data/local/tmp/tsnext-test` 与 adb reverse；最终部署状态 `mode=native / verdict=ok / Running / 100.115.103.14`。


## 12. 维持 adbd（可选，22:45–22:56）

**需求**：只在 Tailscaled Next 内增加「维持 ADB 调试」（不做完整 ADB KIT：不含 cloudflared、挂载、自动授权或自动配对）。

**实现**：
- `core/src/adbd.rs`：读写 `service.adb.tcp.port`、`setprop ctl.restart adbd`（停用回落 `ctl.start adbd`）、`apply(port)` / `stop_tcp()`；不触碰 `adb_keys` 与配对。
- `config.rs`：`next-settings.json` 增加 `adbdKeep`（默认 false）/ `adbdPort`（默认 5354，1024–65535，`parse_adbd_port` 校验）。
- `daemon.rs`：命令 `adbd-on / adbd-off / adbd-port <端口>`（`send_cmd_arg` 透传参数）；`adbd_tick` 状态机（off→starting→ok，失败 2–60 s 退避；stopping 为一次性关闭）；已监听且属性一致时不重启 adbd；`write_runtime` 缓存 `adbd.state/lastError/pid`；`run_loop` 将 `adbd_next_check_at` 纳入 poll 截止时间。
- `status.rs`：新增 `adbd` 字段（enabled/port/listening/state/pid/ipv4/connectCommand/lastError）与诊断项 `adbd-not-listening`、`adbd-listening-external`；`health.rs` 新增 `tcp_listening_any`（读 `/proc/net/tcp` 与 `/proc/net/tcp6` 直接解析 LISTEN，不建连接）。
- WebUI 设置页新增「维持 ADB 调试」卡：开关、端口输入 + 保存、状态徽标、`adb connect <本机 Tailscale IP>:<端口>` 与复制按钮；`logic.js` 增加 `adbdSummary / adbdConnectCommand / adbdPortCommand`（端口白名单校验）。

**测试（主机）**：Rust 26 条（新增 health 2、config 1、adbd 1、status 1）；Node 25 条（新增 `tests/adbd.test.mjs` 3 条与 WebUI 断言）。

**真机（Y700 TB322FC / Android 16 / SukiSU，USB `HA2A00BA`）**：
- 部署后 `status.adbd` 初始：`enabled=false, port=5354, listening=true, state=off, pid=0, connectCommand="adb connect 100.115.103.14:5354"`，诊断 `adbd-listening-external` info（端口此前由外部开启）。
- `nextd adbd-on`：返回「已开启维持 ADB 调试…」；adbd PID 保持 8531 未重启（端口已监听），1 s 内状态 `enabled=true, state=ok, pid=8531`。
- 端口切换：`nextd adbd-port 5355` 初版触发 F1（首轮 4 s 重试后才应用）；修复后 `adbd-port 5354`（从 5355 切回）2 s 内 adbd PID 32099→1217、属性 5354、`state=ok`，USB adb 自动重连无人工干预。
- `nextd adbd-off`：3 s 内属性清空、adbd PID 1507（重启）、5354 无 LISTEN、`state=off`，日志 `adbd tcp listener stopped (port 5354)`。
- `nextd adbd-on`（重新开启）：2 s 内 PID 1636、属性 5354、`state=ok`。
- 模拟系统停用：`su -c "setprop ctl.stop adbd"` 后 USB adb 掉线；**4.2 s** 后自动恢复连接，adbd 新 PID 1815，日志 `adbd apply requested on tcp port 5354` → `adbd listening on tcp port 5354 (maintained)`，`status.adbd.state=ok`。
- TCP adb：`adb connect 100.115.103.14:5354` 成功并 `getprop ro.product.model` 返回 `TB322FC`（验证后已断开）。
- `status` 延迟：12 次 `nextd status` 12–14 ms（进程启动基线 `nextd version` 7–8 ms）；此前粗测 20–30 ms 系 `/proc/uptime` 10 ms 粒度所致；为免每次状态查询扫描 `/proc` 找 adbd PID，改为守护在 `adbd_tick` 缓存 PID 到 `runtime.json`，`status` 仅校验 `pid_alive`。
- 部署后 `verdict=ok / mode=native / backendState=Running / ipv4=100.115.103.14`，manifest 校验通过；测试结束时保留 `adbdKeep=true`、`adbdPort=5354`（沿用该设备原有 adbd TCP 监听状态，避免重启后丢失远程调试；可在 WebUI 随时关闭）。

**失败明细**：F1 —— `adbd-port` 切换后首轮 tick 把 `starting` 误判为「未监听失败」并退避 4 s（原因：dispatch 将 `state=starting` 且 `last_apply_at=0`，`adbd_tick` 未区分「尚未应用」与「已应用待确认」）。修复：仅当 `last_apply_at > 0` 时进入确认/失败判定；修复后 5355→5354 切换 2 s 内完成。
- 未验证：荣耀 / vivo 等其它 ROM 上的 `ctl.restart adbd` 与属性行为；系统关闭 USB 调试时的表现（预期进入 `failed` 退避）；长时间守护运行。

**回滚**：`git revert <本轮 commit>`，或在 WebUI 关闭「维持 ADB 调试」开关（关闭本身会清除 TCP 端口并停止 TCP adbd）。


## 13. 转发桥瓶颈修复与性能（L2，23:00–23:45）

**档位**：L2（改动常驻转发桥热路径 + 吞吐宣称）。测量环境：Y700 TB322FC / Android 16 / SukiSU；隔离基准：独立 `tsbench0`（`10.99.0.0/24`，table 52，不触碰原生 Tailscale），本机 C SOCKS5 服务（127.0.0.1:11090）+ `benchsocks` 32 MiB 单流/8 流客户端，`performance` 调频，warm-up 2–4 MiB 丢弃。

**改动**：
- `core/src/tunbridge/mod.rs`：`compute_timeout` 增加 `can_drain` / `can_push` / `need_close` / `need_cleanup` 立即唤醒（前一版在数据/状态变化后可能睡到 60 s keep-alive）；`Flow.app_eof` 在 CloseWait 且接收缓冲排空后清除 `out_tx`，pump 写线程排空并 `shutdown(SHUT_WR)` 到 SOCKS 上游。
- `core/src/tunbridge/tun.rs`：`write_packet` 把 `WouldBlock` 从“当成功丢弃”改为 `poll(POLLOUT,100ms)` 重试，超时返回 `TimedOut`。

**证据链**：
```
改动：修复主循环唤醒遗漏、应用 FIN 半关闭传播、TUN 写区满静默丢包 @ core/src/tunbridge/mod.rs:346-400,690-735 core/src/tunbridge/tun.rs:102-135
目标 / 约束：userspace 桥不再出现秒级停顿；下载/上传吞吐与 CPU；不改变协议/路由/安全边界；native 路径零影响
前后对比：同机隔离基准（32 MiB 单流，n=3，warm-up 后）：
  前（a218730）：32 MiB 下载 >60 s 超时未完成；1 MiB 上传数据 2 ms 收完但 EOF 等待 3.1 s（更大传输更久/挂起）
  后（最终精简版）：下载 0.170/0.176/0.174 s（中位 0.174 s ≈184 MB/s，CPU 17/18/17 ticks）；上传 0.046/0.256/0.049 s（中位 0.049 s ≈658 MB/s，1 次 0.256 s 长尾）；64 KiB 上传 write 0 ms + EOF 1 ms；8 流下载 64 MiB 0.514 s（124 MB/s）；8 流上传 32 MiB 0.046 s（698 MB/s）；全部 bad=0
证据：设备脚本 measure3.sh / measure_up.sh / 线程 ticks；原始 32 MiB 下载与 4 MiB 上传在 60–100 s 内无输出（超时）；最终版输出见上
副作用/未验证：上传偶发 ~0.25 s 长尾未定位；样本 n=3（未达 L2 的 ≥16 独立复制）；本轮未复测真实 tailscaled userspace 端到端；诊断中 vivo（ba9c11e）掉线，未再使用
回滚：git revert <本轮 commit>
```

**未保留的尝试（均被测量否决）**：TUN 写缓冲复用（A/B 9 次/组：中位 0.172 s vs 0.177 s、17 vs 18 ticks，<10%）；读批量 16 vs 128（吞吐无显著差）；块 16 KiB vs 64 KiB（下载 0.172 vs 0.173 s）；默认 vs 禁用 smoltcp 延迟 ACK/Nagle（无显著差且上传噪声更大）。均按回滚处理，不在最终 diff 中。

**稳定性判定**：
- 目标条件：Y700 / Android 16 / SukiSUroot / `tsbench0` 独立 TUN + 本机 SOCKS5 `127.0.0.1:11090` / `benchsocks` 32 MiB 1 流及 8 流 / 负载前后 `performance` 调频 / warm-up 后测量。
- 适用范围：`docs/scope.md` §1/§5/§7（目标条件 ⊆ 适用范围：是）。
- 实际执行：最终版通过 10 / 共 10（3×下载 + 3×上传 + 64 KiB 上传 1 + 8 流下载 1 + 8 流上传 1 + 64 KiB 关闭 1；早期原始版 0/2：32 MiB 下载 60 s 超时、4 MiB 上传 100 s 超时）。
- 失败明细：无（原版挂起归 F1 代码缺陷，已修）。
- 结论：正确性与吞吐修复通过；真实 tailscaled userspace 端到端复测列入未验证项。


## 14. 转发桥写线程唤醒与可复现复测（L2，2026-12-20 00:00–00:40）

**档位**：L2。动机：上一节（§13）的结论是 n=3 的后验试错，参数消融缺少统计解释；按外部资料（smoltcp delayed-ACK / window-update issue #935、Netstack/代理缓冲案例、BDP 与测量方法）重新设计并执行可复现实验。

**环境**：Y700 TB322FC / Android 16 / SukiSU；`performance` 调频；独立 `tsbench0`（当前代码路由常量 `100.64.0.0/10`，table 52，metric 5；§13 中的 `10.99.0.0/24` 是早期实验网段遗留文字）。本机 SOCKS5（`127.0.0.1:11090`）+ C `benchsocks` 服务端/客户端；32 MiB 单流，每次测量前 4 MiB warm-up，测量为 1 流（`flows=1`）。发现 Tailscale `ts-input` 链 `-s 100.64.0.0/10 ! -i tailscale0 -j DROP` 会丢弃 `tsbench0` 上的桥回包（SYN-ACK 重传、客户端 35 s 超时）；仅对测试接口临时执行 `iptables -I INPUT 1 -i tsbench0 -j ACCEPT`，清理时删除。生产 `TUN_NAME=tailscale0` 不受影响；改名会被同一规则丢弃（已写入 README 注意事项）。

### 14.1 新增缺陷：SOCKS 写线程不唤醒主循环（F2）

**定位**：修复前上传长尾（p75 0.257 s / p90 0.363 s / max 0.727 s，n=16）在 `tsbench0` 抓包（`tcpdump -i tsbench0`）显示：桥在对端最后一段 1240 B 后 ACK `win=528`，此后 205.9 ms 无任何桥→应用报文；直到应用侧 ~200 ms 零窗口/持久探针（528 B）到达，桥才回 ACK `win=32240` 并恢复满速。根因：`spawn_tcp_pumps` 写线程 `while let Ok(chunk) = out_rx.recv()` 消费有界通道（容量 8）后未 `waker.wake()`；通道满时主循环把数据放入 `out_retry` 并等待，`compute_timeout` 无立即唤醒条件，主循环睡到下一个 TUN 报文（即 ~206 ms 后的探针）才继续排水，smoltcp 窗口停在 528 B。属事件循环遗漏唤醒，非网络调度。

**改动**：`core/src/tunbridge/mod.rs` 写线程 `writer.write_all(&chunk)` 成功后调用 `waker.wake()`；新增回归断言 `tests/tunbridge.test.mjs`（Node 29/29）。

**修复前后对照**（32 MiB 单流，交替方向；修复前 n=16，修复后 n=24，均为独立复制）：

| 指标 | 修复前（`140edfb`，n=16） | 修复后（本轮，n=24） |
|---|---:|---:|
| 下载中位 | 0.168 s（191 MB/s），范围 0.136–0.172 | 0.170 s（189 MB/s），范围 0.166–0.172 |
| 上传中位 | 0.049 s（660 MB/s） | 0.048 s（667 MB/s） |
| 上传 p75 / p90 / max | 0.257 / 0.458 / 0.727 s | 0.049 / 0.053 / 0.057 s |
| 上传 >0.1 s 次数 | 6/16（0.256/0.257/0.257/0.453/0.462/0.727） | **0/24** |
| 桥 CPU（32 MiB 上传） | 6–8 ticks | 6–8 ticks（中位 7） |

### 14.2 TCP 缓冲大小扫描（预注册假设：本地桥上限是否受 32 KiB 缓冲限制）

每档 n=16，4 个分块（每块 4 次/方向），块内变体顺序 `(i + 块号) mod 5` 轮换，双向顺序奇偶交替；每次变体启动新桥进程并 warm-up。均 `bad=0`（160/160 + 基线 32/32）。

| TCP_BUF | 下载中位（MB/s） | 下载 p25–p75 (s) | 上传中位（MB/s） | 上传 p25–p75 (s) |
|---:|---:|---:|---:|---:|
| 8 KiB | 0.222 s (144) | 0.218–0.225 | 1.220 s (26) | 0.827–1.804 |
| 16 KiB | 0.199 s (161) | 0.195–0.200 | 0.165 s (194) | 0.062–0.322 |
| 32 KiB（默认） | 0.167 s (192) | 0.160–0.170 | 0.049 s (653) | 0.047–0.255* |
| 64 KiB | 0.150 s (213) | 0.145–0.155 | 0.040 s (800) | 0.039–0.041 |
| 128 KiB | 0.146 s (218) | 0.137–0.150 | 0.036 s (877) | 0.036–0.040 |

\* 该轮扫描运行在 F2 修复前；上传 p75 长尾由 F2 解释（见 14.1），修复后 n=24 已无超 0.1 s 样本。下载中位随缓冲单调上升：32→128 KiB 约 +14%，16→32 KiB 约 +19%，p25–p75 很窄（噪声不足以解释）；说明在隔离本机路径上缓冲确实参与上限约束，但这是“本地 TUN↔SOCKS 环回”上限，不能直接外推到经 tailscaled netstack 的 WAN 吞吐。**本轮不据此改生产 `TCP_BUF=32768`**（保持最小改动；若后续需要提升本地桥上限，优先按此表复测再议）。

### 14.3 simpleperf 热点与计数器（剖析构建：`CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=1`，不发布）

- 下载：2.00 s 样本、任务时钟 2.19 s、cycles 8.42e9、instructions 16.13e9（IPC 1.92）、branch-misses 10.6M（0.66%）、context-switches 132k；DSO 占比 kernel 69.7% / bionic libc 24.3% / nextd 5.9%；符号最高：`__memcpy_aarch64_nt` 18.1%、`_raw_spin_unlock_irqrestore` 14.1%、`ipt_do_table` 8.4%、`__arch_copy_to_user` 6.6%、smoltcp checksum 3.4%、`nextd::tunbridge::run` 0.86%。
- 上传：2.00 s 样本、任务时钟 0.83 s、cycles 3.17e9、instructions 5.60e9（IPC 1.77）；DSO kernel 79.5% / libc 9.0% / nextd 11.3%；符号最高：`_raw_spin_unlock_irqrestore` 14.4%、`__arch_copy_from_user` 11.7%、`ipt_do_table` 8.0%、smoltcp checksum 8.0%、`nextd::tunbridge::run` 1.16%。
- 注：profile 将进程发起的系统调用内核时间计入；加载循环在客户端进程创建/EOF 间有间隙，task-clock 占比不等于稳态饱和利用率。结论：桥开销以 TUN/回环/iptables 的逐包拷贝与系统调用为主，Rust 用户态（含 smoltcp 校验和）占比小，继续微调 Rust 参数空间有限。

### 14.4 真实 tailscaled 端到端尝试与限制

- 计划以主机（100.123.176.30）为 HTTP GET/PUT 服务端、Y700 在 native 与 userspace 模式间切换对照 32 MiB 单流。
- 实测网络：Y700→主机 `tailscale ping` 走 DERP `hkg`，323/459 ms，直连未建立；Y700→荣耀（100.98.76.77）走 DERP `lax`，4.86 s；主机自身 `tailscale status` 显示 `offline`；native 模式下 `curl` 1 MiB 15 s 超时仅收到 69,996 B（约 4.7 KB/s），Y700 到主机 LAN IP ping 虽通但无法用于尾网数据面。结论：该中继路径无法产生可信吞吐对照，**本轮不作端到端吞吐宣称**。
- **userspace 模式功能性验证（已部署修复版后执行）**：临时创建 `config/module.conf` `MODE=userspace` → `nextd restart`；8 s 后 `ip route get 100.123.176.30` → `dev tailscale0 table 52 src 100.100.100.1`；进程为 `tailscaled --tun=userspace-networking ... --socks5-server=127.0.0.1:1055` + `nextd _tun-bridge`；`status`：`verdict=ok / mode=userspace / backendState=Running / userspaceTun={running:true,pid:10546,tun:"tailscale0",route:"100.64.0.0/10",routeMetric:5} / diagnostics=[]`；经真实 tailscaled SOCKS 通路 `curl http://100.123.176.30:18099/ping` 返回 `code=200 t=0.193 s`（5 B）。随后删除覆盖配置、`nextd restart`，恢复 `verdict=ok / mode=native / backendState=Running / ipv4=100.115.103.14`、路由回到 `src 100.115.103.14`，桥进程退出；`adbd` 仍为 `state=ok`，调频恢复 `schedutil`，隔离测试目录/临时 iptables 规则已清理，模块备份 `/data/local/tmp/tsnext-backup-r3-20261220.tar.gz`（18 MB）。
- 部署校验：设备 `nextd` md5 `b632b26ed2a30c5bfa6c3c67e390f6c7`（修复版）；模块 manifest `sha256sum -c` 全部 OK。未验证：真实低延迟直连路径下的 native vs userspace 吞吐；UDP 在写线程改动后的回归（本轮只改 TCP 写线程，不影响 UDP，但未重跑真机 UDP 端到端）。

**证据链**：
```
改动：SOCKS 写线程消费 out_rx 后唤醒主循环（core/src/tunbridge/mod.rs:271+）；回归断言 tests/tunbridge.test.mjs
目标 / 约束：消除上传 ~200 ms 停顿；提高证据强度（n≥16、分块交错、分位数）；不改协议/路由/安全边界；native 零影响
前后对比：见 14.1 表（上传 p75 0.257→0.049 s、max 0.727→0.057 s、>0.1 s 4/16→0/24；下载中位 0.168→0.170 s 持平）
扫描：8/16/32/64/128 KiB 各 n=16，下载 144/161/192/213/218 MB/s、上传 26/194/653/800/877 MB/s（中位）
剖析：kernel 69.7/79.5%、libc 24.3/9.0%、nextd 5.9/11.3%（下载/上传）；smoltcp checksum 3.4/8.0%
证据：temp/bench/{build_variants.sh,device_lib.sh,device_sweep.sh,device_block.sh,device_profile.sh,device_tailcap.sh}；原始 base_n16.out / sweep_n16.out / base_fix_n24.out / upcap.pcap / simpleperf_*.txt
副作用/未验证：隔离测试需临时放行 tsbench0 INPUT；真实 tailscaled 端到端因 DERP(hkg 323–459 ms) 无法测吞吐，仅功能验证；生产缓冲保持 32 KiB
回滚：git revert 本轮修复 commit（同时删除对应测试断言/文档）
```

**稳定性判定**：
- 目标条件：Y700 / Android 16 / SukiSU / `tsbench0` 隔离 TUN + 本机 SOCKS5 / 32 MiB 单流 / `performance` 调频 / warm-up 4 MiB。
- 实际执行：基线 n=16 双向（32/32 bad=0）；扫描 5 档 ×16×2（160/160 bad=0）；修复后 n=24 双向（48/48 bad=0）；pcap 4 次上传（其中修复前长尾 1 次捕获到 205.9 ms 间隙）；simpleperf 下载/上传各 1 次记录（4 s 采样）与 2 s stat。全部符合预期。
- 失败明细：F2（写线程缺少唤醒）已修并回归；环境侧 `ts-input` 丢包归测试网卡命名（生产名称不受影响），已记入 README。无其它失败。


## 15. USB 调试控制与三段式静默授权（2026-12-20 凌晨）

**需求**：WebUI 新增两个独立控制——①「USB 调试」开关＝系统 `adb_enabled`（关闭即停止 adbd，全部 ADB 断开）；②「静默 USB 调试」为**三段式**：`off` / `privileged`（仅经本模块 Tailscale 地址连接的设备免弹窗）/ `all`（任意公钥免认证）。默认 `off`。

**实现要点**：
- `adb-usb-on/off`：`settings put global adb_enabled 1/0`；关闭时清空 `service.adb.tcp.port` 并 `ctl.stop adbd`；`adbd_tick` 按主开关与静默模式统一计算目标（是否停 adbd / TCP 端口 / 是否代理 / 是否 `ro.adb.secure=0`），`adbdKeep` 在总开关关闭期间暂停。
- `adb-silent off|privileged|all`：
  - `privileged`：`nextd _adb-proxy <adbdPort> <内部端口>`（内部默认 5355；若 `adbdPort=5355` 内部用 5356）；adbd 监听内部端口，代理监听对外端口；仅本地地址在 `100.64.0.0/10` 的连接启用握手指纹解析，其余（LAN/其他）原始透传。代理解析 ADB 24 字节包头，在 `AUTH` 且 `arg0=3`（RSAPUBLICKEY）时校验公钥格式（base64 解码长度 524）、去重后追加到 `/data/misc/adb/adb_keys`，**不转发该包**并关闭连接；adbd 每次校验重读 `adb_keys`，标准 adb server 自动重连（~250 ms）后签名通过，不触发框架确认弹窗。代理为守护子进程，`PR_SET_PDEATHSIG` 防孤儿，SIGCHLD 回收，失败 1→60 s 退避重启。
  - `all`：读取并保存原 `ro.adb.secure` 至 `config/adb-secure-orig`，`resetprop -n ro.adb.secure 0` 后重启 adbd；切回 `off`、总开关关闭、模块禁用/停止或守护退出时恢复并重启 adbd。
  - 选择 `privileged` 自动开启 `adbdKeep`；`adbd-off` 在 `privileged` 模式下返回拒绝消息，需先切回 `off`。
- 状态/UI：`status.adbd` 新增 `usbDebugging, silent, silentActive, proxyRunning, backendPort, secureOverride, autoAuthorized, lastAutoHost, lastAutoAt, policyError`；诊断 `adb-silent-not-ready`；WebUI 设置页新增「USB 调试」卡（总开关 + 三段式分段控件 + 危险确认），命令加入 CLI 白名单；`logic.js` 新增纯函数 `adbSilentLabel/Description/Hint/Command`。
- 边界：不模拟触控/UI、不做 `adb pair`、不读取其他应用密钥；只在 Tailscale 来源连接实际提交公钥时追加；`all` 关闭认证为显式高风险管理操作。

**测试（主机）**：Rust 29/29（新增 `proxy_backend_port`、`adbproxy` Tailscale 网段与公钥格式判定、`adbSilent` 解析与应用断言）；Node 33/33（新增三段式 helper/命令、设置页卡片/按钮/确认文案、代理边界与 `adb_keys` 限定断言）。

**真机验证**（Y700 TB322FC / Android 16 / SukiSU / 尾网 adb `100.115.103.14:5354`，2026-12-20 01:34–01:47）：
1. **独立代理预演**（在旧守护运行下直接启动新二进制 `_adb-proxy 5356 5354` → 真实 adbd）：新建临时 adb HOME/独立 server port 5043 连接 `100.115.103.14:5356`；首次 `adb connect` 输出 `failed to authenticate`，约 4 s 后 `adb devices` 为 `device`，`adb shell echo silent-ok` 成功；`adb_keys` 2→3 行，代理统计 `autoAuthorized=1`、`lastHost=analytical-cn@…`；清理第 3 行后恢复 2 行，主 adb 连接不受影响。
2. **`privileged` 上线**：部署新二进制（`nextd md5 19c442ac…`）→ `adb-silent privileged` 返回模式说明；`status`：`usbDebugging=true / silent=privileged / silentActive=true / proxyRunning=true / backendPort=5355 / listening=true / state=ok`，`service.adb.tcp.port=5355`，进程 `nextd _adb-proxy 5354 5355`；再以全新临时 adb 密钥（独立 HOME/port 5043）连 `:5354`：首次打印 `failed to authenticate`，4 s 后 `device`，`shell echo privileged-silent-ok` 成功；`adb_keys` 2→3、`autoAuthorized=1`，随后清理回 2 行。
3. **`all`**：`adb-silent all` → `silentActive=true / secureOverride=true / proxyRunning=false / backendPort=0`，`getprop ro.adb.secure=0`、`service.adb.tcp.port=5354`、无代理；全新临时密钥（port 5044）`adb connect` **直接** `connected to`、`device`、`echo allow-all-ok` 成功，`adb_keys` 保持 2 行（未写密钥）。
4. **`off` 恢复**：`adb-silent off` → `silentActive=false / secureOverride=false / proxyRunning=false`，`ro.adb.secure=1`、`port=5354`、adbd 新 PID 监听，代理进程消失。
5. **总开关关闭/恢复（静默 off）**：使用移入 root cgroup 的一次性脚本（adbd 停止会杀掉其 cgroup 内进程，root cgroup 可存活）在 6 s 后调用 `adb-usb-on`；关闭命令后实测 `en=0`、`adbd` 空、`service.adb.tcp.port` 空；重新开启日志 `en=1`、adbd PID 恢复、`prop=5354`，最终 `verdict=ok / native / Running / 100.115.103.14`、`adbd=ok`。
6. **总开关关闭/恢复（静默 privileged）**：同上守护脚本；修复后 6 s 观察窗口内 en=0、adbd 空、代理进程消失；恢复后自动回到 `backendPort=5355`、`proxyRunning=true`、`silentActive=true`，`en=1`。最终已切回 `off` 并清理测试密钥/脚本/临时 adb。

**发现并修复的缺陷**：
- F1：`config::load()` 未把 `settings.adbSilent` 写入 `Config`（`apply_adbd_settings` 漏接），表现为命令保存成功但下一个 tick 回退 `off`。修复：并入 `apply_adbd_settings` 并加单测/断言。
- F2：`adb-usb-off` 处理器调用同步等待 adbd 停止并在超时时返回 `Err`，导致未更新 `adb_usb_cache`/未触发策略 tick，旧静默代理在总开关关闭期间残留数秒。修复：关闭路径改为非阻塞下发 stop/清端口并直接返回成功；由策略 tick 先停代理再等待/清理 adbd。复测：关闭后总开关关闭阶段代理退出、恢复后重新按模式启动。
- F3（文档/环境）：`adbKeys` 清理需原地截断以保留 owner/perl；测试使用临时 adb HOME 在 workspace `temp/adbhome`（用完删除）；root 守护测试进程需迁移到 `/sys/fs/cgroup/cgroup.procs` 才能跨 adbd 停止存活。

**限制/未验证**：
- `privileged` 仅 IPv4 Tailscale 来源（`100.64.0.0/10`）；`MODE=userspace` 下入站尾网 ADB 不可达（同既有特性）；LAN/USB 连接不经自动授权路径；首次 `adb connect` 可能显示一次 `failed to authenticate` 后自动重连成功。
- `all` 通过 `resetprop` 改 `ro.adb.secure`，若守护被 `kill -9` 不会自动恢复；重启后由守护首个 tick 重新应用（adbd 早期启动到首个 tick 之间可能有短暂窗口）。
- 未做 UI 真机截图/点击验证（遵守无用户同意不截屏/不模拟触控）；前端通过静态断言、Node 33/33 与设备 webroot 文件 md5 校验确认。
- `status` 每次实时调用 `settings get global adb_enabled`，实测 `queryMs≈22 ms`（此前 11 ms）。

**证据链**：
```
改动：core/src/{adbproxy.rs(新), adbd.rs, config.rs, daemon.rs, paths.rs, main.rs, status.rs}、web/{index.html,assets/{logic.js,app.js,style.css}}、tests/{adbd,webui}.test.mjs、README/CHANGELOG/docs
测试：cargo test 29/29；node --test 33/33；设备端：mode off/privileged/all 切换状态断言、fresh key 连接（privileged 自动授权 / all 直连）、master off/on 守护脚本（en/adbd/port/proxy 记录）
证据：/data/local/tmp/usb_cycle.log、run/adb-proxy.json、logs/adb-proxy.log、nextd.log；部署备份 /data/local/tmp/tsnext-backup-r4-20261220.tar.gz；设备 nextd md5 19c442ac7e2697f2d17f5b74625b3d5e
回滚：git revert 本轮 commit 后重新 build/deploy；或恢复备份 r4 并重启 daemon（旧版 nextd b632b26e）
副作用：默认新增一次 settings get（status +11 ms）；`all` 会全局关闭 adbd 认证；切换模式/端口重启 adbd 导致现有 ADB 短暂断开
```


## 16. WebUI：回滚搬动 + 自动恢复登录合并（2026-12-20 凌晨）

- 回滚：revert `1b43805`（将自动恢复登录/服务控制/诊断日志搬入引擎页的提交），恢复原页面归属；服务控制、详细诊断与日志仍在设置页，未删。
- 合并：`web/index.html` 删除设置页的自动恢复登录开关卡，将 `auto-auth` 总开关并入状态页自动恢复登录卡标题行（`auth-badge` 胶囊 + 开关）；`web/assets/app.js` 在 `renderStatusPage` 内渲染开关、合并操作区 `auth-actions`（打开登录助手 / 立即重试自动恢复 / 在浏览器打开登录页），移除 `renderSettingsPage` 的开关与 `settings-auth-actions` 渲染；`web/assets/style.css` 增加 `.card-title .pill { margin-left: auto; }`。
- 测试：Node 34/34（新增 `auto-login switch is merged into the status page card`，断言 4 个 id 只在状态页、设置页不含 `auto-auth`、无 `settings-auth-actions`、CSS 规则与立即重试按钮存在，设置页仍保留服务控制与诊断日志）；`node --check` 通过。
- 限制：未真机截图/点击；部署后以设备 webroot 文件 md5 与 manifest 校验确认。


## 17. WebUI：ADB 独立页、静默点选即应用、服务控制精简（2026-12-20 凌晨）

- 三分支：① 删除设置页「服务控制」卡，禁用模块交给管理器；`logic.js` `secondaryActions` 在状态页出现「重启服务」的位置同时给出「禁用服务」（`stop`，带确认），`starting / daemon-down` 不再重复输出两个「重启服务」。② 新增第 4 个页签「ADB」（`#page-adb`，终端图标），迁入 `adb-debug-card` 与 `adbd-card`；`tabbar` 改 4 列；`app.js` 新增 `renderAdbPage()` 并由 `renderAll()` 调用；`renderSettingsPage()` 仅剩局域网模式。③ 静默 USB 调试去除 `adb-silent-apply` 按钮：点选即设置 `silentDraft` 并调用 `handleAction("apply-adb-silent")`（原有三态确认保留，取消/同值回退选中态；操作收尾按 `status.adbd.silent` 回填）。
- 测试：Node 35/35（更新 `secondary actions stay context aware`、`settings page has USB debugging master switch...` 去掉 `adb-silent-apply` 断言并断言即时调用；新增 `ADB has its own page and home shows disable-service beside restart`，断言 ADB 页归属、4 列 tabbar、无服务控制卡/禁用模块按钮、`stop` 确认文案）；`node --check` 通过。
- 限制：未做真机截图/点击；部署后以设备 webroot 文件 md5 与 manifest 校验确认。


## 18. WebUI：ADB 与设置页签换位（2026-12-20 凌晨）

- 调整：`web/index.html` 交换 tabbar 中 `data-tab="settings"` 与 `data-tab="adb"` 按钮、以及 `#page-settings` 与 `#page-adb` 两个 section，顺序变为 状态 / 引擎 / ADB / 设置；`app.js`/`logic.js`/`style.css` 无改动（`setTab` 按 `data-tab` 切换，不依赖顺序）。
- 测试：Node 35/35（`ADB has its own page...` 新增正则断言 tab 顺序 `["status","engine","adb","settings"]`、page section 顺序一致、`#page-adb` 位于 `#page-settings` 之前）。
- 部署：仅推送 `webroot/index.html` 并重建 manifest；未重启守护。


## 19. WebUI：页面嵌套修复与收款码图片内嵌（2026-12-20 凌晨）

- 资源：`web/assets/donate-wechat.png` 复制自用户提供的微信支付收款码图（1308×1781 RGBA PNG，174 KB，md5 `7cd5a083f5d4a56d0dcef54f95d00d4d`），未重编码/未裁剪，保证二维码可扫。
- 布局：设置页关于卡上方内嵌 `#donate-card.donate-card`（绿色高亮：`#07c160` 徽标 + 径向渐变底 + 1.5 px 绿色描边），展示支持作者开发的微信收款码；二维码按钮 `#donate-qr-btn[data-donate="open"]` 最大宽 320 px（`min(78vw, 320px)`），全屏浮层 `#donate-modal` 位于 `</main>` 外、默认 `hidden`，含关闭按钮 `[data-donate="close"]` 与提示文案。
- 交互（`app.js`）：`document` 级 `[data-donate]` 点击代理打开/关闭浮层；打开时 `document.body.style.overflow = "hidden"`，点遮罩（`event.target === donateModal`）或 Esc 关闭；未改动任何命令/状态。
- 缺陷修复：上一轮换位的 `web/index.html` 存在多余/缺失 `</section>`（`#page-adb` 后两个闭合、`#page-settings` 未闭合），本轮已修正；Python `html.parser` 栈校验无错误/无未闭合。测试新增标签开闭计数断言防止复发。
- 测试：Node 37/37（新增 2 条：标签平衡、收款码展示块/PNG/浮层交互与 CSS）；`node --check` 通过。
- 限制：未做真机截图/点击验证；未实际扫码验证（二维码原图未改动，风险仅在显示尺寸：随手扫建议点图放大）。


## 20. KernelSU 热安装协议（2026-12-20）

- `customize.sh`：`KSU_HAS_HOT_INSTALL=true` 时导出 `MODULE_HOT_INSTALL_REQUEST=true`、`MODULE_HOT_RUN_SCRIPT=hotinstall.sh`，并以 `HOT_INSTALL=true` 跳过原有的活动目录镜像与 `nextd shutdown`；未检测到协议时行为不变。
- `hotinstall.sh`：定位自身模块目录，依次 `nextd shutdown`、等待 `/data/adb/tailscaled-next/run/nextd.sock` 退出（最多 8 s）、对残留 PID `kill -9`、`nextd boot &` 启动新版本；无 `system/` 等仅开机生效内容。
- 构建/测试：`scripts/build.sh` 拷贝并 `chmod 0755 hotinstall.sh`，纳入 `manifest.sha256`；Node 断言检查协议变量、3 处 `HOT_INSTALL` 门控、热脚本内容与可执行位。
- 限制：真机 KernelSU 管理器内的热刷入流程未自动执行（需在管理器界面刷入）；已用 `sh -n` 校验脚本语法，并在 Y700 上手动执行 `hotinstall.sh` 验证停止旧守护并启动新版本。
- 版本：`beta1004`，Release 资产 `Tailscaled-Next-beta1004.zip`。
