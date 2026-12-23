# 更新日志

本文件记录 Tailscaled Next 的版本变更与升级注意事项。安装与使用说明见 [README](README.md)，适用范围与验证记录见 [docs/scope.md](docs/scope.md) 与 [docs/verification-beta1001.md](docs/verification-beta1001.md)。

## beta1007-dev.2 — 2026-12-23

问题归因诊断（dev 验证版，versionCode `100702`）：

- `status` 新增 `diagnosis`：`cause`（`ok / network / dns / account / engine / config / adb / starting / unknown / none`）+ `label / summary / advice / evidence`；只用已有证据（Health 原文、后端状态、鉴权状态、diagnostics 项），不新增网络探测。
- 判定顺序：配置错误 → 引擎（守护/进程/本地 API/网卡/转发桥/引擎无效）→ DNS（`lookup`、`no such host`、`server misbehaving` 等，先于通用网络关键词）→ 网络（`health_is_network` 关键词及 `x509`、`intercepted`、`connection refused`、`controlplane`）→ 账号（`NeedsLogin` / 密钥过期 / 待审批，附自动登录状态与最近错误）→ 启动中（`Starting/NoState`）→ ADB → 未归类；`ok/stopped/disabled` 不算故障。匹配不了明确返回「未归类」，不猜。
- 状态页连接信息卡新增「诊断」行（显示归因标签，悬停看摘要）；`nextd diagnostics` 报告顶部新增「归因 / 建议 / 依据」。
- 测试 Rust 40、Node 50。

## beta1007-dev.1 — 2026-12-23

尾网节点列表（dev 验证版，versionCode `100701`）：

- `status` 新增 `peers` 数组：从 Tailscale 本地状态的 `Peer` 映射投影出 `name / host / online / ipv4 / direct / relay / os / lastSeen`（在线在前、按名称排序）；只复制展示所需字段，不含节点密钥等私有材料，不进 probe 缓存、不写日志。
- WebUI 状态页新增「尾网节点」卡：每台设备显示在线状态点、名称、尾网 IPv4、直连或中继节点、系统，可一键「复制 IP」；节点名等字段一律用文本节点渲染，避免名称注入 HTML。
- 测试 Rust 39、Node 49。

## beta1006 — 2026-12-23

正式版（versionCode `100600`，由已验证的 dev `beta1006-dev.3` 产物提升）：

- **断连自愈**：登录助手被杀后守护按「存活进程广播 → root 直接拉起前台服务（带 auth_url/providers）→ 广播并校验进程 → LoginActivity 兜底」四级拉起，每 5 分钟检查保活（被 ROM 拦截退避 15 分钟）；登录助手 APK 增加 `BootReceiver`（开机/更新后自启）与 `AuthReceiver` 自启服务；自动恢复登录 3 次失败 5 分钟后自动重试；`tailscaled` 后端持续 60 s Starting/NoState 或本地 API 不可用时自动重启（退避 60–600 s）。
- **启动环境归一化**：托管子进程固定工作目录为模块数据目录并注入可写的 `TS_LOGS_DIR`/`HOME`/`TMPDIR`，修复部分 ROM（如荣耀 MagicOS）以已删除 cwd / 无效 TMPDIR 启动守护导致 Tailscale `logpolicy` 初始化 panic、`tailscaled` 永不就绪。
- **USB 偏好与 ADB 保持**：`usbpref::apply_mode` 应用系统默认 USB 配置后，若 `adb_enabled=1` 且当前组合丢失 ADB，则 `svc usb setFunctions <mode>,adb` 恢复当前组合（不改保存的默认偏好）；充电重应用仅对已保存的 `usbDefault` 生效；守护开机与充电边沿重应用前，若 `adb_enabled` 明确为关闭则先恢复 USB 调试开关（仅在明确读到关闭时动作）。
- **CLI 健壮性**：`nextd` 输出在管道提前关闭（如 `nextd status | head`）时忽略断管，不再触发 EPIPE panic。
- **打包与发版链**：按框架规范 v0.3.1 整理——版本适配器按「基线 → 通道 → 序号」计算并迁移 `version-state/baseline.json`；部署目标逐行记录；部署后读取设备版本前等待 adb/尾网重连；行为脚本目录归位、工程差异外置到 `adapters/project.sh`、release 提升改用框架注入的 `FRAMEWORK_VERIFIED`，构建不再依赖工程父目录模板。
- **发行说明**：Release 资产 `Tailscaled-Next-beta1006.zip` 由 dev 验证包仅替换 `module.prop` 与 `manifest.sha256` 再封装，其余成员逐字节一致；`update.json` 指向 `beta1006`（versionCode `100600`）；Rust 38 / Node 48 测试通过。

## beta1006-dev.3 — 2026-12-23

充电/开机恢复 USB 调试（dev 验证版，versionCode `100603`）：

- `reapply_usb_default_on_charge` 在线程里先判断 `adbd::usb_enabled() == Some(false)` 才调用 `set_usb_enabled(true)`（仅在明确读到关闭时恢复，读不到不猜），**再** `apply_mode`——顺序不可反，否则应用后可能退化成无 ADB 接口；护栏复用已保存 `usbDefault` 非空。
- `run_loop` 启动时无条件调用一次 `reapply_usb_default_on_charge("startup")`（去掉仅充电门槛），覆盖设备不充电开机也被 ROM 清零 `adb_enabled` 的情况；充电边沿仍走 uevent。
- 测试 Node 48（新增恢复顺序、开机调用两条断言）。

## beta1006-dev.2 — 2026-12-22

按框架规范 v0.3.1 严格整理打包链条（dev 验证版，versionCode `100602`）：

