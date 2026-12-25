// Pure presentation logic, importable from Node tests without a DOM.
export const NEXTD = "/data/adb/modules/tailscaled-next/bin/nextd";

export const COMMANDS = {
  status: `${NEXTD} status`,
  restart: `${NEXTD} restart`,
  start: `${NEXTD} start`,
  stop: `${NEXTD} stop`,
  enable: `${NEXTD} enable`,
  disable: `${NEXTD} disable`,
  "web-ensure": `${NEXTD} web-ensure`,
  "web-restart": `${NEXTD} web-restart`,
  "auth-open": `${NEXTD} auth-open`,
  "auth-url": `${NEXTD} auth-url`,
  "auth-retry": `${NEXTD} auth-retry`,
  "auto-auth-on": `${NEXTD} auto-auth-on`,
  "auto-auth-off": `${NEXTD} auto-auth-off`,
  "adbd-on": `${NEXTD} adbd-on`,
  "adbd-off": `${NEXTD} adbd-off`,
  "adbd-port": `${NEXTD} adbd-port`,
  "adb-usb-on": `${NEXTD} adb-usb-on`,
  "adb-usb-off": `${NEXTD} adb-usb-off`,
  "adb-silent": `${NEXTD} adb-silent`,
  "adb-grant": `${NEXTD} adb-grant`,
  "adb-revoke": `${NEXTD} adb-revoke`,
  "adb-grants": `${NEXTD} adb-grants`,
  "pair-accept": `${NEXTD} pair-accept`,
  "pair-share": `${NEXTD} pair-share`,
  "pair-share-open": `${NEXTD} pair-share-open`,
  "pair-invites": `${NEXTD} pair-invites`,
  "pair-revoke": `${NEXTD} pair-revoke`,
  "pair-token-set": `${NEXTD} pair-token-set`,
  "usb-pref": `${NEXTD} usb-pref`,
  "usb-default": `${NEXTD} usb-default`,
  "lan-auto": `${NEXTD} lan-auto`,
  "lan-local": `${NEXTD} lan-local`,
  "lan-tailscale": `${NEXTD} lan-tailscale`,
  "engine-status": `${NEXTD} engine-status`,
  "engine-check": `${NEXTD} engine-check`,
  "engine-prepare": `${NEXTD} engine-prepare`,
  "engine-apply": `${NEXTD} engine-apply`,
  "engine-reset": `${NEXTD} engine-reset`,
  diagnostics: `${NEXTD} diagnostics`,
  logs: `${NEXTD} logs`,
};

export function toneForVerdict(verdict) {
  switch (verdict) {
    case "ok":
      return "ok";
    case "stopped":
    case "disabled":
      return "idle";
    case "starting":
      return "accent";
    case "daemon-down":
    case "unknown":
      return "bad";
    case "needs-login":
    case "login-expired":
    case "needs-machine-auth":
    case "network-issue":
    case "degraded":
      return "warn";
    default:
      return "idle";
  }
}

export function iconForVerdict(verdict) {
  switch (toneForVerdict(verdict)) {
    case "ok":
      return "check";
    case "bad":
      return "alert";
    case "warn":
      return "warn";
    case "accent":
      return "sync";
    default:
      return "pause";
  }
}

export function expiryText(status) {
  if (!status) return "—";
  const days = status.keyExpiryDays;
  if (typeof days !== "number") return "—";
  if (days < 0) return `已过期 ${-days} 天`;
  if (days === 0) return "今天到期";
  if (days === 1) return "剩余 1 天";
  return `剩余 ${days} 天`;
}

export function lanLabel(mode) {
  if (mode === "local") return "本地优先";
  if (mode === "tailscale") return "Tailscale";
  return "自动";
}

export function lanDescription(mode) {
  if (mode === "local") return "本地优先：受信任网络下优先直连当前局域网（可能与远端网段重叠）。";
  if (mode === "tailscale") return "Tailscale：完全由 Tailscale 引擎决定路由。";
  return "自动：仅在确认局域网可直连时优先走本地。";
}

