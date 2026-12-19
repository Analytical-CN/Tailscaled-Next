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
  if (v === "ok" || v === "network-issue" || v === "degraded" || v === "needs-login" || v === "login-expired" || v === "needs-machine-auth") {
    if (primaryAction(status).id !== "restart" && v !== "needs-login" && v !== "login-expired") out.push({ id: "restart", label: "重启服务" });
    if (v === "needs-login" || v === "login-expired") {
      out.push({ id: "open-panel", label: "打开完整面板" });
    }
    if (v !== "ok") out.push({ id: "refresh", label: "重新检测" });
  }
  if (v === "starting" || v === "daemon-down") out.push({ id: "restart", label: "重启服务" });
  if (v === "disabled") out.push({ id: "open-panel", label: "打开完整面板" });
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
  if (a.enabled !== true) return { text: "未开启", tone: "idle" };
  if (a.listening === true) return { text: `监听中 :${a.port ?? ""}`, tone: "ok" };
  if (a.state === "failed") return { text: "恢复失败", tone: "bad" };
  if (a.state === "stopping") return { text: "正在停止…", tone: "warn" };
  return { text: "正在启动…", tone: "warn" };
}

export function adbdConnectCommand(status) {
  const a = status?.adbd || {};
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
