# Tailscaled Next beta1001 — 适用范围与验收条件（版本化）

版本：`beta1001`（2026-12-19）。任何失败先对照本文判定。

## 1. 适用范围（已知支持与限制）

| 维度 | 声明 |
|---|---|
| 架构 | arm64-v8a（AArch64）Android，bionic；`bin/nextd`、内置引擎、登录助手 APK 均仅 arm64 |
| 系统 | Android 16（API 36），KernelSU / SukiSU root；参考设备 Lenovo Y700 TB322FC（实测机型） |
| 根管理器 | KernelSU 系（`/data/adb/ksu/bin/busybox`、`/data/adb/modules`、`webroot/`）；Magisk / APatch 未验证 |
| 网络模式 | `MODE=native` 完整支持（root TUN `tailscale0` + 兼容引擎 `TS_FORCE_LINUX_BIND_TO_DEVICE=true` + `KST_LOCAL_LAN_TUN/KST_LAN_MODE`）；`MODE=userspace` 仅起 `tailscaled --tun=userspace-networking` 与本地 SOCKS5，**不**管理 hev-socks5-tunnel TUN 路由 |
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
- 数据面/TUN 未重写：复用 Tailscale 引擎。