- 打包链目录归位：`scripts/` 只保留行为脚本（一个文件一个行为），`scripts/promote-release.py` 移入 `lib/`；旧版 `lib/legacy/` 与 `chain.sh` 移出仓库；模块模板 `META-INF` 收进 `lib/module/`，构建不再依赖工程父目录 `../Kernelsu-Tailscaled`。
- 行为脚本严格使用框架状态与产物登记：dev `verify` 不再自写 `verified-baseline.json`，release 提升与溯源改用框架注入的 `FRAMEWORK_VERIFIED`；`build`/`package` 输出相对工程根的 `artifacts`（路径→sha256）供框架写验证记录；manifest 改记完整 commit 哈希。
- 工程差异外置到 `adapters/project.sh`：`MODULE_DIR`/`MODULE_PROP_REL`/`ARCHIVE_MANIFEST`/`RELEASE_WHITELIST`/`GIT_REMOTE`/`GIT_BRANCH`/`RELEASE_BODY` 等，行为脚本与 `lib` 辅助脚本不再硬编码模块路径、包名、远端分支或 tag；`lib/deploy-device.sh` 改为由宿主传入模块 ID/包名/APK 名。
- `version-state/` 加入 `.gitignore`（框架在 commit 之后写游标，若纳入 git 会弄脏工作区并导致 release HEAD 漂移）；对应规范条文同步修正。
## beta1006-dev.1 — 2026-12-21

发版链规范 v0.3.1 迁移与版本基线修复（dev 验证版，versionCode `100601`）：

- `adapters/version.py` 按规范 §3 迁移：`release` 版本对应当前稳定基线 `betaN`，`next` 只推进本通道序号，`bump` 返回 `N+1`（release 成功后框架自动推进基线并归零两通道序号，下一轮 dev 自动落到新基线）；`compare` 顺序改为「基线→通道（dev<release）→序号」；dev 序号 ≥100 显式抛错防止 versionCode 溢出。
- `version-state/` 迁移为新布局：`baseline.json`（`1006`，上一正式版 beta1005 发布后应 bump 到的稳定基线）+ `dev`/`release` 仅存序号；修复自定义适配器工程缺少 `baseline.json` 时 dev 链报 `invalid literal for int() with base 10: '0.0.0'` 以及正式版发布后 dev 基线停留在旧值、低于线上 `versionCode` 导致 KernelSU 误报更新的问题。
- `scripts/verify.sh` 基线记录改用完整 commit 哈希；部署后读取设备版本前等待 adb/尾网重连（最多 12 次、每秒重试）。
- `scripts/deploy.sh` 的 `deployed-targets` 改为每行一条「名字 serial」，修复多设备时 verify/rollback-deploy 把整行当一条目标解析的问题。
- 配套框架（规范 v0.3.1）：自定义适配器缺 `baseline.json` 提前报明确迁移提示；沙箱检查错误带检查编号与操作名；行为超时杀整个进程组；只读 verify 失败也回滚前面已成功的 commit/deploy；`status` 尾行读取不再加载整个审计文件。
## beta1005-dev.20 — 2026-12-21

USB 偏好应用后始终保留 ADB（dev 验证版，versionCode `100520`）：

- `usbpref::apply_mode` 应用默认 USB 配置后，只要 `adb_enabled=1` 且当前组合不含 ADB，就调用 `svc usb setFunctions <mode>,adb`（`none` 时为 `adb`），不再要求应用前原本含 ADB；修复荣耀等 ROM 在 `setScreenUnlockedFunctions` 覆盖组合时丢掉 USB ADB 接口的问题。
- 测试 Rust 38 条、Node 46 条。
## beta1005-dev.19 — 2026-12-21

dev 通道基线对齐正式版 beta1005（versionCode `100519`）：

- `version-state/dev` 基线由 1004 提升为 1005；`module.prop` 升至 `beta1005-dev.19` / `100519`，避免远程 `update.json`（beta1005 / `100500`）大于本地 dev 版本码而让 KernelSU 管理器误报可更新。
- 远程 `update.json` 的 versionCode `100500` 仍小于本地 `100519`，KernelSU 管理器按「远端 > 本地」严格比较时不再提示更新；下一正式版 beta1006（`100600`）仍保持全局单调。
## beta1004-dev.18 — 2026-12-21

CLI 管道断开不再崩溃（dev 验证版，versionCode `100418`）：

- `nextd status` / `logs` / `diagnostics` 等命令输出改为忽略 EPIPE（`util::print_stdout_*`），修复 `nextd status | head` 时 Rust `println!` 触发 `failed printing to stdout: Broken pipe` 并 abort 生成 tombstone 的问题。
- 荣耀 PPG-AN00 已热部署 dev.17 验证：tailscaled 163 ms 就绪、约 5 s 回 Running、USB ADB 与尾网 ADB 同时在线。
## beta1004-dev.17 — 2026-12-21

USB 偏好保留 ADB 接口 + 热部署重启竞态修复（dev 验证版，versionCode `100417`）：

- `usbpref::apply_mode` 在应用默认 USB 配置前记录当前组合是否包含 ADB；部分 ROM（荣耀 MagicOS）会把当前 USB 组合整体替换为所选数据功能并去掉 ADB 接口。若应用前含 ADB、USB 调试仍开启且应用后丢失，则调用 `svc usb setFunctions <mode>,adb`（`none` 时为 `adb`）恢复当前组合，不改动已保存的默认偏好。
- `lib/deploy-device.sh` 在 `nextd shutdown` 后等待旧守护释放 flock（最多 6 s，超时强制结束）再启动新守护，并以 `setsid` 拉起 `nextd boot`，避免旧进程仍持锁时新守护静默退出、导致设备无守护运行。
- 测试 Rust 38 条（新增 `has_adb` 判断）、Node 46 条。
## beta1004-dev.16 — 2026-12-21

