import {
  COMMANDS,
  adbGrantAllowCommand,
  adbGrantCommand,
  adbGrantDescription,
  adbGrantLabel,
  adbGrantStateLabel,
  adbRevokeCommand,
  adbdConnectCommand,
  adbdPortCommand,
  adbdSummary,
  adbSilentCommand,
  adbSilentDescription,
  adbSilentHint,
  adbSilentLabel,
  authSummary,
  engineSourceLabel,
  expiryText,
  formatTime,
  iconForVerdict,
  lanDescription,
  lanLabel,
  pairAcceptCommand,
  pairInviteStateLabel,
  pairRevokeCommand,
  pairShareCommand,
  pairTokenCommand,
  parseStatus,
  primaryAction,
  secondaryActions,
  toneForVerdict,
  usbDefaultCommand,
  usbPrefLabel,
} from "./logic.js";

const $ = (id) => document.getElementById(id);
const SNAP_KEY = "tsnext.snapshot.v1";
const SNAP_MAX_AGE = 24 * 3600 * 1000;
const DONATE_PROMPT_KEY = "tsnext.donatePrompt.v1";
const DONATE_PROMPT_COUNT = 5;
const POLL_FAST_MS = 2000;
const POLL_IDLE_MS = 12000;
const DONATE_DEFAULT_LEAD = "如果 Tailscaled Next 对你有帮助，欢迎请作者喝杯咖啡。";

let status = null;
let engine = null;
let activeTab = "status";
let busy = false;
let busyLabel = "";
let notice = null;
let refreshTimer = null;
let lanDraft = "auto";
let silentDraft = "off";
let grantDraft = "long";
let adbTarget = "";
let pairTargetId = "";
let pairInviteUrl = "";
let pairInvites = [];
let pairRole = "share";
let usbPref = null;
let usbPrefPending = null;
let outputMode = null;
let seq = 0;

const ICONS = {
  check: '<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M8.2 12.3l2.5 2.5 5-5.2"/></svg>',
  warn: '<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.5l9.2 16H2.8l9.2-16z"/><path d="M12 9.5v4.5M12 17h.01"/></svg>',
  alert: '<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7.5v5.5M12 16.5h.01"/></svg>',
  sync: '<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 10-2.3 6.3"/><path d="M20 4v7h-7"/></svg>',
  pause: '<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M10 9v6M14 9v6"/></svg>',
};

function ksuExec(command) {
  return new Promise((resolve, reject) => {
    if (!window.ksu || typeof window.ksu.exec !== "function") {
      reject(new Error("未检测到 KernelSU WebUI 桥接，请在 KernelSU 管理器中打开"));
      return;
    }
    const name = `__next_cb_${Date.now()}_${seq++}`;
    window[name] = (errno, stdout, stderr) => {
      try { delete window[name]; } catch (_) {}
      resolve({ errno: Number(errno) || 0, stdout: String(stdout ?? ""), stderr: String(stderr ?? "") });
    };
    try {
      window.ksu.exec(command, "{}", name);
    } catch (e) {
      try { delete window[name]; } catch (_) {}
      reject(e);
    }
  });
}

async function run(command, timeoutMs) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = window.setTimeout(() => reject(new Error("操作超时，请稍后重试")), timeoutMs);
  });
  try {
    const result = await Promise.race([ksuExec(command), timeout]);
    if (result.errno !== 0) {
      const message = (result.stderr || result.stdout || `命令失败（${result.errno}）`).trim();
      throw new Error(message);
    }
    return result.stdout;
  } finally {
    window.clearTimeout(timer);
  }
}

function setNotice(text, isError = false) {
  notice = text ? { text, isError } : null;
  const el = $("notice");
  if (!notice) {
    el.hidden = true;
    el.textContent = "";
    return;
  }
  el.hidden = false;
  el.textContent = notice.text;
  el.className = isError ? "notice error" : "notice";
}

function saveSnapshot(value) {
  try {
    window.localStorage.setItem(SNAP_KEY, JSON.stringify({ at: Date.now(), value }));
  } catch (_) {}
}

