# 跨账号 ADB 调试实施计划（v3，已实现待真机验收）

> 目标：两个不同 Tailscale 账号（tailnet）的模块设备互相 ADB 调试。分享方在 Tailscale 管理页手动分享；接受方一步打开 Accept 页；本机按长期/一次/关闭管理自动授权生命周期。
> 状态：**Phase 0 已完成；Phase 1/3/4 已实现并通过主机测试；待构建热部署 Y700 做真机验收**。未发版、未推 GitHub。

## 0. Phase 0 探针结论（2026-12-25，已实测）

- OAuth client（scope 仅 `device_invites`）换 token 成功；`GET /api/v2/tailnet/-/devices` 返回 404（缺 `devices:core:read`）。
- `POST /api/v2/device/{id}/device-invites` 返回 **400 `{"message":"API access token must be user-owned"}`**：Tailscale 明确要求创建分享邀请必须使用用户身份凭据，OAuth client 即使勾了 `device_invites` 也不行。
- 结论：放弃在设备上自动建邀请的 OAuth 路线，改为**两条路并存**：
  - 无凭据（默认）：分享方在 Tailscale 管理页 Machines → Share 手动生成邀请链接；面板提供「打开分享页」按钮（登录助手已登录 WebView 打开 admin/machines）；
  - 可选用户 API token（`tskey-api-`，Owner 级，最多 90 天，0600 存 `config/pair-token`）：`pair-share [email]` 一键生成邀请链接，面板显示链接 + 复制按钮，支持按邮箱发送、`pair-invites` 列表、`pair-revoke` 撤销；
  - 接受方：`pair-accept <url|code>` 用登录助手一步打开确认页，登录后点一次 Accept；
  - 本机：授权生命周期 + 撤销完全本地化，不依赖任何外部 API。
- 其他已核实事实：共享设备只对接受者个人可见、默认隔离（双向需互分享）、带 tag 设备不能共享、未用邀请 30 天过期；`DELETE /api/v2/device/{id}` 对分享来的设备返回 501；scope `device_invites` 存在；POST device-invites body 为数组 `[{multiUse?, allowExitNode?, email?}]`。

## 1. 三层边界

| 层 | 负责 | 归属 | 实现 |
|---|---|---|---|
| 连通层 | 跨账号可达（100.64/10） | Tailscale 节点分享 | 网页手动（Phase 0 证明 API 不可行） |
| 授权层 | 谁连进来、能连多久 | `/data/misc/adb/adb_keys` + `adbproxy.rs` | 已实现 long/once/off + 撤销/放行 |
| 退出层 | 随时切断 | 分享方 | 本机 `adb-revoke`/`adbd-off` 立即；分享层在 admin 网页 Revoke invite |

## 2. Phase 1 · 本机授权生命周期（已实现）

- `core/src/adbproxy.rs`：
  - `run/adb-grants.json`（0600）：`{mode, grants:[{fp,host,mode,state,peer,addedAt,expiresAt}]}`，`fp` = 公钥 token 的 sha256 前 12 位 hex，不存完整公钥；守护与 `_adb-proxy` 用 `run/adb-grants.lock` flock 串行。
  - `long`（默认）：Tailscale 来源自动追加，永久，可逐条撤销。
  - `once`：首次 `AUTH(RSAPUBLICKEY)` 追加后记 `pending`；对端重连（同 IP 新连接）转 `active`；该对端连接计数归零时从 `adb_keys` **原地截断**删行并标 `used`；之后同指纹再提交直接拒绝（不转发、不弹窗），需 `adb-grant allow <fp>` 或切回 `long`。`pending` 超 15 s 由守护每 30 s 调 `cleanup_grants()` 清理（防止客户端不重连导致 key 残留）。
  - `off`：不拦截，Tailscale 来源连接原样透传给 adbd，恢复系统 RSA 弹窗。
  - `silent=all`（`ro.adb.secure=0`）时 adbd 不认证，grants 不生效，面板提示。
- `daemon.rs`：`adb-grant long|once|off`、`adb-grant allow <fp>`、`adb-revoke <fp>`、`adb-grants`；`main.rs` 支持多词 extra；tick 节流清理过期授权。
- `status.adbd` 新增 `grantMode`、`grants`（脱敏）。
- 测试：`adbproxy::tests::grant_lifecycle_once_long_off` 覆盖 once 全流程、long、revoke 精确删行不伤 USB 行、pending 超时、off；Rust 42 项通过。

## 3. Phase 3 · 接受方 `pair-accept`（已实现）