充电重应用收敛为仅作用于已保存选择（dev 验证版，versionCode `100416`）：

- `reapply_usb_default_on_charge` 在 `next-settings.json` 未保存 `usbDefault` 时直接跳过并记录日志，不再回退套用系统当前默认；避免从未在 ADB 页选择过的设备（如荣耀默认 `none`）在充电时被改成仅充电、丢失 USB ADB 接口。ADB 页提示同步说明未保存时不改写。
- 测试 Node 46 条（新增已保存选择才重应用断言）。
## beta1004-dev.15 — 2026-12-21

修复部分 ROM 下 tailscaled 启动即 panic、永不就绪（dev 验证版，versionCode `100415`）：

- 根因（荣耀 PPG-AN00 / MagicOS，Android 17）：模块管理器用 `cwd=/dev/tmp`（已删除）、`TMPDIR=/dev/tmp`、无 `HOME` 的环境启动 `nextd`；Tailscale 1.106.5 `logpolicy.LogsDir` 找不到可写位置，启动即 `panic: no safe place found to store log state`，`nextd` 每 60 s 重试均 6 s 超时，tailscaled 从未就绪，表现为断连后无法自愈。
- 修复：`escaped_command` 为所有托管子进程固定 `current_dir` 为模块数据目录，并注入可写的 `TS_LOGS_DIR=<data>/logs`、`HOME=<data>`、`TMPDIR=<data>/run/tmp`；`run()` 启动时同步归一化守护进程自身的 cwd/环境（`tailscale` CLI、`am` 等继承调用同样受益）。显式 `service_env` 项仍优先。
- 测试 Node 45 条（新增子进程环境断言）。
## beta1004-dev.14 — 2026-12-21

断连自愈修复（荣耀等 ROM 杀后台场景，dev 验证版，versionCode `100414`）：

- **登录助手自动拉起**：`start_helper` 不再因 `pidof` 为空直接失败；顺序改为存活进程 TRIGGER 广播 → root `am start-foreground-service` 带 `auth_url/providers` 拉起 `.SilentAuthService` 并轮询进程存活 → 再次广播等待进程 → `LoginActivity` 带 `auth_url` 兜底（已保存 cookie 时 auto.js 自动完成并关闭）。守护 `ensure_helper_service` 每 300 s 检查助手存活，死亡即尝试拉起（ROM 拦截时 900 s 退避并写日志）。助手 APK：`AuthReceiver` 在服务实例为空时自行 `startForegroundService`；新增 `BootReceiver` 处理 `BOOT_COMPLETED` / `MY_PACKAGE_REPLACED`；`auto.js` 页面轮询 500/400→250/200 ms。
- **自动恢复登录失败后自愈**：`trigger_auth` 触发即记录 `lastAttemptAt`；`check_auth` 在 `failed`（连续 3 次失败）满 300 s 后自动清零重试，不再永久停摆。
- **后端卡死重启**：`maybe_restart_stuck_backend` 在 tailscaled 存活但后端持续 60 s 处于 `Starting/NoState` 或本地 API 不可用时重启 tailscaled，退避 60→600 s，恢复 `Running` 后重置。
- 测试 Rust 37、Node 44。

## beta1005 — 2026-12-21

正式版（versionCode `100500`，由已验证的 dev `beta1004-dev.13` 产物提升；版本号按正式通道递增）：

- **支持开发入口**：设置页关于卡内亮绿色「支持开发」入口，点开独立弹层显示 CurrentFish 关于页同款紧凑微信收款码（`web/assets/donate-wechat.png`，660×660）；自动恢复登录成功累计计数（`status.auth.successCount`），第 5 次时在 WebUI 自动弹出一次支持开发提示。
- **默认 USB 配置（ADB 页）**：读写系统 `UsbDeviceManager` 默认 USB 偏好（仅充电 / 照片传输 / 网络共享 / MIDI / 文件传输），点选即写入 `svc usb setScreenUnlockedFunctions` 且持久化 `usbDefault`；充电时由 `NETLINK_KOBJECT_UEVENT`（power_supply battery/usb）事件驱动再应用一次；不常驻轮询或改写 configfs。
- **WebUI**：统一 `.segmented` 分段控件独立边界与选中态（亮/暗主题对比度修正）；关于卡/支持入口、自适应轮询（稳态 12 s、重连/异常 2 s）。
- **性能与重连**：`stop` 并发 SIGTERM 子进程（272→110 ms）；`restart` 275–295 ms；`nextd status` 慢探测 TTL 缓存 `run/probe-cache.json`（热态中位 37→12 ms；prefs 仅缓存状态字段）；守护稳态 60 s 窗 CPU ticks 25→9、syscr 19,283→269、`runtime.json` 仅变化时写入；tailscaled 启动 `TS_DISABLE_FEATURE=captiveportal` 跳过阻塞的 HTTP 门户探测，重连 `spawned tailscaled`→`Running` 由 7–9 s 降至 3 s（约 -60%）。
- **发行说明**：Release 资产 `Tailscaled-Next-beta1005.zip` 由 dev 验证包仅替换 `module.prop` 与 `manifest.sha256` 再封装，其余成员逐字节一致；`update.json` 指向 `beta1005`（versionCode `100500`）；Rust 37 / Node 43 测试通过。

## beta1004-dev.13 — 2026-12-21