export function engineSourceLabel(status) {
  const e = status?.engine || {};
  if (e.source === "external") return { text: "手动更新引擎", tone: "accent" };
  if (e.source === "missing") return { text: "引擎缺失", tone: "bad" };
  return { text: "内置兼容引擎", tone: "ok" };
}

export function authSummary(status) {
  const a = status?.auth || {};
  const autoOn = a.enabled !== false;
  if (!autoOn) return { text: "自动恢复已关闭", tone: "idle" };
  if (!a.helperInstalled) return { text: "登录助手未安装", tone: "bad" };
  switch (a.state) {
    case "attempting":
      return { text: "正在自动恢复…", tone: "warn" };
    case "cooldown":
      return { text: `等待重试（${a.nextRetryIn || 0}s）`, tone: "warn" };
    case "failed":
      return { text: "自动恢复未成功", tone: "bad" };
    default:
      return a.lastSuccessAt > 0
        ? { text: "已就绪 · 最近自动恢复成功", tone: "ok" }
        : { text: "已开启 · 助手就绪", tone: "ok" };
  }
}

export function primaryAction(status) {
  if (!status) return { id: "refresh", label: "重试", kind: "primary" };
  const verdict = status.verdict;
  if (verdict === "disabled") return { id: "enable", label: "启用模块", kind: "primary" };
  if (verdict === "stopped") return { id: "start", label: "启动服务", kind: "primary" };
  if (verdict === "ok" || verdict === "network-issue") return { id: "open-panel", label: "打开完整面板", kind: "primary" };
  if (verdict === "needs-login" || verdict === "login-expired") {
    if (status.hint === "login" || status.hint === "wait") return { id: "auth-open", label: status.hint === "login" ? "登录 / 修复登录" : "查看登录状态", kind: "primary" };
    return { id: "refresh", label: "刷新", kind: "primary" };
  }
  if (verdict === "needs-machine-auth") return { id: "open-panel", label: "打开管理面板", kind: "primary" };
  return { id: "restart", label: "重启服务", kind: "primary" };
}

export function secondaryActions(status) {
  if (!status) return [];
  const out = [];
  const v = status.verdict;
  const primary = primaryAction(status).id;
  if (v === "ok" || v === "network-issue" || v === "degraded" || v === "needs-machine-auth") {
    if (primary !== "restart") out.push({ id: "restart", label: "重启服务" });
    out.push({ id: "stop", label: "禁用服务" });
    if (v !== "ok") out.push({ id: "refresh", label: "重新检测" });
  } else if (v === "needs-login" || v === "login-expired") {
    out.push({ id: "open-panel", label: "打开完整面板" });
    out.push({ id: "refresh", label: "重新检测" });
  } else if (v === "starting" || v === "daemon-down") {
    if (primary !== "restart") out.push({ id: "restart", label: "重启服务" });
    out.push({ id: "stop", label: "禁用服务" });
  } else if (v === "disabled") {
    out.push({ id: "open-panel", label: "打开完整面板" });
  }
  return out;
}

export function parseStatus(raw) {
  if (!raw || typeof raw !== "object") return null;
  if (raw.schemaVersion !== 3) return null;
  if (typeof raw.verdict !== "string" || typeof raw.title !== "string") return null;
  return raw;
}

export function formatTime(epochSecs) {
  if (!epochSecs) return "—";
  const d = new Date(epochSecs * 1000);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getMonth() + 1}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function adbdSummary(status) {
  const a = status?.adbd || {};
  if (a.usbDebugging === false) return { text: "USB 调试已关闭", tone: "idle" };
  if (a.enabled !== true) return { text: "未开启", tone: "idle" };
  if (a.listening === true) {
    if (a.silent === "privileged" && a.silentActive === true) return { text: `仅特权 :${a.port ?? ""}`, tone: "ok" };
    return { text: `监听中 :${a.port ?? ""}`, tone: "ok" };
  }
  if (a.state === "failed") return { text: "恢复失败", tone: "bad" };
  if (a.state === "stopping") return { text: "正在停止…", tone: "warn" };
  return { text: "正在启动…", tone: "warn" };
}