- `daemon.rs` 新增 `open_login_url(url)`（`open_login_visible` 重构为 `open_login_with(Option<url>, pair)`，原行为不变）：`am start --user current -n <pkg>/.LoginActivity -a <pkg>.OPEN --es auth_url <url> --ez pair true`，失败回落 alias/monkey。
- `normalize_invite_url`：只接受 `https://login.tailscale.com/admin/invite/<code>`（或纯 code），拒绝其他 host/字符。
- 登录助手：`LoginActivity` 读取 `pair` extra → `BaseClient.injectScript=false`，不注入 auto.js（不会自动完成/关窗，用户手动点 Accept 后关闭）；`auto.js` 的 `maybeDone` 同时豁免 `/admin/invite` 路径（双保险）。APK 已用 `bash auth-app/build.sh` 重建（37690 B）。
- 命令：`pair-accept <url|code>`。

## 4. Phase 4 · WebUI（已实现）

- ADB 页新增「跨账号调试」卡：分享指引 + 本机设备名、接受邀请输入框与「打开确认页」、授权模式（长期/一次/关闭，点选即应用带确认）、已授权主机列表（撤销/重新放行）。
- 对齐：`web/index.html`、`web/assets/app.js`、`web/assets/logic.js`（`COMMANDS` 增 `adb-grant`/`adb-revoke`/`adb-grants`/`pair-accept`，新增 `adbGrantCommand`/`adbRevokeCommand`/`adbGrantAllowCommand`/`pairAcceptCommand`/`adbGrantLabel`/`adbGrantDescription`/`adbGrantStateLabel`）、`daemon.rs` 超时表与分支。
- 体积：`tests/module.test.mjs` 预算 90_000 → 120_000（自设预算，非 KSU 限制；KSU 文档无大小限制、多文件正常）。未做二维码，只给可复制链接。
- 文档：`docs/scope.md`、`README.md` 已同步（修正「不写入密钥」过时表述、补命令与状态字段）。

## 5. Phase 5 · 待真机验收

前置：Y700 当前 `silent=all`，验收前切 `adb-silent privileged`；准备第二 tailnet 账号/设备（荣耀当前离线且与 Y700 同 tailnet，不能用；可先用电脑浏览器 + 第二账号验证接受链路）。

1. 构建模块（`sh build.sh`）并热部署 Y700；确认新登录助手 APK 安装、`pair-accept` 能拉起确认页。
2. 分享方（Y700）在 admin 网页 Share 生成邀请链接；接受方 `pair-accept <url>` 打开 Accept 页，点一次 Accept 后 `tailscale status` 可见对方。
3. `adb connect <100.x>:<port>` 免弹窗进 shell（privileged）。
4. `once`：`adb disconnect`/adb server 重启后公钥行被删、状态 `used`、再连被拒绝；`adb-grant allow` 可重新放行；`long` 保留可撤销；USB/局域网行不动。
5. 退出：`adb-revoke` 后新连接立即失败（已建立连接不断）；`adbd-off` 立即断全部；分享方网页 Revoke invite 后新连接失败。
6. 双向互调：B→A 再走一轮（互分享）。
7. 日志/status 无完整公钥、无 inviteUrl；`cargo test`、`node --test tests/*.test.mjs` 全绿。

## 6. 命令与数据契约（最终）

| 命令 | 作用 |
|---|---|
| `adb-grant long\|once\|off` | Tailscale 来源 ADB 授权模式（默认 long） |
| `adb-grant allow <fp>` | 重新放行已失效/已撤销的指纹 |
| `adb-revoke <fp>` | 撤销单条授权（删 adb_keys 行，标 revoked） |
| `adb-grants` | 授权记录 JSON（脱敏） |
| `pair-accept <url\|code>` | 用登录助手打开设备分享邀请确认页 |
| `pair-share-open` | 用登录助手打开 admin/machines（手动分享） |
| `pair-token-set <tskey-api-…\|clear>` | 保存/清除用户 API token（0600） |
| `pair-share [email]` | 生成邀请，返回 inviteUrl（仅 stdout 一次） |
| `pair-invites` | 列出邀请（不含 inviteUrl） |
| `pair-revoke <inviteId>` | 撤销邀请（DELETE 204） |

私有文件：`run/adb-grants.json`（0600）、`run/adb-grants.lock`、`config/pair-token`（0600，可选）。已移除：`pair-oauth-set`（OAuth 不能建邀请）。

## 7. 红线与限制

- 分享 5354 = 交出 root shell；绝不长期开 `adb-silent all`。
- 共享只对接受者个人可见，但接受者名下所有设备都能连 5354；分享方 ACL 用对方 email 精确放行，不用 `autogroup:shared`。
- 撤销只影响新连接；已建立连接需 `adbd-off`/重启 adbd 才断开。
- 接受方首次使用仍需在登录助手 WebView 里登录一次 tailnet Owner/Admin 账号（Cookie 持久化后同域自动带）；Accept 页可能仍需二次确认。
- 不代登录、不代点 Accept、不做系统层 UI 自动化；`auto.js` 只处理本模块 WebView 内的登录页。
- 同一账号两台设备不需要 node sharing；跨账号功能只对「别人的设备」有意义。
- 未发版、未推 GitHub、未打 tag。