function loadSnapshot() {
  try {
    const raw = window.localStorage.getItem(SNAP_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (!parsed || Date.now() - parsed.at > SNAP_MAX_AGE) return null;
    return parseStatus(parsed.value);
  } catch (_) {
    return null;
  }
}

function clearChildren(el) {
  while (el.firstChild) el.removeChild(el.firstChild);
}

function makeButton(label, id, kind = "", extraClass = "") {
  const b = document.createElement("button");
  b.type = "button";
  b.className = ["btn", kind, extraClass].filter(Boolean).join(" ");
  b.dataset.act = id;
  b.textContent = busyLabel && busy && id !== "refresh" ? busyLabel : label;
  if (busy && id !== "refresh") b.disabled = true;
  return b;
}

function makeChip(text, tone = "") {
  const span = document.createElement("span");
  span.className = ["chip", tone].filter(Boolean).join(" ");
  span.textContent = text;
  return span;
}

function renderHero() {
  const hero = $("hero");
  const icon = $("hero-icon");
  if (!status) {
    hero.dataset.tone = "idle";
    $("hero-title").textContent = "正在读取状态…";
    $("hero-detail").textContent = "请稍候";
    $("hero-chips").replaceChildren();
    $("hero-actions").replaceChildren();
    return;
  }
  const tone = toneForVerdict(status.verdict);
  hero.dataset.tone = tone;
  const iconKey = busy ? "sync" : iconForVerdict(status.verdict);
  icon.innerHTML = ICONS[iconKey] || ICONS.pause;
  $("hero-title").textContent = busy && busyLabel ? busyLabel : status.title;
  $("hero-detail").textContent = status.detail || "";

  const chips = $("hero-chips");
  clearChildren(chips);
  if (status.hostname) chips.appendChild(makeChip(status.hostname));
  if (status.backendState === "Running" && typeof status.peersOnline === "number") {
    chips.appendChild(makeChip(`在线节点 ${status.peersOnline}/${status.peersTotal ?? 0}`, status.peersOnline > 0 ? "ok" : "warn"));
  }
  if (status.mode) chips.appendChild(makeChip(status.mode === "native" ? "原生模式" : "用户空间模式"));
  chips.hidden = chips.childElementCount === 0;

  const actions = $("hero-actions");
  clearChildren(actions);
  const primary = primaryAction(status);
  actions.appendChild(makeButton(primary.label, primary.id, "primary"));
  for (const item of secondaryActions(status)) {
    actions.appendChild(makeButton(item.label, item.id));
  }
}

function renderStatusPage() {
  renderHero();
  const ipCard = $("ip-card");
  if (status && status.ipv4) {
    ipCard.hidden = false;
    $("ip-text").textContent = status.ipv4;
    $("copy-ip").disabled = busy;
  } else {
    ipCard.hidden = true;
  }

  // Auto login card
  const auth = status?.auth || {};
  const summary = authSummary(status);
  const badge = $("auth-badge");
  badge.textContent = summary.text;
  badge.className = `pill ${summary.tone}`;
  const authLine = $("auth-line");
  if (!auth.helperInstalled) {
    authLine.textContent = "未检测到登录助手 APK。请重新安装模块以启用登录过期自动恢复。";
  } else if (auth.state === "attempting") {
    authLine.textContent = "正在后台使用登录助手中保存的账户会话重新连接 Tailscale…";
  } else if (auth.state === "failed" && auth.lastError) {
    authLine.textContent = `自动恢复未成功：${auth.lastError}`;
  } else if (auth.lastSuccessAt) {
    const count = Number(auth.successCount || 0);
    authLine.textContent = `上次自动恢复成功：${formatTime(auth.lastSuccessAt)}${count > 0 ? ` · 累计 ${count} 次` : ""}。登录过期时会自动静默重连。`;
  } else {
    authLine.textContent = "登录过期时自动使用登录助手中保存的账户会话静默重连（支持 Microsoft / Google / GitHub）。首次使用请打开“Tailscaled Next 登录助手”应用完成一次登录（之后保持后台就绪即可）。";
  }
  const auto = $("auto-auth");
  const on = status?.auth?.enabled !== false;
  auto.setAttribute("aria-checked", String(on));
  auto.disabled = busy || !status;
  auto.setAttribute("aria-label", on ? "关闭自动恢复登录" : "开启自动恢复登录");
  const authActions = $("auth-actions");
  clearChildren(authActions);
  if (auth.helperInstalled) {
    authActions.appendChild(makeButton("打开登录助手", "auth-open", "primary"));
    authActions.appendChild(makeButton("立即重试自动恢复", "auth-retry"));
    authActions.appendChild(makeButton("在浏览器打开登录页", "open-auth-url"));
  } else {
    authActions.appendChild(makeButton("在浏览器打开登录页", "open-auth-url"));
  }

  // Facts
  $("f-hostname").textContent = status?.hostname || "—";
  $("f-tailnet").textContent = status?.tailnet || "—";
  $("f-peers").textContent = status ? `${status.peersOnline ?? 0} / ${status.peersTotal ?? 0}` : "—";
  const diag = status?.diagnosis;
  const diagCell = $("f-diag");
  if (diagCell) {
    diagCell.textContent = diag?.label || "—";
    diagCell.title = diag?.summary || "";
  }
  const exp = expiryText(status);
  $("f-expiry").textContent = status?.keyExpiry ? `${exp}（${status.keyExpiry.slice(0, 10)}）` : exp;
  $("f-lan").textContent = lanLabel(status?.lanMode);
  $("f-engine").textContent = status?.engine?.current || "—";

  $("version").textContent = status?.moduleVersion || "beta1004";
  $("about-ver").textContent = `${status?.moduleVersion || "beta1004"} · by Analytical_CN`;
  const restoreCount = Number(auth.successCount || 0);
  $("support-sub").textContent = restoreCount > 0 ? `已自动恢复登录 ${restoreCount} 次 · 自愿赞助` : "自愿赞助，不影响任何功能";
  renderPeers();
}

function renderPeers() {
  const list = $("peers-list");
  const badge = $("peers-badge");
  const empty = $("peers-empty");
  if (!list || !badge || !empty) return;
  clearChildren(list);
  const peers = Array.isArray(status?.peers) ? status.peers.filter((p) => p && typeof p === "object") : [];
  const online = peers.filter((p) => p.online === true).length;
  badge.textContent = peers.length ? `在线 ${online} / ${peers.length}` : "—";
  badge.className = `pill${peers.length && online === peers.length ? " ok" : peers.length ? " warn" : ""}`;
  empty.hidden = !status || peers.length > 0;
  for (const p of peers) {
    const li = document.createElement("li");
    li.className = p.online ? "peer online" : "peer";
    const dot = document.createElement("span");
    dot.className = "peer-dot";
    dot.setAttribute("aria-hidden", "true");
    const main = document.createElement("div");
    main.className = "peer-main";
    const name = document.createElement("strong");
    name.textContent = p.name || p.host || "未命名节点";
    const meta = document.createElement("span");
    meta.className = "muted small";
    const bits = [];
    if (p.ipv4) bits.push(p.ipv4);
    if (p.online) bits.push(p.direct ? "直连" : p.relay ? `中继 ${p.relay}` : "在线");
    else bits.push(p.lastSeen ? `离线 · ${String(p.lastSeen).slice(0, 10)}` : "离线");
    if (p.os) bits.push(p.os);
    meta.textContent = bits.join(" · ");
    main.append(name, meta);
    li.append(dot, main);
    if (p.ipv4) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn small";
      btn.dataset.act = "copy-peer";
      btn.dataset.ip = p.ipv4;
      btn.textContent = "复制 IP";
      li.appendChild(btn);
    }
    list.appendChild(li);
  }
}

function renderEnginePage() {
  const e = engine || status?.engine || {};
  engine = e;
  const source = engineSourceLabel({ engine: e });
  const sourceBadge = $("engine-source");
  sourceBadge.textContent = source.text;
  sourceBadge.className = `pill ${source.tone}`;
  $("engine-current").textContent = e.current || "—";
  $("engine-bundled").textContent = e.bundled || "—";
  $("engine-latest").textContent = e.latest || "尚未检查";
  $("engine-staged").textContent = e.staged || "无";
  $("step-check").textContent = e.latest ? `已检查：${e.latest}` : "未检查";
  $("step-check").className = `step-state ${e.latest ? "ok" : ""}`;
  $("step-prepare").textContent = e.staged ? `已校验：${e.staged}` : "未下载";
  $("step-prepare").className = `step-state ${e.staged ? "ok" : ""}`;
  const applied = e.staged && e.current === e.staged;
  $("step-apply").textContent = applied ? "已应用" : e.staged ? "等待应用" : "未应用";
  $("step-apply").className = `step-state ${applied ? "ok" : e.staged ? "warn" : ""}`;

  const actions = $("engine-actions");
  clearChildren(actions);
  actions.appendChild(makeButton("检查更新", "engine-check"));
  const canPrepare = Boolean(e.latest) && (e.updateAvailable || !e.staged || e.staged === e.latest);
  const prepareBtn = makeButton("下载并校验", "engine-prepare");
  if (!canPrepare) prepareBtn.disabled = true;
  actions.appendChild(prepareBtn);
  const applyBtn = makeButton("应用并重启", "engine-apply", "primary");
  if (!e.staged) applyBtn.disabled = true;
  actions.appendChild(applyBtn);
  if (e.source === "external") {
    actions.appendChild(makeButton("恢复内置引擎", "engine-reset", "danger"));
  }
}