export function adbdConnectCommand(status) {
  const a = status?.adbd || {};
  if (a.usbDebugging === false) return "";
  if (a.enabled !== true) return "";
  const ip = status?.ipv4 || a.ipv4 || "";
  const port = a.port || 5354;
  if (!ip) return "";
  return `adb connect ${ip}:${port}`;
}

export function adbdPortCommand(raw) {
  const s = String(raw ?? "").trim();
  if (!/^[0-9]+$/.test(s) || (s.length > 1 && s.startsWith("0"))) throw new Error("端口需为 1024–65535 的数字");
  const n = Number(s);
  if (!Number.isInteger(n) || n < 1024 || n > 65535) throw new Error("端口需为 1024–65535 的数字");
  return `${COMMANDS["adbd-port"]} ${n}`;
}

export function adbSilentLabel(mode) {
  if (mode === "privileged") return "仅特权（Tailscale）";
  if (mode === "all") return "一律允许";
  return "关闭";
}

export function adbSilentDescription(mode) {
  if (mode === "privileged") {
    return "仅特权：只对经本模块 Tailscale 地址进入的 ADB 连接自动授权免弹窗（模块代理为这些密钥写入授权）；USB 与局域网连接仍弹窗确认。会自动开启维持 ADB 调试。";
  }
  if (mode === "all") {
    return "一律允许：关闭 adbd 密钥认证（ro.adb.secure=0），任意公钥连接 USB 或网络都免弹窗。安全风险最高，仅建议临时使用。";
  }
  return "关闭：沿用系统 RSA 确认弹窗；只有已授权或点过“始终允许”的电脑可以连接。";
}

export function adbSilentHint(status) {
  const a = status?.adbd || {};
  const mode = a.silent === "privileged" || a.silent === "all" ? a.silent : "off";
  if (a.usbDebugging === false) {
    return mode === "off" ? "USB 调试总开关已关闭。" : `USB 调试总开关已关闭；${adbSilentLabel(mode)} 将在重新开启 USB 调试后生效。`;
  }
  if (mode === "off") return "关闭：新 ADB 设备沿用系统 RSA 弹窗确认。";
  if (a.silentActive !== true) {
    if (a.policyError) return `静默调试未生效：${a.policyError}（守护会自动重试）。`;
    return `正在应用${adbSilentLabel(mode)}静默调试…`;
  }
  if (mode === "privileged") {
    const n = Number(a.autoAuthorized || 0);
    const host = a.lastAutoHost ? `，最近：${a.lastAutoHost}` : "";
    return `仅特权已生效：仅经本模块 Tailscale 地址进入的 ADB 免弹窗（代理 :${a.port ?? ""} → adbd :${a.backendPort || "?"}）；USB/局域网连接仍需确认。已自动授权 ${n} 个 Tailscale 密钥${host}。`;
  }
  return "一律允许已生效：ro.adb.secure=0，任何能连到 USB/网络的设备都免弹窗；用完请切回关闭。";
}

export function adbSilentCommand(mode) {
  if (!["off", "privileged", "all"].includes(mode)) throw new Error("无效的静默调试模式");
  return `${COMMANDS["adb-silent"]} ${mode}`;
}


export function usbPrefLabel(mode) {
  if (!mode) return "未知";
  if (String(mode).includes("+")) return String(mode).split("+").map(usbPrefLabel).join(" + ");
  switch (mode) {
    case "none":
      return "仅充电";
    case "mtp":
      return "文件传输（MTP）";
    case "ptp":
      return "照片传输（PTP）";
    case "midi":
      return "MIDI";
    case "rndis":
      return "USB 网络共享（RNDIS）";
    case "adb":
      return "USB 调试（ADB）";
    default:
      return String(mode);
  }
}