重连实测与改动收敛（dev 验证版，versionCode `100413`）：

- 复测 dev.12 的 pidfd 监听：守护原有 SIGCHLD 处理已通过信号管道在子进程退出时唤醒并立即执行 `check_children`；`kill -9 tailscaled` 实测同秒记录退出、1 s 后重启、4 s 回到 Running。pidfd 属重复机制且无额外收益，本版移除 `core/src/daemon.rs` 的 pidfd 字段/poll/单测，仅保留 `TS_DISABLE_FEATURE=captiveportal`。
- 重连恢复实测（Y700 TB322FC / Android 16，同机）：3 次 `restart` 的 `spawned tailscaled`→`backend -> Running` 均为 3 s（19:09:25→28、19:09:30→33、19:09:34→37）；改前同日基线 7–9 s（18:34:05→14、18:35:07→16、18:41:04→13、18:43:31→38、18:48:53→18:49:01），约 **-60%**。tailscaled 日志 `Starting -> Running` 同秒完成、无 `DetectCaptivePortal`、`active extensions` 不含 captiveportal；剩余约 2 s 为控制面 TLS/RegisterReq/netmap RTT，159–212 ms 为引擎就绪。
- 60 s 稳态窗（dev.12，含 pidfd 结构）：CPU ticks +10、syscr +252、wchar +0，与 dev.11（+9 ticks / +269）同量级；移除 pidfd 后结构回到 dev.11，无轮询或预算变化。
- 测试 Rust 37、Node 43。

## beta1004-dev.12 — 2026-12-21

重连恢复加速：关闭会拖慢 netcheck 的 captive-portal 探测 + pidfd 事件驱动子进程退出（dev 验证版，versionCode `100412`）：

- `spawn_tailscaled` 的 `service_env` 增加 `TS_DISABLE_FEATURE=captiveportal`：关闭 Tailscale 的 captive-portal 特性及其 netcheck 钩子——该钩子在每次完整 netcheck 里执行 `GET http://controlplane.tailscale.com/generate_204` 并阻塞在 `<-captivePortalDone` 后才完成报告，`Starting -> Running` 会被它多拖数秒；本模块不使用 Tailscale 的门户告警，系统连通性检查保留。
- `core/src/daemon.rs`：对 tailscaled / web / tun_bridge / adb_proxy 子进程调用 `pidfd_open` 并把 pidfd 加入主循环 `poll` 集合；子进程意外退出时立刻唤醒（`check_children` + 立即 `tick` 调度重启），不再等下一个 10 s 稳态健康巡查；内核不支持 pidfd_open 时保持原 tick 回收路径。停止/回收时关闭对应 pidfd。
- 测试 Rust 38 条（新增 pidfd 子进程退出/降级用例）。

## beta1004-dev.11 — 2026-12-21

修正 probe 缓存内容并完成优化实测（dev 验证版，versionCode `100411`）：

- `core/src/probe.rs` 缓存升级 schema v2（旧文件自动忽略）：prefs 先经 `status_prefs_from` 只保留 `acceptRoutes / acceptDNS / exitNode / exitNodeAllowLanAccess / advertiseRoutes`，不再把含私有节点/锁密钥字段的原始 localapi prefs 写入 `run/probe-cache.json`；`status.rs` 直接使用筛选后的缓存值。新增单测断言缓存不含 `privkey` / `Config`。
- 实测（Y700 TB322FC / Android 16 / 同机有限样本）：
  - `status`：热态 n=5 12–14 ms（中位 12 ms；改前 n=3 36–42 ms，中位 37 ms，约 -68%），冷态（删缓存）n=5 34–58 ms 中位 39 ms。
  - 服务启停：`stop` 110–111 ms（冷态首轮 271 ms；改前 272 ms，约 -60%）；`start` 240–269 ms（其中 `tailscaled ready` 159–204 ms、`web panel ready` 14–17 ms，受 tailscaled 自身 Go 启动主导）；`restart` 270–295 ms 中位 271 ms（改前单次 295 ms，约 -8%，未达 10% 明显线）。
  - 守护空载 60 s 窗（无 WebUI 轮询）：CPU ticks 25→9（-64%），syscr +19,283→+269（-98.6%），写字节 +5,706B→+220B，`runtime.json` 由每 10 s 重写变为 0 次（mtime 不变）。
  - 重连感知：`tailscaled.log` 的 `Switching ipn state Starting -> Running` 与 `nextd.log` 的 `backend -> Running` 由改前相差 2 s 变为同秒（18:44:02）；WebUI 非稳态轮询 6 s→2 s、稳态 6 s→12 s。实际 tailscaled 控制面握手仍约 7–9 s（引擎内部未改）。
- 限制：稳态为 60 s 单窗（非 30 min 长跑），启停/热态为同机小样本；自动恢复登录与真机画面未端到端实测。

## beta1004-dev.10 — 2026-12-21

补齐启动观测实现（dev 验证版，versionCode `100410`）：

- `spawn_tailscaled` / `spawn_web` 在 `nextd.log` 记录 `tailscaled ready in N ms` / `web panel ready in N ms`；`set_wanted` 落盘一致时跳过原子写。dev.9 构建时 daemon 改动未写入源码，现已一并生效。

## beta1004-dev.9 — 2026-12-21

`status` 探测缓存 TTL 与 WebUI 轮询对齐（dev 验证版，versionCode `100409`）：

- USB 调试开关缓存 15 s → 30 s、Tailscale prefs 缓存 10 s → 15 s，使 12 s 稳态轮询多数命中缓存；控制命令仍立即清空 `run/probe-cache.json`。

