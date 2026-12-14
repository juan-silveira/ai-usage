const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { getCurrentWindow } = window.__TAURI__.window;

let usage = [];
let sessions = [];
let levels = { session: [80, 95], weekly: [80, 95] };
let sessionsMode = "summary";
let visible = ["claude", "codex"];
let providerSettings = {};
const shown = (list) => list.filter((x) => visible.includes(x.provider));

function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}

function severity(pct, key) {
  const l = key === "session" ? levels.session : levels.weekly;
  if (pct >= 100) return "danger";
  return l.length && pct >= l[0] ? "warn" : "";
}

function left(iso) {
  if (!iso) return "";
  const secs = Math.max(0, (new Date(iso) - Date.now()) / 1000);
  if (secs < 3600) return `${Math.floor(secs / 60)}min`;
  if (secs < 86400) return `${Math.floor(secs / 3600)}h${String(Math.floor((secs % 3600) / 60)).padStart(2, "0")}`;
  return `${Math.floor(secs / 86400)}d${Math.floor((secs % 86400) / 3600)}h`;
}

function shortLabel(w) {
  if (w.key === "session") return t("short.session");
  // Scoped windows ("Weekly · Opus", "Monthly · Chat"): the scope, short.
  if (w.key !== "weekly") return w.label.split("·").pop().trim().slice(0, 4);
  if (w.days == null || w.days === 7) return t("short.weekly");
  if (w.days >= 28 && w.days <= 31) return t("short.monthly");
  return t("short.days", { n: w.days });
}

function line(provider, w) {
  const k = shortLabel(w);
  const pct = displayPercent(provider, w.used_percent);
  const hint = providerGroup(provider) === "codex" ? ` title="${escapeHtml(codexPercentText(pct))}"` : "";
  return `<div class="line"${hint}>
    <span class="k">${escapeHtml(k)}</span>
    <span class="bar"><span class="fill ${severity(w.used_percent, w.key)}" style="display:block;width:${pct}%"></span></span>
    <span class="pct${pct === 0 && w.used_percent >= 100 ? " danger" : ""}">${pct.toFixed(0)}%</span>
    <span class="when">${left(w.resets_at)}</span>
  </div>`;
}

function render() {
  const ok = shown(usage).filter((p) => p.status === "ok" && p.windows.length);
  const counts = new Map();
  for (const p of ok) {
    const group = providerGroup(p.provider);
    counts.set(group, (counts.get(group) ?? 0) + 1);
  }
  document.getElementById("rows").innerHTML = ok.length
    ? ok
        .map((p) => {
          // Session and weekly only: per-model weekly caps would crowd it.
          const main = p.windows.filter((w) => w.key === "session" || w.key === "weekly");
          const windows = main.length ? main : p.windows.slice(0, 2);
          const icon = providerIcon(p.provider);
          const group = providerGroup(p.provider);
          const number = p.provider !== group || counts.get(group) > 1 ? profileNumber(p.provider) : "";
          const name = providerSettings[p.provider]?.name?.trim();
          const identity = name
            ? `<span class="provider-name" title="${escapeHtml(p.display_name)}">${escapeHtml(name)}</span>`
            : `<span class="identity" title="${escapeHtml(p.display_name)}">
            <img src="${icon}" alt="${escapeHtml(p.display_name)}" />${number ? `<span aria-hidden="true">${escapeHtml(number)}</span>` : ""}
          </span>`;
          return `<div class="row">${identity}<div>${windows.map((w) => line(p.provider, w)).join("")}</div></div>`;
        })
        .join("")
    : `<div class="empty">${escapeHtml(t("widget.no_data"))}</div>`;

  document.getElementById("sessions").innerHTML =
    sessionsMode === "hidden" ? "" : sessionsMode === "list" ? sessionList() : sessionSummary();
  fit();
}