export function usbDefaultCommand(mode) {
  if (!["none", "mtp", "ptp", "midi", "rndis"].includes(mode)) throw new Error("无效的默认 USB 配置");
  return `${COMMANDS["usb-default"]} ${mode}`;
}

export function adbGrantLabel(mode) {
  if (mode === "once") return "一次";
  if (mode === "off") return "关闭";
  return "长期";
}

export function adbGrantDescription(mode) {
  if (mode === "once") {
    return "一次：新电脑首次连接自动授权，该电脑连接断开时公钥会从 adb_keys 精确删除并标记已失效；再次连接需要重新放行。";
  }
  if (mode === "off") {
    return "关闭：不再自动追加公钥，经本模块 Tailscale 地址进入的 ADB 恢复系统 RSA 弹窗确认。";
  }
  return "长期：经本模块 Tailscale 地址进入的新电脑公钥自动追加到 adb_keys 并长期有效，可在下方单独撤销。";
}

export function adbGrantCommand(mode) {
  if (!["long", "once", "off"].includes(mode)) throw new Error("无效的授权模式");
  return `${COMMANDS["adb-grant"]} ${mode}`;
}

export function adbGrantStateLabel(state) {
  switch (state) {
    case "pending":
      return "待连接";
    case "active":
      return "已授权";
    case "used":
      return "已失效";
    case "revoked":
      return "已撤销";
    default:
      return String(state || "未知");
  }
}

function validFp(fp) {
  const s = String(fp ?? "").trim();
  if (!/^[0-9a-f]{12}$/.test(s)) throw new Error("无效的授权指纹");
  return s;
}

export function adbRevokeCommand(fp) {
  return `${COMMANDS["adb-revoke"]} ${validFp(fp)}`;
}

export function adbGrantAllowCommand(fp) {
  return `${COMMANDS["adb-grant"]} allow ${validFp(fp)}`;
}

export function pairAcceptCommand(input) {
  const s = String(input ?? "").trim();
  if (!s) throw new Error("请粘贴邀请链接或邀请码");
  if (s.length > 512) throw new Error("邀请链接过长");
  if (!/^[A-Za-z0-9._~:/?#=&%\-]+$/.test(s)) throw new Error("邀请链接或邀请码包含不支持的字符");
  return `${COMMANDS["pair-accept"]} ${s}`;
}

export function pairShareCommand(email) {
  const s = String(email ?? "").trim();
  if (!s) return COMMANDS["pair-share"];
  if (s.length > 254 || !/^[A-Za-z0-9._%+\-@]+$/.test(s) || !s.includes("@")) {
    throw new Error("邮箱格式无效");
  }
  return `${COMMANDS["pair-share"]} ${s}`;
}

export function pairTokenCommand(token) {
  const s = String(token ?? "").trim();
  if (!s) throw new Error("请粘贴 tskey-api- 开头的用户 API token");
  if (s === "clear") return `${COMMANDS["pair-token-set"]} clear`;
  if (!/^tskey-api-[A-Za-z0-9_-]{12,}$/.test(s)) {
    throw new Error("token 格式无效（应为 tskey-api- 开头）");
  }
  return `${COMMANDS["pair-token-set"]} ${s}`;
}

export function pairRevokeCommand(id) {
  const s = String(id ?? "").trim();
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(s)) throw new Error("邀请 ID 格式无效");
  return `${COMMANDS["pair-revoke"]} ${s}`;
}

export function pairInviteStateLabel(invite) {
  if (invite && invite.accepted === true) {
    return invite.acceptedBy ? `已接受（${invite.acceptedBy}）` : "已接受";
  }
  return "待接受";
}