## beta1004-dev.8 — 2026-12-21

服务重启 / 重连感知与稳态开销优化（dev 验证版，versionCode `100408`）：

- **服务停止并发化**：`stop_all_components` 先向 login/web/tun/tailscaled 全部子进程发 SIGTERM，再在同一 5 ms 轮询里等待各自宽限期（超时才单独 SIGKILL），不再串行累加停止时间；`stop_child`、`wait_ready`、`spawn_web`、`spawn_tun_bridge`、`spawn_adb_proxy` 的轮询间隔收紧到 4–10 ms。
- **重连/恢复感知加速**：`tick()` 在 NeedsLogin / Starting / NoState / `attempting` 等非稳态时健康巡查间隔由 2 s 缩短为 1 s；`auth_success` / `auth_fail` 先落盘状态与 `runtime.json` 再把 `am broadcast STOP` 放到后台线程（不再被新起 app_process JVM 阻塞）；WebUI 轮询由固定 6 s 改为自适应——`ok / stopped / disabled` 时 12 s，其余状态（重启中/重连中/自动恢复中/异常）2 s，隐藏页面不轮询。
- **稳态开销**：新增 `core/src/probe.rs`，把 `nextd status` 的慢探测按 TTL 缓存在 `run/probe-cache.json`（USB 调试开关 15 s、登录助手包 60 s、引擎状态 60 s、Tailscale prefs 10 s），不再每次 `status` fork 一个 `settings`/app_process；守护控制命令成功后清空缓存。守护侧 `adbd_tick` 稳态用缓存 PID 快路径（避免每 tick 全量扫描 `/proc`）；`write_runtime` 仅在内容变化时更新 `updatedAt` 并原子写；DNS 自愈的 prefs 查询改为 60 s 节流；登录助手包扫描 30 s 缓存。
- 测试 Rust 36 条（新增 probe TTL 缓存 2 条）、Node 43 条（新增自适应轮询断言）。

## beta1004-dev.7 — 2026-12-21

默认 USB 配置选项顺序与分段控件视觉边界（dev 验证版，versionCode `100407`）：

- ADB 页默认 USB 配置按钮顺序调整为：仅充电 / 照片传输 / 网络共享 / MIDI / 文件传输（按用户要求两次换位；文件传输落在最后一行整行）。
- 统一 `.segmented` 分段选项样式，同类修复 LAN 模式与静默 USB 调试：每个选项独立卡片底 + `--seg-line` 1px 描边，容器改用 `--bg` 凹槽底；选中态改为 `--accent-soft` 底 + `--seg-active-fg` 文字 + `--seg-active-line` 1.5px 描边 + 内高光/阴影，暗色主题同步；按钮最小高度 44px，补 `:active` 缩放、`:focus-visible` 焦点环与 `prefers-reduced-motion` 禁用过渡。
- 测试 Node 42 条（新增三组分段控件顺序与边界/对比度令牌断言）。

## beta1004-dev.6 — 2026-12-21

默认 USB 配置增加充电事件驱动重应用（dev 验证版，versionCode `100406`）：

- 新增 `core/src/uevent.rs`：`NETLINK_KOBJECT_UEVENT` 监听 `power_supply` 的 `battery` / `usb` 事件（无周期轮询），过滤 `uevent_relevant`；读取 `/sys/class/power_supply/battery/status` 判断 `Charging`。
- `nextd` 主循环将 uevent 套接字并入 `poll`（控制 socket + 信号管道 + uevent）；检测到非充电→充电的边沿（或守护启动时已处于充电）时，在后台线程通过 `usbpref::apply_mode` 再应用一次默认 USB 配置，并在 `nextd.log` 记录 `charging event ... re-applying` / `charging re-apply ok|failed`。
- `usb-default` 成功后将选择保存到 `next-settings.json` 的 `usbDefault`（`config::save_usb_default`，非法值拒绝）；`usb-pref` 返回增加 `configured` 与 `chargeReapply=true`。未保存过配置时充电重应用跳过（不擅自改变系统默认 USB 组合）。
- ADB 页提示补充「充电时自动再应用一次已保存配置」；测试 Rust 34 条（新增 uevent 过滤/充电状态 2 条、config usbDefault 校验）、Node 41 条。

## beta1004-dev.5 — 2026-12-21

新增「默认 USB 配置」选择（ADB 页，dev 验证版，versionCode `100404`）：

- 独立实现，不依赖 configfs 扫描/常驻轮询/锁定重写：通过 Android 框架 `UsbDeviceManager` / `UsbManager.setScreenUnlockedFunctions` 的官方设置路径（shell 侧 `svc usb setScreenUnlockedFunctions`）读写系统「默认 USB 配置」，与开发者选项同一持久化项；状态读取 `dumpsys usb`（`screen_unlocked_functions` / `current_functions` / `connected`）。
- ADB 页新增「默认 USB 配置」卡：仅充电（清空默认数据功能）/ 文件传输 MTP / 照片传输 PTP / MIDI / USB 网络共享 RNDIS，点选即应用并回读校验；不通过时给出目标与当前状态。RNDIS 仅写入默认组合，实际共享仍需系统网络共享服务配合。
- 新增命令 `nextd usb-pref`（状态 JSON）与 `nextd usb-default <none|mtp|ptp|midi|rndis>`；`status` 快路径不增加 `dumpsys` 调用，页面切到 ADB 页或刷新时才读取。
- 测试：Rust 32 条（新增解析 dumpsys 与模式/参数校验 2 条）；Node 41 条（新增 USB 默认配置卡片与命令断言）。

## beta1004-dev.3 — 2026-12-21