function renderSettingsPage() {
  const lan = status?.lanMode || "auto";
  if (lanDraft !== "auto" && lanDraft !== "local" && lanDraft !== "tailscale") lanDraft = lan;
  document.querySelectorAll("#lan-options button").forEach((btn) => {
    const selected = btn.dataset.lan === lanDraft;
    btn.setAttribute("aria-checked", String(selected));
    btn.disabled = busy || status?.mode === "userspace" || !status;
  });
  $("lan-desc").textContent = lanDescription(lanDraft);
  const lanApply = $("lan-apply");
  lanApply.disabled = busy || !status || status.mode === "userspace" || lanDraft === lan;
  lanApply.textContent = busy ? busyLabel || "处理中…" : lanDraft === lan ? "当前已应用" : `应用：${lanLabel(lanDraft)}`;

}

function renderAdbPage() {
  // USB debugging master switch + three-state silent mode (click applies immediately)
  const adbd = status?.adbd || {};
  const usbOn = adbd.usbDebugging === true;
  const usbSwitch = $("adb-usb");
  usbSwitch.setAttribute("aria-checked", String(usbOn));
  usbSwitch.disabled = busy || !status;
  usbSwitch.setAttribute("aria-label", usbOn ? "关闭 USB 调试" : "开启 USB 调试");
  const currentSilent = adbd.silent === "privileged" || adbd.silent === "all" ? adbd.silent : "off";
  if (!["off", "privileged", "all"].includes(silentDraft)) silentDraft = currentSilent;
  document.querySelectorAll("#adb-silent-options button[data-silent]").forEach((btn) => {
    const selected = btn.dataset.silent === silentDraft;
    btn.setAttribute("aria-checked", String(selected));
    btn.disabled = busy || !status;
  });
  $("adb-silent-desc").textContent = adbSilentDescription(silentDraft);
  $("adb-silent-hint").textContent = adbSilentHint(status);

  // ADB maintenance
  const adbdOn = adbd.enabled === true;
  const adbdSwitch = $("adbd-keep");
  adbdSwitch.setAttribute("aria-checked", String(adbdOn));
  adbdSwitch.disabled = busy || !status;
  adbdSwitch.setAttribute("aria-label", adbdOn ? "关闭维持 ADB 调试" : "开启维持 ADB 调试");
  const portInput = $("adbd-port");
  if (document.activeElement !== portInput) portInput.value = String(adbd.port ?? 5354);
  portInput.disabled = busy || !status;
  const draftPort = String(portInput.value ?? "").trim();
  const portApply = $("adbd-port-apply");
  portApply.disabled = busy || !status || draftPort === String(adbd.port ?? 5354);
  const adbdInfo = adbdSummary(status);
  const adbdBadge = $("adbd-badge");
  adbdBadge.textContent = adbdInfo.text;
  adbdBadge.className = `pill ${adbdInfo.tone}`;
  const adbdConnect = $("adbd-connect");
  const adbdCmd = adbdConnectCommand(status);
  if (adbdOn && adbdCmd) {
    adbdConnect.hidden = false;
    $("adbd-cmd").textContent = adbdCmd;
    $("copy-adbd").disabled = busy;
  } else {
    adbdConnect.hidden = true;
  }
  const adbdHint = $("adbd-hint");
  if (!adbdOn) {
    adbdHint.textContent = "默认关闭。开启后守护会保持 adbd 在设定端口监听；关闭时会清除 TCP 端口并重启 adbd。";
  } else if (adbd.state === "failed" && adbd.lastError) {
    adbdHint.textContent = `最近一次恢复失败：${adbd.lastError}。守护会退避重试。`;
  } else if (adbd.listening) {
    adbdHint.textContent = `adbd 正在端口 ${adbd.port} 监听${adbd.pid ? `（PID ${adbd.pid}）` : ""}。首次连接需在设备上确认 RSA 授权。`;
  } else if (adbd.state === "stopping") {
    adbdHint.textContent = "正在停止 TCP 调试监听…";
  } else {
    adbdHint.textContent = `已开启，正在等待 adbd 在端口 ${adbd.port} 就绪…`;
  }

  // Default USB preference (system Developer options default; no gadget polling)
  const pref = usbPref || {};
  const prefAvailable = pref.available === true;
  const prefMode = prefAvailable && ["none", "mtp", "ptp", "midi", "rndis"].includes(pref.default) ? pref.default : "";
  const selectedPref = usbPrefPending || prefMode;
  document.querySelectorAll("#usb-pref-options button[data-usb-pref]").forEach((btn) => {
    const selected = btn.dataset.usbPref === selectedPref;
    btn.setAttribute("aria-checked", String(selected));
    btn.disabled = busy || !status || !prefAvailable;
  });
  const prefBadge = $("usb-pref-badge");
  if (!status) {
    prefBadge.textContent = "—";
    prefBadge.className = "pill";
  } else if (!prefAvailable) {
    prefBadge.textContent = "不可用";
    prefBadge.className = "pill bad";
  } else {
    prefBadge.textContent = usbPrefLabel(pref.default);
    prefBadge.className = "pill ok";
  }
  const prefHint = $("usb-pref-hint");
  if (!status) {
    prefHint.textContent = "";
  } else if (!prefAvailable) {
    prefHint.textContent = pref.error
      ? `系统未提供可读取的默认 USB 配置：${pref.error}`
      : "系统未提供可读取的默认 USB 配置（读取系统 USB 状态失败）。";
  } else {
    const base = pref.connected
      ? `已连接，当前 USB 组合：${usbPrefLabel(pref.current)}。`
      : "当前未连接 USB；插线解锁后系统按默认偏好应用。";
    const rndisNote = selectedPref === "rndis" || prefMode === "rndis"
      ? "「USB 网络共享」只写入默认组合，实际共享仍需系统网络共享服务配合。"
      : "";
    const configured = typeof pref.configured === "string" && pref.configured ? pref.configured : "";
    const autoNote = configured
      ? `充电时自动再应用一次已保存配置：${usbPrefLabel(configured)}。`
      : "尚未保存默认配置；充电时不会自动改写 USB 组合，点选后才会保存并在充电时自动重应用。";
    prefHint.textContent = `点选即写入系统「默认 USB 配置」（与开发者选项同一项，由 UsbDeviceManager 持久化）。${base}${rndisNote}${autoNote}`;
  }

  renderPairSection(adbd);
}

