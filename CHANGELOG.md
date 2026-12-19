# Changelog

## beta1001 (2026-12-19)

首个 Tailscaled Next 版本。

- 模块：`tailscaled-next` / 名称 `Tailscaled Next` / 作者 `Analytical_CN` / arm64-v8a。
- Rust 核心 `nextd`：
  - unix socket 直连 tailscaled 本地 API 聚合状态，`status` p50 11 ms（对照 kernelsu-tailscaled 2.0.7 的 608 ms）。
  - 管理 tailscaled / web 子进程，SIGCHLD 自管道 + 10 s 巡查 + 1–60 s 退避。
  - `web-ensure` 9 ms、`web-restart` 40 ms、`restart` 命令 p50 364 ms。
  - 引擎：检查官方最新版、下载+SHA-256+版本校验、原子切换、失败回滚、恢复内置兼容引擎。
  - 登录过期自动恢复状态机（attempting/cooldown/failed），触发登录助手广播，AuthURL 不入日志/状态输出。
  - 日志脱敏与 512 KB 截断轮转；manifest 完整性校验。
- 登录助手 APK `com.analyticalcn.tailscalednext`：
  - 可见 WebView 绑定 Microsoft 会话；常驻低优先级前台服务；1 px 隐藏 WebView + 自动点击脚本（Microsoft 提供者、账户磁贴、保持登录确认）。
  - 适配 ZUI 限制：不使用 root 直接拉起未运行组件，改为常驻进程 + 显式广播。
- 中文 WebUI：状态 / 引擎 / 设置 三页；结论式状态卡、自动恢复登录卡、引擎手动更新、局域网模式、服务控制、详细诊断与日志；首屏 localStorage 快照，暗/亮主题，无外链/无框架，资源总量约 47 KB。
- 兼容与迁移：复用旧 `kernelsu-tailscaled` 状态（复制），安装时停止并 disable 旧模块；保留旧数据以便回滚。
- 测试与文档：Rust 单测 12 条、Node 测试 13 条；`docs/scope.md`、`docs/verification-beta1001.md`、构建/部署/回滚脚本。