支持开发入口与自动恢复计数（dev 验证版，versionCode `100403`）：

- 关于卡内的「支持开发」收成亮绿色入口行（图标 + 标题 + 副标题，不再在设置页铺一张大收款码卡）；点开独立弹层显示微信收款码，保留微信绿提醒与「纯属心意，不影响任何功能」说明。
- 二维码图片替换为 CurrentFish 关于页同款紧凑微信收款码（`web/assets/donate-wechat.png`，660×660 RGB PNG，md5 `acd96286e938ebe7c9eff34e6b0e1c20`），白底圆角容器适配暗色主题。
- 守护 `auth.json` 新增 `successCount`（`status.auth.successCount`），每次自动恢复成功 +1；WebUI 累计显示成功次数，第 5 次成功后在面板自动弹出一次支持开发提示（「Tailscaled Next 已经帮你自动恢复登录 N 次了。如果它确实帮到了你，欢迎请作者喝杯咖啡，谢谢。」），同一浏览器只提示一次。
- 发版链修复：`scripts/build.sh` 指向 `lib/build-impl.sh`；单元测试适配（Rust 30、Node 40）。

## beta1004 — 2026-12-20

新增 KernelSU 热安装协议支持（versionCode `1004`）：

- `customize.sh`：安装器导出 `KSU_HAS_HOT_INSTALL=true`（YukiSU / SukiSU Ultra 等支持热安装的 KernelSU 分支）时导出 `MODULE_HOT_INSTALL_REQUEST=true` 与 `MODULE_HOT_RUN_SCRIPT=hotinstall.sh`；此时安装脚本不再手动拷贝到活动目录或提前启动守护，等管理器完成模块目录热切换后由 `hotinstall.sh` 接管。未导出该变量的安装器完全沿用原有流程（镜像到 `/data/adb/modules/tailscaled-next` 并立即 `nextd boot`）。
- 新增 `hotinstall.sh`：热切换完成后停止旧 `nextd`（`nextd shutdown`，等待控制 socket 退出并兜底清理残留 PID），随后 `nextd boot` 启动新版本；模块没有 `system/` 等仅开机生效的内容，可立即生效、无需重启。
- 构建：`scripts/build.sh` 随包分发并赋权 `hotinstall.sh`，纳入 `manifest.sha256`；测试新增热安装协议断言（Node 39）。

## beta1003 — 2026-12-20

安装包修复版（versionCode `1003`），功能内容与 beta1002 相同，修正刷入时的完整性校验：

- 构建脚本生成 `manifest.sha256` 时排除 `META-INF/`（安装器脚本与 update-binary 不参与模块负载校验），并重新生成整份清单与安装包；不能只改压缩包里的文件，因为 `customize.sh` 自身也在清单内，必须整体重建。
- `customize.sh` 在 `sha256sum -c` 前过滤掉清单中的 `META-INF/` 行，先生成临时校验清单 `$MODPATH/.manifest.check` 再校验，校验后删除；同时兼容仍含 `META-INF/` 行的旧清单。
- 补充回归断言：清单不含 `META-INF/`、安装脚本的过滤校验逻辑、构建脚本的排除规则。

## beta1002 — 2026-12-20

基于 beta1001 的功能更新（versionCode `1002`，模块 ID `tailscaled-next`，AGPL-3.0-only）。

### 用户空间转发桥（`MODE=userspace`，Rust 自研）

- 自研 Rust 转发桥（smoltcp 0.12，0BSD；集成后作为 `nextd _tun-bridge` 子进程运行，保持崩溃隔离）：自建 TUN（默认 `tailscale0`，MTU 1280，地址 `100.100.100.1/32`），把 `100.64.0.0/10` 写入 table 52（metric 5，必要时添加 rule 5270），退出/被杀时自动清理路由与网卡；崩溃由 `nextd` 看门狗按 1–60 s 退避重启。
- TCP：smoltcp 透明接收任意目的地址，32 KiB 缓冲、最多 32 并发流，逐流转本地 SOCKS5 `CONNECT`；UDP：按源端点建立 SOCKS5 `UDP ASSOCIATE` 并还原 IPv4/UDP 回包。仅 IPv4，不处理 ICMP/分片。
- 与守护编译为同一二进制，复用配置加载；支持修改 `MODE` 后重启或自动热切换；随包不再包含 hev-socks5-tunnel。
- 事件驱动：主循环使用 `poll(TUN, eventfd)`，泵/拨号线程即时唤醒；空闲 30 s 从 14 ticks / 5835 次自愿上下文切换降为 **0 ticks / 0 次**，常驻内存约 4.5 MB。
- 稳定性与性能修复：补全主循环唤醒条件（可排空 / 可推送 / CloseWait / Closed / TimeWait）、应用侧 FIN 正确半关闭上游、TUN 写队列满时 `poll(POLLOUT)` 重试不再静默丢包、SOCKS 写线程取走数据后唤醒主循环（消除上传 32 KB 窗口边界约 200 ms 停等）、`poll` 返回后刷新时间戳避免空闲后首个新连接被误判拨号超时。
- Y700 隔离基准（本机 TUN + 本机 SOCKS5，32 MiB 单流，n=24/方向）：下载中位 **0.170 s（约 189 MB/s，桥 CPU 约 17 ticks/32 MiB）**，上传中位 **0.048 s（约 667 MB/s，最大 0.057 s，0/24 超过 0.1 s）**；经真实 tailscaled SOCKS 的 HTTP 功能性验证返回 200（0.193 s）。真实端到端吞吐受测试时 DERP 中继路径限制，未作宣称。