function applyPairRole() {
  const role = pairRole === "accept" ? "accept" : "share";
  $("pair-pane-share").hidden = role !== "share";
  $("pair-pane-accept").hidden = role !== "accept";
  document.querySelectorAll("#pair-role button[data-pair-role]").forEach((btn) => {
    const selected = btn.dataset.pairRole === role;
    btn.setAttribute("aria-selected", String(selected));
    btn.classList.toggle("active", selected);
  });
}

function renderPairSection(adbd) {
  applyPairRole();
  const silentAll = adbd.silent === "all";
  const grantMode = ["long", "once", "off"].includes(adbd.grantMode) ? adbd.grantMode : "long";
  if (!["long", "once", "off"].includes(grantDraft)) grantDraft = grantMode;
  document.querySelectorAll("#adb-grant-options button[data-grant]").forEach((btn) => {
    const selected = btn.dataset.grant === grantDraft;
    btn.setAttribute("aria-checked", String(selected));
    btn.disabled = busy || !status || silentAll;
  });
  $("adb-grant-desc").textContent = adbGrantDescription(grantDraft);
  $("adb-grant-warn").hidden = !silentAll;
  $("adb-grant-switch").disabled = busy || !status;

  const pairBadge = $("pair-badge");
  if (silentAll) {
    pairBadge.textContent = `授权：${adbGrantLabel(grantMode)} · 未生效`;
    pairBadge.className = "pill warn";
  } else {
    pairBadge.textContent = `授权：${adbGrantLabel(grantMode)}`;
    pairBadge.className = `pill ${grantMode === "off" ? "idle" : "ok"}`;
  }

  $("pair-self-name").textContent = status?.dnsName || status?.hostname || "—";

  // Share side: token present -> one-click invite link; otherwise open the admin page.
  const tokenReady = status?.pair?.tokenReady === true;
  $("pair-share-no-token").hidden = tokenReady;
  $("pair-share-token").hidden = !tokenReady;
  $("pair-share-open").disabled = busy || !status;
  $("pair-share-email").disabled = busy || !status;
  $("pair-share-btn").disabled = busy || !status;
  $("pair-invites-btn").disabled = busy || !status;
  $("pair-share-result").hidden = !pairInviteUrl;
  if (pairInviteUrl) $("pair-invite-url").value = pairInviteUrl;
  $("pair-share-hint").textContent = tokenReady
    ? "已保存 API token：点「生成邀请链接」直接出链接并可复制；留空邮箱只生成链接，填邮箱由 Tailscale 发邮件。"
    : "未保存 API token：用「打开分享页」手动复制邀请链接，或在下方保存 tskey-api- token 后一键生成。";

  const inviteList = $("pair-invite-list");
  clearChildren(inviteList);
  if (tokenReady && pairInvites.length) {
    for (const inv of pairInvites) {
      const id = inv && inv.id != null ? String(inv.id) : "";
      if (!id) continue;
      const row = document.createElement("div");
      row.className = "grant-row";
      const info = document.createElement("div");
      info.className = "grant-info";
      const title = document.createElement("div");
      title.className = "grant-host";
      title.textContent = inv.email || "（未指定邮箱）";
      const meta = document.createElement("div");
      meta.className = "muted small mono";
      meta.textContent = `${id} · ${pairInviteStateLabel(inv)}`;
      info.appendChild(title);
      info.appendChild(meta);
      row.appendChild(info);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn small";
      btn.textContent = "撤销";
      btn.disabled = busy;
      btn.dataset.act = "pair-revoke";
      btn.dataset.id = id;
      row.appendChild(btn);
      inviteList.appendChild(row);
    }
  }

  const input = $("pair-invite-input");
  input.disabled = busy || !status;
  $("pair-accept-btn").disabled = busy || !status || !String(input.value || "").trim();
  $("pair-accept-hint").textContent = adbd.silent === "privileged" && adbd.proxyRunning === true
    ? "仅特权已生效：对方接受邀请并连入后，首次 adb connect 会按当前授权模式自动授权；点「打开确认页」会用登录助手打开邀请页，登录后点一次 Accept 即可。"
    : "提示：需先在「静默 USB 调试」选「仅特权（Tailscale）」并开启「维持 ADB 调试」，否则对方连进来仍会弹系统确认。";

  const list = $("adb-grants-list");
  clearChildren(list);
  const grants = Array.isArray(adbd.grants)
    ? adbd.grants.filter((g) => g && typeof g.fp === "string" && ["pending", "active", "used", "revoked"].includes(g.state))
    : [];
  if (!grants.length) {
    $("adb-grants-hint").textContent = "暂无自动授权记录；对方首次 adb connect 后会出现在这里。";
    return;
  }
  $("adb-grants-hint").textContent = "撤销只删除 adb_keys 中的该公钥行（新连接立即失败）；已建立的连接需关闭「维持 ADB 调试」或重启 adbd 才会断开。";
  for (const g of grants.slice().reverse()) {
    const row = document.createElement("div");
    row.className = "grant-row";
    const info = document.createElement("div");
    info.className = "grant-info";
    const host = document.createElement("div");
    host.className = "grant-host";
    host.textContent = g.host || "unknown";
    const meta = document.createElement("div");
    meta.className = "muted small mono";
    meta.textContent = `${g.fp} · ${g.mode === "once" ? "一次" : "长期"} · ${adbGrantStateLabel(g.state)}`;
    info.appendChild(host);
    info.appendChild(meta);
    row.appendChild(info);
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "btn small";
    btn.disabled = busy;
    if (g.state === "active" || g.state === "pending") {
      btn.textContent = "撤销";
      btn.dataset.act = "adb-revoke";
    } else {
      btn.textContent = "重新放行";
      btn.dataset.act = "adb-grant-allow";
    }
    btn.dataset.fp = g.fp;
    row.appendChild(btn);
    list.appendChild(row);
  }
}