function sessionSummary() {
  const list = shown(sessions);
  const waiting = list.filter((s) => s.state === "needs_input").length;
  const working = list.filter((s) => s.state === "working").length;
  const done = list.filter((s) => s.state === "done").length;
  const parts = [];
  if (waiting) parts.push(`<span class="waiting">⚠ ${escapeHtml(t("tabs.waiting", { n: waiting }))}</span>`);
  if (working) parts.push(`<span>● ${escapeHtml(t("widget.working", { n: working }))}</span>`);
  if (done) parts.push(`<span>✓ ${escapeHtml(t("widget.done", { n: done }))}</span>`);
  return parts.join("");
}

const MARK = { needs_input: "⚠", working: "●", done: "✓", idle: "○" };
const MAX_LISTED = 6;

function ago(iso) {
  const secs = Math.max(0, Math.round((Date.now() - new Date(iso)) / 1000));
  if (secs < 60) return `${secs}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}min`;
  return `${Math.floor(secs / 3600)}h${String(Math.floor((secs % 3600) / 60)).padStart(2, "0")}`;
}

// Sessions arrive sorted most urgent first.
function sessionList() {
  const list = shown(sessions);
  const rows = list.slice(0, MAX_LISTED).map((s) => {
    const mark = MARK[s.state] ?? "·";
    const label = escapeHtml(t(`session.state.${s.state}`));
    const since = s.state === "working" && s.turn_started_at ? s.turn_started_at : s.updated_at;
    const icon = `<img src="${providerIcon(s.provider)}" alt="${escapeHtml(profileName(s.provider))}" />`;
    const name = escapeHtml(s.project || s.title || "");
    const title = s.project && s.title && s.project !== s.title
      ? `<span class="session-title"> · ${escapeHtml(s.title)}</span>`
      : "";
    return `<div class="session ${s.state}">
      <span class="mark">${mark}</span>${icon}
      <span class="proj">${name}${title}</span>
      <span class="st">${label}</span>
      <span class="when">${ago(since)}</span>
    </div>`;
  });
  const more = list.length - MAX_LISTED;
  if (more > 0) rows.push(`<div class="more">${escapeHtml(t("widget.more", { n: more }))}</div>`);
  return rows.join("");
}

// Shrink-wrap the native window around the content.
function fit() {
  requestAnimationFrame(() => {
    const r = document.getElementById("widget").getBoundingClientRect();
    invoke("widget_fit", { width: Math.ceil(r.width) + 2, height: Math.ceil(r.height) + 2 });
  });
}

function applySettings(s) {
  codexRemaining = s.codex_remaining ?? true;
  providerSettings = s.providers ?? {};
  levels = { session: s.alert_session, weekly: s.alert_weekly };
  sessionsMode = s.widget.sessions;
  visible = s.widget.providers ?? visible;
  document.getElementById("sessions").classList.toggle("list", sessionsMode === "list");
  const root = document.documentElement;
  root.style.setProperty("--bg-alpha", s.widget.opacity);
  const custom = s.widget.color && /^#[0-9a-f]{6}$/i.test(s.widget.color) ? s.widget.color : null;
  if (custom) {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(custom.slice(i, i + 2), 16));
    root.style.setProperty("--bg-rgb", `${r} ${g} ${b}`);
    // Text follows the colour's brightness (relative luminance), not the theme.
    const lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
    root.dataset.theme = lum > 0.55 ? "light" : "dark";
  } else {
    root.style.removeProperty("--bg-rgb");
    if (s.theme === "system") delete root.dataset.theme;
    else root.dataset.theme = s.theme;
  }
  render();
}

// Native move events save the position automatically after dragging settles.
document.addEventListener("mousedown", (e) => {
  if (e.button === 0 && e.detail === 1 && e.target.closest("#widget")) {
    e.preventDefault();
    getCurrentWindow().startDragging().catch(console.error);
  }
});

listen("usage-updated", (e) => {
  usage = e.payload;
  render();
});
listen("sessions-updated", (e) => {
  sessions = e.payload;
  render();
});
listen("settings-updated", (e) => applySettings(e.payload));

// Often enough for the per-session elapsed times in list mode.
setInterval(render, 5_000);

Promise.all([invoke("get_usage"), invoke("get_sessions"), invoke("get_settings")]).then(([u, s, settings]) => {
  usage = u;
  sessions = s;
  applySettings(settings);
});