### 维持 ADB 调试（可选，默认关闭）

- ADB 页开关或命令 `adbd-on / adbd-off / adbd-port <端口>`（默认 5354，范围 1024–65535）；配置保存在 `next-settings.json`（`adbdKeep` / `adbdPort`）。
- 守护每 10 s 读取 `/proc/net/tcp{,6}` 判断目标端口是否监听（不建连接、不额外起 shell）；未监听时按需 `setprop service.adb.tcp.port <端口>` 并执行 `setprop ctl.restart adbd`（停用回落 `ctl.start adbd`），失败按 2–60 s 退避重试；关闭时清除端口并重启 adbd。
- 已在目标端口监听且属性一致时不重启 adbd；`status` 的 `adbd` 字段与诊断项 `adbd-not-listening` / `adbd-listening-external` 给出状态。
- 仅负责保持 TCP 监听：不写入密钥、不代点授权弹窗、不配对；默认访问受系统 RSA 授权保护。不要与其它修改 adbd 端口的脚本同时作为写者。

### USB 调试与静默授权（ADB 页）

- **USB 调试总开关**：等同系统开发者选项的 USB 调试开关，读写 `Settings.Global.ADB_ENABLED`（命令 `adb-usb-on` / `adb-usb-off`）。关闭时停止 `adbd` 并清空 `service.adb.tcp.port`，USB、无线与 Tailscale 上的 ADB 全部断开，「维持 ADB 调试」在总开关关闭期间暂停；可在设备本机面板重新开启。
- **三段式静默 USB 调试**（命令 `adb-silent off|privileged|all`，默认 `off`）：
  - `off`：沿用系统 adbd RSA 授权与确认弹窗。
  - `privileged`（仅特权 / Tailscale）：只让经过本模块 Tailscale 地址（本地地址属于 `100.64.0.0/10`）进入的 ADB 连接免弹窗。模块以子进程 `nextd _adb-proxy` 对外发布 `adbdPort`（默认 5354）、adbd 内部改听 5355；代理仅在 Tailscale 来源连接上拦截 ADB 握手的密钥提交，校验 524 字节 Android 公钥并追加到 `/data/misc/adb/adb_keys` 后断开，adb 客户端自动重连（约 250 ms）即签名通过，不弹确认框；USB 与局域网连接保持透明转发、仍弹系统确认。该模式自动开启「维持 ADB 调试」。
  - `all`（一律允许）：`resetprop -n ro.adb.secure 0` 后重启 adbd，关闭密钥认证；任意公钥从 USB 或网络均可连接。安全风险最高，仅建议临时使用；切回 `off`、关闭总开关、停用模块或守护退出时恢复原值（原值存于 `config/adb-secure-orig`）。
- 不使用 UI 自动化/模拟点击，不执行无线调试配对（`adb pair`），不读取其他应用密钥。
- `status.adbd` 增加 `usbDebugging / silent / silentActive / proxyRunning / backendPort / secureOverride / autoAuthorized / lastAutoHost / lastAutoAt / policyError`；新增诊断项 `adb-silent-not-ready`；代理统计在 `run/adb-proxy.json`，日志为 `logs/adb-proxy.log`（不含完整公钥）。
- 已知：`privileged` 仅支持 IPv4 Tailscale 来源，首次 `adb connect` 可能先提示一次 `failed to authenticate` 后自动重连成功；`all` 下若守护被强制杀死不会自动恢复 `ro.adb.secure`；`status` 因实时查询 `adb_enabled` 耗时略增（约 11 → 22 ms）。

### WebUI

- 自研静态中文页面（无框架、无外链，约 70 KB；暗/亮主题跟随系统；首屏先用 localStorage 快照绘制再刷新）。
- 四个页签，顺序为 **状态 / 引擎 / ADB / 设置**：
  - **状态**：结论卡 + 原因 + 主操作；出现「重启服务」的位置旁边提供「禁用服务」（停止 Tailscale 服务并取消开机自启，带确认，之后主操作变为「启动服务」）；自动恢复登录卡合并了状态胶囊、总开关与操作按钮（打开登录助手 / 立即重试 / 浏览器打开登录页）；连接信息（设备名、tailnet、在线节点、密钥到期、局域网模式、引擎版本）。
  - **引擎**：当前 / 内置 / 最新 / 待应用版本；检查更新、下载并校验、应用并重启、恢复内置引擎；更新步骤状态。
  - **ADB**：USB 调试总开关、三段式静默 USB 调试（点选即应用，危险模式仍有二次确认）、维持 ADB 调试（开关 / 端口 / 连接命令复制）。
  - **设置**：局域网访问模式、详细诊断与日志（慢路径检查收在这里）、关于卡（版本、作者、GitHub、AGPL-3.0、致谢）。禁用模块交给 KernelSU 管理器；页面不再提供服务控制卡。
- 顶栏显示模块版本、作者 Analytical_CN 与 `Rust` 徽标；关于卡与顶栏使用同一盾牌图标。
- 登录助手图标、标题与文案统一为通用登录措辞（如「完成登录后将自动返回」）。

### 修复与其他改进

- 修复子进程 stdout/stderr 管道未排空导致 tailscaled 写日志阻塞、启动拖慢的问题（拉起读取线程并落盘）。
- 修复首次启动漏迁移旧 `tailscaled.state` 的问题。
- 修复重新认证后 `CorpDNS=true` 且 Android 无 `/etc/resolv.conf` 导致的「网络连接异常」误报，并在该条件下自动执行 `tailscale set --accept-dns=false`。
- 登录链接获取改为轮询本地 API `AuthURL` 并落盘 0600，避免 CLI 输出缓冲问题。
- 修复总开关关闭 / 静默模式切换时的清理时序，以及配置重载遗漏 `adbSilent` 导致静默模式回退的问题。
- 修复 WebUI 页签区块嵌套错误并补充结构平衡断言；构建脚本改为打包全部 `web/assets/` 资源。