function renderAll() {
  renderStatusPage();
  renderEnginePage();
  renderSettingsPage();
  renderAdbPage();
  const refresh = $("refresh");
  refresh.disabled = busy;
  refresh.classList.toggle("spinning", busy);
}

function setTab(tab) {
  activeTab = tab;
  document.querySelectorAll(".page").forEach((el) => {
    el.hidden = el.id !== `page-${tab}`;
  });
  document.querySelectorAll(".tab").forEach((el) => {
    const active = el.dataset.tab === tab;
    el.classList.toggle("active", active);
    if (active) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  });
  if (tab === "adb") void loadUsbPref(true);
}

function applyStatus(next) {
  const parsed = parseStatus(next);
  if (!parsed) return;
  status = parsed;
  engine = parsed.engine || engine;
  if (!busy) {
    lanDraft = status.lanMode || "auto";
    silentDraft = status.adbd?.silent === "privileged" || status.adbd?.silent === "all" ? status.adbd.silent : "off";
  }
  saveSnapshot(status);
  renderAll();
  maybePromptDonate();
}

async function loadStatus(explicit = false, quiet = false) {
  if (busy && !quiet) return;
  if (explicit) $("refresh").classList.add("spinning");
  try {
    const raw = await run(COMMANDS.status, 6000);
    applyStatus(JSON.parse(raw));
    if (explicit) setNotice(null);
  } catch (error) {
    if (!quiet || !status) {
      setNotice(`读取状态失败：${error.message || error}`, true);
      if (status) {
        $("hero-detail").textContent = "读取状态失败，显示的是上次缓存信息";
      }
    }
  } finally {
    $("refresh").classList.remove("spinning");
    $("refresh").disabled = false;
    if (!busy) schedulePoll();
  }
}

async function loadUsbPref(quiet = true) {
  try {
    const raw = await run(COMMANDS["usb-pref"], 12000);
    const data = parseStructured(raw);
    if (data && data.ok && data.usbPref && typeof data.usbPref === "object") usbPref = data.usbPref;
    else usbPref = { available: false, error: (data && data.message) || "无法读取默认 USB 配置" };
  } catch (error) {
    usbPref = { available: false, error: error.message || String(error) };
    if (!quiet) setNotice(`读取默认 USB 配置失败：${error.message || error}`, true);
  }
  renderAdbPage();
}

function parseStructured(raw) {
  try {
    const obj = JSON.parse(raw);
    return obj && typeof obj === "object" ? obj : null;
  } catch (_) {
    return null;
  }
}

async function actionOpenPanel() {
  const raw = await run(COMMANDS["web-ensure"], 10000);
  const data = parseStructured(raw);
  if (data && data.ok && data.url) {
    window.location.href = data.url;
    return;
  }
  if (status?.webUrl) {
    window.location.href = status.webUrl;
    return;
  }
  throw new Error("面板地址不可用");
}

async function actionAuthOpen() {
  try {
    const out = await run(COMMANDS["auth-open"], 12000);
    setNotice(out.trim() || "已打开登录助手，请在弹出的窗口中完成登录");
  } catch (error) {
    setNotice(`无法打开登录助手：${error.message || error}。可尝试“在浏览器打开登录页”。`, true);
  }
}

async function actionOpenAuthUrl() {
  const raw = await run(COMMANDS["auth-url"], 12000);
  const data = parseStructured(raw);
  if (data && data.ok && data.url) {
    window.location.href = data.url;
    return;
  }
  throw new Error((data && data.message) || "无法获取登录链接");
}

async function handleAction(action) {
  if (action === "refresh") {
    await loadStatus(true);
    if (activeTab === "adb") await loadUsbPref(true);
    return;
  }
  if (busy) return;
  if (action === "disable" && !window.confirm("禁用 Tailscaled Next 会立即停止 Tailscale 服务，确定继续？")) return;
  if (action === "engine-apply" && !window.confirm("应用新引擎会重启 Tailscale 服务，失败会自动回滚。继续？")) return;
  if (action === "engine-reset" && !window.confirm("恢复内置兼容引擎并重启 Tailscale 服务？")) return;
  if (action === "toggle-adbd") {
    const turningOn = status?.adbd?.enabled !== true;
    const text = turningOn
      ? "开启维持 ADB 调试会设置 adbd TCP 端口；首次生效需要重启 adbd，当前 adb 连接会短暂断开并自动重连。继续？"
      : "关闭维持 ADB 调试会清除 TCP 调试端口并重启 adbd，当前无线 adb 连接会断开。继续？";
    if (!window.confirm(text)) return;
  }
  if (action === "toggle-usb-debug") {
    const turningOn = status?.adbd?.usbDebugging !== true;
    const text = turningOn
      ? "开启系统 USB 调试（adb_enabled=1），随后按当前静默调试设置应用。继续？"
      : "关闭 USB 调试（adb_enabled=0）会立即停止 adbd：USB、无线与 Tailscale 上的 ADB 都会断开，需要在本机面板重新开启才能恢复。确定关闭？";
    if (!window.confirm(text)) return;
  }
  if (action === "stop") {
    if (!window.confirm("禁用服务会停止 Tailscale 服务并取消开机自启（相关组件随之停止）；之后可在主页点击「启动服务」恢复。确定？")) return;
  }
  if (action === "switch-privileged") {
    silentDraft = "privileged";
    action = "apply-adb-silent";
  }
  if (action === "apply-adb-silent") {
    const current = status?.adbd?.silent === "privileged" || status?.adbd?.silent === "all" ? status.adbd.silent : "off";
    const next = ["off", "privileged", "all"].includes(silentDraft) ? silentDraft : "off";
    const cancel = () => { silentDraft = current; renderAll(); };
    if (next === current) { cancel(); return; }
    if (next === "all") {
      if (!window.confirm("“一律允许”会关闭 adbd 密钥认证（ro.adb.secure=0）：任何能连到 USB/网络的设备都无需确认即可进入 ADB shell，直到切回关闭或停止模块。确定继续？")) { cancel(); return; }
    } else if (next === "privileged") {
      if (!window.confirm("“仅特权”只让经本模块 Tailscale 地址进入的 ADB 免弹窗（模块代理为这些连接授权），USB/局域网连接仍需系统确认。应用会重启 adbd 并短暂断开现有 ADB；还会自动开启维持 ADB 调试。继续？")) { cancel(); return; }
    } else if (current === "all") {
      if (!window.confirm("切回“关闭”会恢复 adbd 密钥认证（ro.adb.secure）并重启 adbd，当前免认证连接将断开。确定？")) { cancel(); return; }
    } else {
      if (!window.confirm("切换静默调试会重启 adbd 并短暂断开现有 ADB。继续？")) { cancel(); return; }
    }
  }

  if (action === "apply-usb-pref") {
    if (!usbPrefPending) return;
    if (usbPrefPending === "rndis" && !window.confirm("「USB 网络共享」会写入系统默认 USB 组合；实际共享仍需系统网络共享服务配合（部分 ROM 需先在通知栏或设置中开启一次 USB 网络共享）。继续？")) {
      usbPrefPending = null;
      renderAll();
      return;
    }
  }

  if (action === "apply-adb-grant") {
    const current = ["long", "once", "off"].includes(status?.adbd?.grantMode) ? status.adbd.grantMode : "long";
    const next = ["long", "once", "off"].includes(grantDraft) ? grantDraft : "long";
    const cancel = () => { grantDraft = current; renderAll(); };
    if (next === current) { cancel(); return; }
    if (next === "off") {
      if (!window.confirm("关闭自动授权：经本模块 Tailscale 地址进入的新 ADB 连接恢复系统 RSA 弹窗确认。继续？")) { cancel(); return; }
    } else if (next === "once") {
      if (!window.confirm("一次授权：新电脑首次连接自动授权，连接断开后其公钥会从 adb_keys 自动删除并标记已失效；再次连接需要重新放行。继续？")) { cancel(); return; }
    } else {
      if (!window.confirm("长期授权：经本模块 Tailscale 地址进入的新电脑公钥会长期保留在 adb_keys，可在列表单独撤销。继续？")) { cancel(); return; }
    }
  }
  if (action === "adb-revoke" && !window.confirm("撤销会从 adb_keys 删除该公钥行：新连接立即失败；已建立的连接不断，需关闭「维持 ADB 调试」或重启 adbd 才会断开。确定？")) return;
  if (action === "pair-revoke" && !window.confirm("撤销该邀请后，对方用此链接将无法再接受分享。确定？")) return;
  if (action === "pair-token-clear" && !window.confirm("清除保存的 API token 后「生成邀请链接」将不可用，只能改用「打开分享页」。确定？")) return;

  busy = true;
  busyLabel = "";
  const labels = {
    start: "正在启动服务…",
    stop: "正在禁用服务…",
    restart: "正在重启服务…",
    enable: "正在启用…",
    disable: "正在禁用…",
    "lan-apply": "正在切换局域网模式…",
    "auth-retry": "正在重试自动登录…",
    "engine-check": "正在检查更新…",
    "engine-prepare": "正在下载并校验引擎…",
    "engine-apply": "正在应用引擎并重启…",
    "engine-reset": "正在恢复内置引擎…",
    "toggle-auto": "正在保存设置…",
    "toggle-adbd": "正在更新 ADB 设置…",
    "adbd-port": "正在应用 ADB 端口…",
    "toggle-usb-debug": "正在切换 USB 调试…",
    "apply-adb-silent": "正在应用静默调试…",
    "apply-usb-pref": "正在写入默认 USB 配置…",
    "apply-adb-grant": "正在切换授权模式…",
    "adb-revoke": "正在撤销授权…",
    "adb-grant-allow": "正在重新放行…",
    "pair-accept": "正在打开邀请确认页…",
    "pair-share": "正在生成邀请链接…",
    "pair-share-open": "正在打开分享页…",
    "pair-invites": "正在读取邀请列表…",
    "pair-revoke": "正在撤销邀请…",
    "pair-token-save": "正在保存 token…",
    "pair-token-clear": "正在清除 token…",
    "copy-invite": "正在复制…",
  };
  busyLabel = labels[action] || "处理中…";
  setNotice(busyLabel);
  renderAll();

  try {
    switch (action) {
      case "open-panel":
        busyLabel = "正在打开面板…";
        renderAll();
        await actionOpenPanel();
        return;
      case "auth-open":
        await actionAuthOpen();
        return;
      case "open-auth-url":
        await actionOpenAuthUrl();
        return;
      case "copy-ip":
        if (status?.ipv4) {
          if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(status.ipv4);
          else throw new Error("剪贴板不可用");
          setNotice("已复制 Tailscale IP");
        }
        return;
      case "copy-adbd": {
        const command = adbdConnectCommand(status);
        if (!command) throw new Error("缺少本机 Tailscale IPv4，无法生成连接命令");
        if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(command);
        else throw new Error("剪贴板不可用");
        setNotice("已复制 ADB 连接命令");
        return;
      }
      case "toggle-usb-debug": {
        const command = status?.adbd?.usbDebugging === true ? "adb-usb-off" : "adb-usb-on";
        const out = await run(COMMANDS[command], 16000);
        setNotice(out.trim());
        await loadStatus(false, true);
        window.setTimeout(() => {
          if (!busy) void loadStatus(false, true);
        }, 2400);
        return;
      }
      case "apply-adb-silent": {
        const command = adbSilentCommand(silentDraft);
        const out = await run(command, 16000);
        setNotice(out.trim());
        await loadStatus(false, true);
        window.setTimeout(() => {
          if (!busy) void loadStatus(false, true);
        }, 3000);
        return;
      }
      case "apply-usb-pref": {
        if (!usbPrefPending) throw new Error("未选择默认 USB 配置");
        const out = await run(usbDefaultCommand(usbPrefPending), 15000);
        setNotice(out.trim());
        await loadStatus(false, true);
        await loadUsbPref(true);
        return;
      }
      case "apply-adb-grant": {
        const out = await run(adbGrantCommand(grantDraft), 16000);
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "adb-revoke":
      case "adb-grant-allow": {
        if (!adbTarget) throw new Error("缺少授权指纹");
        const command = action === "adb-revoke" ? adbRevokeCommand(adbTarget) : adbGrantAllowCommand(adbTarget);
        const out = await run(command, 16000);
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "pair-accept": {
        const command = pairAcceptCommand($("pair-invite-input").value);
        const out = await run(command, 20000);
        setNotice(out.trim());
        $("pair-invite-input").value = "";
        return;
      }
      case "pair-share-open": {
        const out = await run(COMMANDS["pair-share-open"], 12000);
        setNotice(out.trim() || "已打开分享页，请复制邀请链接后关闭窗口");
        return;
      }
      case "pair-share": {
        const command = pairShareCommand($("pair-share-email").value);
        const raw = await run(command, 40000);
        const parsed = parseStructured(raw);
        if (!parsed || typeof parsed.inviteUrl !== "string" || !parsed.inviteUrl) {
          throw new Error((parsed && parsed.message) || raw.trim() || "未返回邀请链接");
        }
        pairInviteUrl = parsed.inviteUrl;
        setNotice(parsed.message || "已生成邀请链接，请复制发给对方");
        return;
      }
      case "pair-invites": {
        const raw = await run(COMMANDS["pair-invites"], 40000);
        const parsed = parseStructured(raw);
        if (!parsed || !Array.isArray(parsed.invites)) {
          throw new Error((parsed && parsed.message) || raw.trim() || "邀请列表解析失败");
        }
        pairInvites = parsed.invites;
        setNotice(`已加载 ${pairInvites.length} 条邀请`);
        return;
      }
      case "pair-revoke": {
        if (!pairTargetId) throw new Error("缺少邀请 ID");
        const out = await run(pairRevokeCommand(pairTargetId), 20000);
        pairInvites = pairInvites.filter((inv) => !(inv && String(inv.id) === pairTargetId));
        setNotice(out.trim());
        return;
      }
      case "pair-token-save": {
        const command = pairTokenCommand($("pair-token-input").value);
        const out = await run(command, 16000);
        $("pair-token-input").value = "";
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "pair-token-clear": {
        const out = await run(pairTokenCommand("clear"), 16000);
        pairInviteUrl = "";
        pairInvites = [];
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "copy-invite": {
        if (!pairInviteUrl) throw new Error("还没有邀请链接，请先生成");
        if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(pairInviteUrl);
        else throw new Error("剪贴板不可用");
        setNotice("已复制邀请链接");
        return;
      }
      case "toggle-adbd": {
        const command = status?.adbd?.enabled === true ? "adbd-off" : "adbd-on";
        const out = await run(COMMANDS[command], 12000);
        setNotice(out.trim());
        await loadStatus(false, true);
        window.setTimeout(() => {
          if (!busy) void loadStatus(false, true);
        }, 2200);
        return;
      }
      case "adbd-port": {
        const command = adbdPortCommand($("adbd-port").value);
        const out = await run(command, 12000);
        setNotice(out.trim());
        await loadStatus(false, true);
        window.setTimeout(() => {
          if (!busy) void loadStatus(false, true);
        }, 2200);
        return;
      }
      case "toggle-auto": {
        const command = status?.auth?.enabled === false ? "auto-auth-on" : "auto-auth-off";
        const out = await run(COMMANDS[command], 10000);
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "lan-apply": {
        const command = `lan-${lanDraft}`;
        if (!COMMANDS[command]) throw new Error("无效的局域网模式");
        const out = await run(COMMANDS[command], 30000);
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "start":
      case "stop":
      case "restart":
      case "enable":
      case "disable":
      case "auth-retry": {
        const out = await run(COMMANDS[action], 40000);
        setNotice(out.trim());
        await loadStatus(false, true);
        return;
      }
      case "engine-check":
      case "engine-prepare":
      case "engine-apply":
      case "engine-reset": {
        const timeout = action === "engine-prepare" ? 200000 : action === "engine-apply" || action === "engine-reset" ? 60000 : 40000;
        const raw = await run(COMMANDS[action], timeout);
        const parsed = parseStructured(raw);
        if (parsed && typeof parsed.current === "string") {
          engine = parsed;
          if (status) status.engine = parsed;
        }
        setNotice(action === "engine-prepare" ? "引擎已下载并校验完成，可以点击“应用并重启”" : "操作完成");
        await loadStatus(false, true);
        return;
      }
      default:
        throw new Error("未知操作");
    }
  } catch (error) {
    setNotice(`${error.message || error}`, true);
  } finally {
    busy = false;
    busyLabel = "";
    usbPrefPending = null;
    adbTarget = "";
    pairTargetId = "";
    silentDraft = status?.adbd?.silent === "privileged" || status?.adbd?.silent === "all" ? status.adbd.silent : "off";
    grantDraft = ["long", "once", "off"].includes(status?.adbd?.grantMode) ? status.adbd.grantMode : "long";
    renderAll();
    schedulePoll();
  }
}

async function loadOutput(kind) {
  if (busy) return;
  busy = true;
  busyLabel = kind === "diagnostics" ? "正在收集诊断…" : "正在读取日志…";
  setNotice(busyLabel);
  renderAll();
  const out = $("diag-output");
  try {
    const raw = await run(kind === "diagnostics" ? COMMANDS.diagnostics : COMMANDS.logs, kind === "diagnostics" ? 30000 : 12000);
    out.hidden = false;
    out.textContent = raw.trim() || "（无内容）";
    setNotice(kind === "diagnostics" ? "详细诊断已生成" : "日志已加载");
  } catch (error) {
    out.hidden = false;
    out.textContent = `加载失败：${error.message || error}`;
    setNotice("加载失败", true);
  } finally {
    busy = false;
    busyLabel = "";
    renderAll();
    schedulePoll();
  }
}

function setDonateOpen(open, leadText) {
  const donateModal = $("donate-modal");
  if (!donateModal) return;
  if (open && typeof leadText === "string") $("donate-lead").textContent = leadText;
  donateModal.hidden = !open;
  document.body.style.overflow = open ? "hidden" : "";
}

function maybePromptDonate() {
  const count = Number(status?.auth?.successCount || 0);
  if (count < DONATE_PROMPT_COUNT) return;
  let shown = null;
  try {
    shown = window.localStorage.getItem(DONATE_PROMPT_KEY);
  } catch (_) {}
  if (shown) return;
  try {
    window.localStorage.setItem(DONATE_PROMPT_KEY, String(count));
  } catch (_) {}
  setDonateOpen(true, `Tailscaled Next 已经帮你自动恢复登录 ${count} 次了。如果它确实帮到了你，欢迎请作者喝杯咖啡，谢谢。`);
}

function bindEvents() {
  $("refresh").addEventListener("click", () => loadStatus(true));
  document.querySelectorAll(".tab").forEach((tab) => {
    tab.addEventListener("click", () => setTab(tab.dataset.tab));
  });
  document.getElementById("app").addEventListener("click", (event) => {
    const target = event.target.closest("button[data-act]");
    if (target && target.dataset.act) {
      const act = target.dataset.act;
      if (act === "adb-revoke" || act === "adb-grant-allow") {
        adbTarget = target.dataset.fp || "";
      }
      if (act === "pair-revoke") {
        pairTargetId = target.dataset.id || "";
      }
      if (act === "copy-ip") {
        if (busy) return;
        busy = true;
        busyLabel = "正在复制…";
        renderAll();
        handleAction("copy-ip").finally(() => { busy = false; busyLabel = ""; renderAll(); });
        return;
      }
      if (act === "copy-peer") {
        const ip = target.dataset.ip || "";
        if (!ip) return;
        void (async () => {
          try {
            if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(ip);
            else throw new Error("剪贴板不可用");
            setNotice(`已复制节点 IP：${ip}`);
          } catch (e) {
            setNotice(`复制失败：${e.message || e}`, true);
          }
        })();
        return;
      }
      void handleAction(act);
      return;
    }
    const lanBtn = event.target.closest("#lan-options button[data-lan]");
    if (lanBtn && !busy) {
      lanDraft = lanBtn.dataset.lan;
      renderSettingsPage();
      return;
    }
    const silentBtn = event.target.closest("#adb-silent-options button[data-silent]");
    if (silentBtn && !busy) {
      const cur = status?.adbd?.silent === "privileged" || status?.adbd?.silent === "all" ? status.adbd.silent : "off";
      const next = silentBtn.dataset.silent;
      if (!["off", "privileged", "all"].includes(next) || next === cur) return;
      silentDraft = next;
      renderAll();
      void handleAction("apply-adb-silent");
      return;
    }
    const grantBtn = event.target.closest("#adb-grant-options button[data-grant]");
    if (grantBtn && !busy) {
      const cur = ["long", "once", "off"].includes(status?.adbd?.grantMode) ? status.adbd.grantMode : "long";
      const next = grantBtn.dataset.grant;
      if (!["long", "once", "off"].includes(next) || next === cur) return;
      grantDraft = next;
      renderAll();
      void handleAction("apply-adb-grant");
      return;
    }
    const prefBtn = event.target.closest("#usb-pref-options button[data-usb-pref]");
    if (prefBtn && !busy) {
      const next = prefBtn.dataset.usbPref;
      const cur = usbPref?.available === true ? usbPref.default : "";
      if (!["none", "mtp", "ptp", "midi", "rndis"].includes(next) || next === cur) return;
      if (usbPref?.available !== true) return;
      usbPrefPending = next;
      renderAll();
      void handleAction("apply-usb-pref");
      return;
    }
  });
  $("lan-apply").addEventListener("click", () => void handleAction("lan-apply"));
  $("auto-auth").addEventListener("click", () => void handleAction("toggle-auto"));
  $("adb-usb").addEventListener("click", () => void handleAction("toggle-usb-debug"));
  $("adbd-keep").addEventListener("click", () => void handleAction("toggle-adbd"));
  $("adbd-port-apply").addEventListener("click", () => void handleAction("adbd-port"));
  $("pair-invite-input").addEventListener("input", () => renderPairSection(status?.adbd || {}));
  document.querySelectorAll("#pair-role button[data-pair-role]").forEach((btn) => {
    btn.addEventListener("click", () => {
      pairRole = btn.dataset.pairRole === "accept" ? "accept" : "share";
      try { localStorage.setItem("tsnext.pairRole", pairRole); } catch (_) {}
      applyPairRole();
    });
  });
  $("load-diag").addEventListener("click", () => void loadOutput("diagnostics"));
  $("load-logs").addEventListener("click", () => void loadOutput("logs"));
  $("about-card")?.addEventListener("click", (event) => {
    const item = event.target.closest("button.about-item[data-url]");
    if (!item) return;
    const url = item.dataset.url || "";
    if (!url.startsWith("https://github.com/Analytical-CN/Tailscaled-Next")) return;
    let opened = null;
    try { opened = window.open(url, "_blank", "noopener"); } catch (_) {}
    if (!opened) {
      if (navigator.clipboard?.writeText) {
        navigator.clipboard.writeText(url).then(() => setNotice("链接已复制：" + url)).catch(() => setNotice(url));
      } else {
        setNotice(url);
      }
    }
  });
  // 支持开发入口与弹层（含自动恢复满 5 次的自动弹出）
  document.addEventListener("click", (event) => {
    const trigger = event.target.closest("[data-donate]");
    if (trigger) {
      if (trigger.dataset.donate === "open") setDonateOpen(true, DONATE_DEFAULT_LEAD);
      else setDonateOpen(false);
      return;
    }
    const donateModal = $("donate-modal");
    if (donateModal && !donateModal.hidden && event.target === donateModal) setDonateOpen(false);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    const donateModal = $("donate-modal");
    if (donateModal && !donateModal.hidden) setDonateOpen(false);
  });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      if (!busy) void loadStatus(false, true);
      startPolling();
    } else {
      stopPolling();
    }
  });
}

function pollDelayMs() {
  // Healthy states poll slowly to keep idle WebUI overhead low; anything
  // else (starting / needs-login / degraded / network issue) refreshes fast
  // so a restart or reconnect shows up within ~2s instead of ~6s.
  if (!status) return POLL_FAST_MS;
  return status.verdict === "ok" || status.verdict === "stopped" || status.verdict === "disabled"
    ? POLL_IDLE_MS
    : POLL_FAST_MS;
}

function schedulePoll(delay = pollDelayMs()) {
  stopPolling();
  if (document.visibilityState !== "visible" || document.hidden) return;
  refreshTimer = window.setTimeout(() => {
    refreshTimer = null;
    if (document.visibilityState === "visible" && !document.hidden && !busy) {
      void loadStatus(false, true);
    } else {
      schedulePoll();
    }
  }, delay);
}

function startPolling() {
  schedulePoll();
}

function stopPolling() {
  if (refreshTimer !== null) {
    window.clearTimeout(refreshTimer);
    refreshTimer = null;
  }
}

function boot() {
  bindEvents();
  try {
    if (localStorage.getItem("tsnext.pairRole") === "accept") pairRole = "accept";
  } catch (_) {}
  const snapshot = loadSnapshot();
  if (snapshot) {
    status = snapshot;
    engine = snapshot.engine || null;
    lanDraft = snapshot.lanMode || "auto";
    silentDraft = snapshot.adbd?.silent === "privileged" || snapshot.adbd?.silent === "all" ? snapshot.adbd.silent : "off";
    renderAll();
  } else {
    renderAll();
  }
  maybePromptDonate();
  void loadStatus(false, true);
  startPolling();
}

boot();