### 打包与发行

- 模块许可 **AGPL-3.0-only**（`LICENSE`、`module.yaml`、关于卡、APK `assets/LICENSE`）；第三方组件许可见 `NOTICE` / `Tailscale-LICENSE.txt`。
- `module.prop` 的 `updateJson` 与 `update.json` 指向本仓库更新通道；`CHANGELOG.md` 作为更新日志。
- 构建 / 部署 / 回滚脚本与测试：Rust 单测 29 条、Node 断言 37 条；登录助手 APK 随模块包分发。

### 已知限制

- 仅 arm64-v8a；Y700 TB322FC / Android 16 / SukiSU 实测，其它机型与管理器未验证。
- `MODE=userspace` 仅接管 `100.64.0.0/10`，仅 IPv4、不处理 ICMP/分片；`100.100.100.100:53` 的 MagicDNS 未验证；最多 32 并发 TCP 流。
- 原生模式数据面与 TUN 复用 Tailscale 引擎（含上游 Android 兼容补丁）；手动更新官方引擎后不带 `KST_LOCAL_LAN_TUN` 兼容补丁，失败会自动回滚。
- `restart` 后恢复 `Running` 约 9–15 s，取决于 Tailscale 控制面握手。
- 登录助手需至少手动打开一次；被系统清理或重启后需重新打开一次；静默恢复需要已保存会话且网络可达登录服务。
- 切换 USB 调试 / 静默模式 / 端口会重启 adbd，现有 ADB 连接短暂断开并自动重连。

## beta1001 — 2026-12-19

首个公开版本（versionCode `1001`，模块 ID `tailscaled-next`，AGPL-3.0-only）。

### 核心（Rust `nextd`）

- Rust 控制守护与 CLI：通过 unix socket 直连 tailscaled 本地 API 聚合状态；管理 tailscaled / web 子进程；SIGCHLD 事件 + 10 s 健康巡查；tailscaled 崩溃 1–60 s 退避重启；web 面板看门狗。
- 状态聚合与结论判定：`ok / stopped / disabled / starting / needs-login / login-expired / needs-machine-auth / network-issue / degraded / daemon-down`。
- 引擎管理：`engine-check / engine-prepare / engine-apply / engine-reset`，官方引擎包 SHA-256 与版本校验、状态备份、失败自动回滚。
- 日志脱敏与 512 KB 截断轮转；登录链接与密钥/token 不进入状态输出与日志。
- 首次启动自动复用旧 `kernelsu-tailscaled` 的 `tailscaled.state`（保留旧数据，可回滚）。

### 登录过期自动恢复

- 独立登录助手 APK（`com.analyticalcn.tailscalednext`）：可见 WebView 完成首次绑定，常驻低优先级前台服务，1 px 隐藏 WebView 自动完成登录页；默认无桌面入口、无最近任务，由 WebUI 或守护通过 root 显式拉起；若 ROM 拦截后台启动，会临时显示桌面别名图标兜底，打开后自动收起。
- 静默登录支持 **Microsoft / Google / GitHub**（默认顺序 `microsoft → google → github`）；遇到密码/邮箱/用户名输入页即判定该提供方无会话并切换下一个，不自动填写凭据，全部失败回到手动提示；Apple 与 Passkey 不参与自动点击。
- 失效自动恢复状态机：尝试中 / 冷却 / 失败（3 次后停止自动重试），退避 15→30→60→120→240→300 s；恢复成功记录 `lastSuccessAt`；可在 WebUI 手动重试。
- 后台运行豁免：自动授予通知权限，设置 `START_FOREGROUND` / `RUN_IN_BACKGROUND` / `RUN_ANY_IN_BACKGROUND` / `SYSTEM_ALERT_WINDOW` / `WAKE_LOCK` AppOps 并加入 `deviceidle` 白名单；静默认证期间持有时限性 `PARTIAL_WAKE_LOCK`。

### WebUI

- 自研静态中文页面（纯静态、无框架、无外链；状态 / 引擎 / 设置三页；暗/亮主题跟随系统；首屏先用 localStorage 快照绘制再刷新）。
- 顶栏显示模块版本、作者 Analytical_CN 与 `Rust` 徽标；关于卡包含开发者、项目信息（GitHub 仓库 / Issues / AGPL-3.0）与致谢，使用与顶栏相同的盾牌图标。
- 登录助手图标、标题与文案统一为通用登录措辞。

### 修复

- 修复子进程 stdout/stderr 管道未排空导致 tailscaled 写日志阻塞、启动拖慢的问题。
- 修复首次启动漏迁移旧 `tailscaled.state` 的问题。
- 修复重新认证后 `CorpDNS=true` 且 Android 无 `/etc/resolv.conf` 导致的网络异常误报，并自动关闭 `accept-dns`。
- 修复事务性登录链接获取问题（改为轮询本地 API `AuthURL`，落盘 0600）。
- 修复含空格工程路径下登录助手 APK 构建问题。

### 打包与发行

- 许可切换为 AGPL-3.0-only，新增 `update.json` 更新通道与构建 / 部署 / 回滚脚本；登录助手 APK 随模块包分发。

---

如果 Tailscaled Next 对你有帮助，希望你能支持作者继续开发与维护（WebUI 设置页内可自愿扫码赞助，不影响任何功能）。
