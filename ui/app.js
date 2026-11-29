// SaveBridge window. Plain DOM, no framework. Every piece of text that comes
// from disk goes in through textContent, never as HTML.
import { t, tn, setLang, lang, fmtName, fmtDesc, errText, checkLabel, LANGS } from "./i18n.js";

/* ───────────────────────────── session & API */

const token = (() => {
  const fromHash = new URLSearchParams(location.hash.slice(1)).get("t");
  try {
    if (fromHash) sessionStorage.setItem("sb-token", fromHash);
    return fromHash || sessionStorage.getItem("sb-token") || "";
  } catch {
    return fromHash || "";
  }
})();

class ApiError extends Error {
  constructor(body, status) {
    super(body?.message || `HTTP ${status}`);
    this.body = body || {};
    this.status = status;
  }
}

async function api(path, body, method) {
  const m = method || (body === undefined ? "GET" : "POST");
  const res = await fetch(path, {
    method: m,
    headers: { "X-SaveBridge-Token": token, ...(body !== undefined ? { "Content-Type": "application/json" } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = { message: text };
  }
  if (!res.ok) throw new ApiError(data, res.status);
  return data;
}

/* ───────────────────────────── DOM helpers */

function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k === "class") el.className = v;
      else if (k === "text") el.textContent = v;
      else if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v);
      else if (k === "style" && typeof v === "object") Object.assign(el.style, v);
      else if (k === "value" && (tag === "input" || tag === "textarea" || tag === "select")) el.value = v;
      else if (v === true) el.setAttribute(k, "");
      else el.setAttribute(k, String(v));
    }
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid === null || kid === undefined || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return el;
}
const $ = (sel, root = document) => root.querySelector(sel);
// append / replace children, skipping null, undefined and false (native append would print "null")
const nn = (kids) => kids.flat(Infinity).filter((k) => k !== null && k !== undefined && k !== false);
function add(el, ...kids) {
  el.append(...nn(kids));
  return el;
}
function fill(el, ...kids) {
  el.replaceChildren(...nn(kids));
  return el;
}
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

/* ───────────────────────────── icons (24px grid, drawn for SaveBridge) */

const SVGNS = "http://www.w3.org/2000/svg";
const ICONS = {
  library: [["path", { d: "M4 7.5 12 3.5l8 4-8 4z" }], ["path", { d: "m4 12 8 4 8-4" }], ["path", { d: "m4 16.5 8 4 8-4" }]],
  expert: [["polyline", { points: "8 7 3 12 8 17" }], ["polyline", { points: "16 7 21 12 16 17" }], ["line", { x1: 14, y1: 4.5, x2: 10, y2: 19.5 }]],
  backups: [["path", { d: "M3.5 12a8.5 8.5 0 1 0 2.6-6.1" }], ["polyline", { points: "3.5 4 3.5 8.5 8 8.5" }], ["polyline", { points: "12 7.5 12 12 15 14" }]],
  keys: [["circle", { cx: 8, cy: 15, r: 4.2 }], ["path", { d: "M11 12 19.5 3.5" }], ["path", { d: "m16.5 6.5 2.8 2.8" }], ["path", { d: "m14 9 2 2" }]],
  settings: [["path", { d: "M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1" }], ["circle", { cx: 15, cy: 7, r: 2 }], ["circle", { cx: 9, cy: 12, r: 2 }], ["circle", { cx: 17, cy: 17, r: 2 }]],
  search: [["circle", { cx: 11, cy: 11, r: 6.5 }], ["path", { d: "m16 16 4.5 4.5" }]],
  filter: [["path", { d: "M4 5.5h16l-6.2 7.2v5.6L10.2 20v-7.3z" }]],
  sort: [["path", { d: "M7 4v15.5M3.5 16 7 19.5 10.5 16" }], ["path", { d: "M17 20V4.5M13.5 8 17 4.5 20.5 8" }]],
  more: [["circle", { cx: 5.5, cy: 12, r: 1.4, fill: "currentColor", stroke: "none" }], ["circle", { cx: 12, cy: 12, r: 1.4, fill: "currentColor", stroke: "none" }], ["circle", { cx: 18.5, cy: 12, r: 1.4, fill: "currentColor", stroke: "none" }]],
  plus: [["path", { d: "M12 5v14M5 12h14" }]],
  folder: [["path", { d: "M3.5 7.5a2 2 0 0 1 2-2h3.7l2 2h7.3a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" }]],
  refresh: [["path", { d: "M19.5 11.5a7.5 7.5 0 1 0-2.2 5.3" }], ["polyline", { points: "19.5 5 19.5 11.5 13 11.5" }]],
  eye: [["path", { d: "M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z" }], ["circle", { cx: 12, cy: 12, r: 2.8 }]],
  check: [["polyline", { points: "5 12.5 9.8 17 19 7.5" }]],
  x: [["path", { d: "M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5" }]],
  chevron: [["polyline", { points: "9 5.5 15.5 12 9 18.5" }]],
  back: [["polyline", { points: "15 5.5 8.5 12 15 18.5" }]],
  arrow: [["path", { d: "M4.5 12h15M13.5 6l6 6-6 6" }]],
  convert: [["path", { d: "M4 8.5h14.5M15 5l3.5 3.5L15 12" }], ["path", { d: "M20 15.5H5.5M9 12l-3.5 3.5L9 19" }]],
  terminal: [["rect", { x: 3, y: 4.5, width: 18, height: 15, rx: 2.5 }], ["polyline", { points: "7 9.5 10 12 7 14.5" }], ["path", { d: "M12.5 15h4.5" }]],
  archive: [["rect", { x: 3, y: 4, width: 18, height: 4.5, rx: 1.2 }], ["path", { d: "M5 8.5V18a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 18V8.5" }], ["path", { d: "M10 12.5h4" }]],
  warning: [["path", { d: "M12 4 21 19.5H3z" }], ["path", { d: "M12 10v4" }], ["circle", { cx: 12, cy: 16.8, r: .9, fill: "currentColor", stroke: "none" }]],
  error: [["circle", { cx: 12, cy: 12, r: 8.5 }], ["path", { d: "m9 9 6 6M15 9l-6 6" }]],
  info: [["circle", { cx: 12, cy: 12, r: 8.5 }], ["path", { d: "M12 11v5.5" }], ["circle", { cx: 12, cy: 7.8, r: .9, fill: "currentColor", stroke: "none" }]],
  copy: [["rect", { x: 8.5, y: 8.5, width: 11.5, height: 11.5, rx: 2 }], ["path", { d: "M15.5 8.5V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v7.5a2 2 0 0 0 2 2h2.5" }]],
  reveal: [["path", { d: "M14 4h6v6M20 4l-8.5 8.5" }], ["path", { d: "M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10" }]],
  play: [["path", { d: "M7.5 5.5v13l11-6.5z" }]],
  file: [["path", { d: "M6.5 3.5h7.5l4 4v13h-11.5z" }], ["path", { d: "M14 3.5v4h4" }]],
  drive: [["rect", { x: 3, y: 12.5, width: 18, height: 7, rx: 2 }], ["path", { d: "M5.5 12.5 8 5h8l2.5 7.5" }], ["circle", { cx: 16.5, cy: 16, r: .9, fill: "currentColor", stroke: "none" }]],
  shield: [["path", { d: "M12 3.5 19.5 6v5.5c0 4.6-3.2 7.6-7.5 9-4.3-1.4-7.5-4.4-7.5-9V6z" }], ["polyline", { points: "9 12 11.2 14.2 15.2 10" }]],
  list: [["path", { d: "M9 6.5h11M9 12h11M9 17.5h11" }], ["circle", { cx: 4.8, cy: 6.5, r: 1, fill: "currentColor", stroke: "none" }], ["circle", { cx: 4.8, cy: 12, r: 1, fill: "currentColor", stroke: "none" }], ["circle", { cx: 4.8, cy: 17.5, r: 1, fill: "currentColor", stroke: "none" }]],
  upload: [["path", { d: "M12 15.5V4M7 8.5 12 3.5l5 5" }], ["path", { d: "M4 15v3.5A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5V15" }]],
  hex: [["path", { d: "M7 3.5 3 12l4 8.5h10l4-8.5-4-8.5z" }], ["path", { d: "M9.5 9.5v5M14.5 9.5v5M9.5 12h5" }]],
  // platforms: a tall console, a box console, a monitor, a file, an archive
  ps: [["path", { d: "M8.6 2.8h6.8l1.6 15.4H7z" }], ["path", { d: "M12 5.4v10" }], ["path", { d: "M6 21.2h12" }]],
  xbox: [["rect", { x: 5.5, y: 3, width: 13, height: 18, rx: 2.2 }], ["circle", { cx: 12, cy: 7.6, r: 2.1 }], ["path", { d: "M9 17.2h2.2" }]],
  pc: [["rect", { x: 3, y: 4, width: 18, height: 12.5, rx: 2 }], ["path", { d: "M8.5 20.5h7M12 16.5v4" }]],
  logo: [["path", { d: "M3.5 16.5C7 8.5 17 8.5 20.5 16.5" }], ["path", { d: "M2.5 16.5h19" }], ["path", { d: "M8 16.5v-3.6M12 16.5v-5.2M16 16.5v-3.6", opacity: ".55" }]],
};

function icon(name, size) {
  const svg = document.createElementNS(SVGNS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", name === "logo" ? "2.1" : "1.7");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  if (size) {
    svg.setAttribute("width", size);
    svg.setAttribute("height", size);
  }
  for (const [tag, attrs] of ICONS[name] || []) {
    const el = document.createElementNS(SVGNS, tag);
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
    svg.append(el);
  }
  return svg;
}

/* ───────────────────────────── formatting */

function bytes(n) {
  if (n == null) return "";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024;
    i++;
  }
  return i === 0 ? `${n} B` : `${v.toFixed(v < 10 ? 1 : 0)} ${u[i]}`;
}
const loc = () => ({ es: "es-ES", hu: "hu-HU" })[lang()];
function when(unix) {
  if (!unix) return "";
  return new Date(unix * 1000).toLocaleString(loc(), { dateStyle: "medium", timeStyle: "short" });
}
function shortWhen(unix) {
  if (!unix) return "";
  const d = new Date(unix * 1000);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString(loc(), { timeStyle: "short" });
  return d.toLocaleDateString(loc(), d.getFullYear() === now.getFullYear() ? { month: "short", day: "numeric" } : { dateStyle: "medium" });
}
function baseName(p) {
  return String(p).replace(/[\\/]+$/, "").split(/[\\/]/).pop() || String(p);
}
const sep = () => (S.info?.os === "windows" ? "\\" : "/");
function join(...parts) {
  const s = sep();
  return parts.filter(Boolean).map((p, i) => (i === 0 ? String(p).replace(/[\\/]+$/, "") : String(p).replace(/^[\\/]+|[\\/]+$/g, ""))).join(s);
}
/** Starts a message from the core as a sentence ("the key ..." becomes "The key ..."), leaving names like sce_sys/... alone. */
function sentence(text) {
  const s = String(text ?? "");
  return /^[a-z]+[ ,:]/.test(s) ? s[0].toUpperCase() + s.slice(1) : s;
}
const hex8 = (n) => `0x${n.toString(16).toUpperCase().padStart(8, "0")}`;

/* ───────────────────────────── state */

const S = {
  info: null,
  settings: null,
  keys: null,
  page: "library",
  items: [],
  known: new Set(),
  selected: [],
  details: new Map(),
  query: "",
  scanning: false,
  lastScan: null,
  lastCli: "",
  busy: null,
  xp: { key: null, file: null, offset: 0, sel: null, tab: "hex", page: null, filter: "" },
};
const itemKey = (it) => `${it.format}|${it.root}`;
const itemByKey = (k) => S.items.find((i) => itemKey(i) === k);
const KEY_CODES = ["MISSING_CRYPTO_VAULT", "KEYS_MISSING"];

/** The window's layout, kept in settings.json (the address changes each run, so browser storage wouldn't last). */
function prefs() {
  if (!S.settings.ui || typeof S.settings.ui !== "object") S.settings.ui = {};
  return S.settings.ui;
}
let prefsTimer = null;
function savePrefs() {
  clearTimeout(prefsTimer);
  prefsTimer = setTimeout(() => api("/api/settings", S.settings).catch(() => {}), 600);
}

/* platforms */
const FAMILY = { "ps5-folder": "ps", "ps5-pfs": "ps", wgs: "xbox", scarlett: "pc", "leonida-d3d12": "pc", xcl: "pc", gta6rt: "pc", anyps5: "pc", loose: "files", sbif: "files" };
const family = (it) => FAMILY[it.format] || "files";
const FAMILIES = [["ps", "fam_ps"], ["xbox", "fam_xbox"], ["pc", "fam_pc"], ["files", "fam_files"]];
function platformIcon(format) {
  return { ps: "ps", xbox: "xbox", pc: "pc" }[FAMILY[format]] || (format === "sbif" ? "archive" : "file");
}
function sq(format, cls) {
  return h("div", { class: `sq${cls ? " " + cls : ""}`, "aria-hidden": "true" }, icon(platformIcon(format)));
}

/** What to call a save: its game or title, else (when it couldn't be read) its folder. */
function itemTitle(it) {
  return it.summary?.title || (it.summary ? it.label : baseName(it.root));
}

/** Ready / Warning / Error, from the checks; "Checking" while they run. */
function statusOf(key) {
  const d = S.details.get(key);
  if (!d || d.loading) return { cls: "busy", label: t("st_checking"), rank: 3 };
  const data = d.data;
  if (!data || !data.ok) return { cls: "error", label: t("st_error"), rank: 0 };
  const lvl = data.report?.level;
  if (lvl === "green") return { cls: "ready", label: t("st_ready"), rank: 2 };
  if (lvl === "yellow") return { cls: "warn", label: t("st_warning"), rank: 1 };
  return { cls: "error", label: t("st_error"), rank: 0 };
}
function statusPill(key, small) {
  const st = statusOf(key);
  return h("span", { class: `pill ${st.cls}${small ? " small" : ""}` }, st.label);
}

/** The library row's second line: layout, saves, when; or why it can't be read. */
/** The Proton, Wine or CrossOver prefix a save was found in ("Proton: Driftwood Odyssey"). */
const prefixOf = (it) => /\(((?:Proton|Wine|Lutris|Heroic|Bottles|CrossOver|Whisky): [^)]*)\)$/.exec(it.origin || "")?.[1] || null;

function rowSub(it) {
  const s = it.summary;
  if (s) return [fmtName(it.format), prefixOf(it), s.slots != null ? tn("n_saves", s.slots) : null, shortWhen(s.modified)].filter(Boolean).join(", ");
  const code = S.details.get(itemKey(it))?.data?.error?.error;
  const why = code === "PFS_DECRYPT_FAILED" ? t("key_wrong_short")
    : KEY_CODES.includes(code) || (!code && /key/i.test(it.label)) ? t("key_needed_short")
    : code ? t("cannot_read_short") : null;
  return [fmtName(it.format), why].filter(Boolean).join(", ");
}

/* ───────────────────────────── tooltips */

const tip = h("div", { class: "tip", role: "tooltip", "aria-hidden": "true" });
let tipTimer = null;
let tipFor = null;
function showTip(el) {
  const name = el.getAttribute("data-tip");
  if (!name) return;
  fill(tip, h("b", null, name, el.getAttribute("data-kbd") ? h("kbd", null, el.getAttribute("data-kbd")) : null), el.getAttribute("data-tip-sub") ? h("small", null, el.getAttribute("data-tip-sub")) : null);
  if (!tip.isConnected) document.body.append(tip);
  const r = el.getBoundingClientRect();
  const tr = tip.getBoundingClientRect();
  let x = clamp(r.left + r.width / 2 - tr.width / 2, 8, innerWidth - tr.width - 8);
  let y = r.bottom + 8;
  if (y + tr.height > innerHeight - 8) y = r.top - tr.height - 8;
  tip.style.left = `${x}px`;
  tip.style.top = `${y}px`;
  tip.classList.add("show");
}
function hideTip() {
  clearTimeout(tipTimer);
  tipFor = null;
  tip.classList.remove("show");
}
document.addEventListener("mouseover", (e) => {
  const el = e.target.closest?.("[data-tip]");
  if (el === tipFor) return;
  hideTip();
  if (!el) return;
  tipFor = el;
  tipTimer = setTimeout(() => showTip(el), 380);
});
document.addEventListener("focusin", (e) => {
  const el = e.target.closest?.("[data-tip]");
  hideTip();
  if (el && el.matches(":focus-visible")) {
    tipFor = el;
    tipTimer = setTimeout(() => showTip(el), 200);
  }
});
for (const ev of ["mousedown", "keydown", "scroll", "blur"]) addEventListener(ev, hideTip, true);

/* ───────────────────────────── toasts, status line */

function toast(msg, opts = {}) {
  const box = $("#toasts");
  if (!box) return;
  const el = h("div", { class: "toast" + (opts.bad ? " bad" : ""), role: opts.bad ? "alert" : "status" }, h("span", null, msg),
    opts.action ? h("button", { class: "b small", type: "button", onclick: () => { opts.action.run(); el.remove(); } }, opts.action.label) : null);
  add(box, el);
  setTimeout(() => el.remove(), opts.ms || 6000);
}
function errToast(e) {
  const b = e?.body || {};
  const [msg] = errText(b.error, b.message || e?.message, b.suggestion);
  toast(sentence(msg || t("failed_load", { msg: e?.message || "" })), { bad: true, ms: 9000 });
}

let statusMsg = null;
let statusTimer = null;
function setStatus(msg, kind) {
  statusMsg = msg ? { msg, kind } : null;
  clearTimeout(statusTimer);
  if (msg) statusTimer = setTimeout(() => setStatus(null), 15000);
  renderStatus();
}
function renderStatus() {
  const el = $("#status");
  if (!el) return;
  el.className = "status" + (S.busy || S.scanning ? " live" : "") + (statusMsg?.kind === "err" ? " err" : "");
  const n = S.items.length;
  const msg = statusMsg?.msg || (S.scanning ? t("scanning") : S.busy || (S.lastScan ? t("last_scan", { time: S.lastScan.toLocaleTimeString(loc(), { timeStyle: "short" }) }) : ""));
  const k = keyCount();
  fill(el,
    h("span", { class: "st-dot" }),
    h("span", { class: "st-msg" }, msg),
    h("span", { class: "st-ctx" },
      h("span", null, tn("n_saves", n)),
      h("span", null, k ? tn("keys_some", k) : t("keys_none")),
      h("span", null, `SaveBridge ${S.info?.version || ""}`)));
}

function keyCount() {
  if (!S.keys) return 0;
  return (S.keys.keys || []).filter((k) => k.loaded).length + (S.keys.vaults || []).length + (S.keys.passcode_loaded ? 1 : 0);
}

/* ───────────────────────────── popovers, menus, palette */

let popEl = null;
function closePop() {
  if (!popEl) return;
  const back = popEl._anchor;
  popEl.remove();
  popEl = null;
  document.removeEventListener("mousedown", outsidePop, true);
  if (back && document.activeElement === document.body) back.focus?.();
}
function outsidePop(e) {
  if (popEl && !popEl.contains(e.target) && !popEl._anchor?.contains(e.target)) closePop();
}
/** A popover under `anchor` (or at a point), kept on screen. `build(pop)` fills it. */
function openPop(anchor, build, at) {
  const reopen = popEl && popEl._anchor === anchor && !at;
  closePop();
  if (reopen) return null;
  const pop = h("div", { class: "pop", role: "menu" });
  pop._anchor = anchor;
  build(pop);
  document.body.append(pop);
  const b = anchor.getBoundingClientRect();
  const r = pop.getBoundingClientRect();
  const x = at ? at.x : b.right - r.width;
  const y = at ? at.y : b.bottom + 6;
  pop.style.left = `${clamp(x, 8, innerWidth - r.width - 8)}px`;
  pop.style.top = `${y + r.height > innerHeight - 8 ? Math.max(8, (at ? at.y : b.top) - r.height - 6) : y}px`;
  popEl = pop;
  setTimeout(() => document.addEventListener("mousedown", outsidePop, true), 0);
  pop.addEventListener("keydown", (e) => {
    const opts = [...pop.querySelectorAll(".opt")];
    const i = opts.indexOf(document.activeElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      opts[(i + (e.key === "ArrowDown" ? 1 : opts.length - 1)) % opts.length]?.focus();
      e.preventDefault();
    }
  });
  (pop.querySelector(".opt") || pop.querySelector("button, input"))?.focus();
  return pop;
}
function opt(label, run, extra = {}) {
  return h("button", {
    class: "opt" + (extra.danger ? " danger" : ""), type: "button", role: extra.check != null ? (extra.radio ? "menuitemradio" : "menuitemcheckbox") : "menuitem",
    "aria-checked": extra.check != null ? String(!!extra.check) : null,
    onclick: (e) => { if (!extra.keep) closePop(); run(e.currentTarget); },
  },
  extra.check != null ? h("span", { class: "box" + (extra.radio ? " radio" : "") }) : extra.icon ? icon(extra.icon) : null,
  h("span", { class: "k" }, label, extra.sub ? h("small", null, extra.sub) : null),
  extra.kbd ? h("kbd", null, extra.kbd) : null);
}
function menu(anchor, entries, at) {
  return openPop(anchor, (pop) => add(pop, entries.map((e) => (e === "-" ? h("hr") : opt(e[0], e[1], e[2] || {})))), at);
}

/* command palette */
let palEl = null;
function closePalette() {
  palEl?.remove();
  palEl = null;
}
function paletteActions() {
  const sel = S.selected.map(itemByKey).filter(Boolean);
  const one = sel.length === 1 ? sel[0] : null;
  const acts = [
    { label: t("go_library"), icon: "library", grp: t("grp_go"), kbd: "Ctrl 1", run: () => go("library") },
    { label: t("go_expert"), icon: "expert", grp: t("grp_go"), kbd: "Ctrl 2", run: () => go("expert") },
    { label: t("go_backups"), icon: "backups", grp: t("grp_go"), kbd: "Ctrl 3", run: () => go("backups") },
    { label: t("add_folder"), icon: "folder", grp: t("grp_saves"), kbd: "Ctrl O", run: () => chooseFolder(t("add_folder"), (p) => addFolder(p)) },
    { label: t("rescan"), icon: "refresh", grp: t("grp_saves"), kbd: "F5", run: () => scan() },
    { label: t("watch_folder"), icon: "eye", grp: t("grp_saves"), run: () => watchFolder() },
    sel.length ? { label: sel.length > 1 ? t("convert_n", { n: sel.length }) : t("convert"), icon: "convert", grp: t("grp_selected"), kbd: "Ctrl Enter", run: () => openWizard() } : null,
    one ? { label: t("verify_again"), icon: "refresh", grp: t("grp_selected"), run: () => loadDetails(one, true) } : null,
    one ? { label: t("open_in_expert"), icon: "hex", grp: t("grp_selected"), run: () => openExpert(itemKey(one)) } : null,
    one?.summary ? { label: t("export_sbif"), icon: "archive", grp: t("grp_selected"), run: () => openExpert(itemKey(one), "sbif") } : null,
    one ? { label: t("reveal"), icon: "reveal", grp: t("grp_selected"), run: () => reveal(one.root) } : null,
    { label: t("keys"), icon: "keys", grp: t("grp_app"), run: () => openKeys() },
    { label: t("settings"), icon: "settings", grp: t("grp_app"), run: () => openSettings() },
    { label: t("switch_theme"), icon: "settings", grp: t("grp_app"), run: () => saveSettings({ theme: (S.settings.theme === "light" ? "dark" : "light") }) },
    ...LANGS.filter(([code]) => code !== lang()).map(([code, name]) => ({ label: t("lang_to", { name }), icon: "settings", grp: t("grp_app"), run: () => saveSettings({ language: code }) })),
    { label: t("selftest_run"), icon: "shield", grp: t("grp_app"), run: () => openExpert(S.xp.key, "selftest") },
  ].filter(Boolean);
  for (const it of S.items) acts.push({ label: itemTitle(it), sub: fmtName(it.format), icon: platformIcon(it.format), grp: t("grp_open"), run: () => { go("library"); select([itemKey(it)]); } });
  return acts;
}
function openPalette() {
  if (palEl) return closePalette();
  closePop();
  const input = h("input", { placeholder: t("palette_hint"), "aria-label": t("palette_hint"), autocomplete: "off", spellcheck: "false" });
  const list = h("div", { class: "pal-list", role: "listbox", "aria-label": t("palette") });
  let sel = 0;
  let shown = [];
  const draw = () => {
    const q = input.value.trim().toLowerCase();
    const all = paletteActions();
    shown = (q ? all.filter((a) => `${a.label} ${a.sub || ""} ${a.grp}`.toLowerCase().includes(q)) : all.filter((a) => a.grp !== t("grp_open"))).slice(0, 40);
    sel = clamp(sel, 0, Math.max(0, shown.length - 1));
    if (!shown.length) return fill(list, h("div", { class: "pal-empty" }, t("palette_none")));
    fill(list, shown.map((a, i) => {
      const nm = h("span", { class: "nm" });
      const ix = q ? a.label.toLowerCase().indexOf(q) : -1;
      if (ix >= 0) add(nm, a.label.slice(0, ix), h("mark", null, a.label.slice(ix, ix + q.length)), a.label.slice(ix + q.length));
      else add(nm, a.label);
      return h("div", { class: "pi" + (i === sel ? " sel" : ""), role: "option", "aria-selected": String(i === sel), onmousemove: () => { if (sel !== i) { sel = i; draw(); } }, onclick: () => runAt(i) },
        icon(a.icon), nm, a.sub ? h("span", { class: "grp" }, a.sub) : h("span", { class: "grp" }, a.grp), a.kbd ? h("kbd", null, a.kbd) : null);
    }));
    list.querySelector(".pi.sel")?.scrollIntoView({ block: "nearest" });
  };
  const runAt = (i) => {
    const a = shown[i];
    closePalette();
    a?.run();
  };
  input.addEventListener("input", () => { sel = 0; draw(); });
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") { sel = Math.min(shown.length - 1, sel + 1); draw(); e.preventDefault(); }
    else if (e.key === "ArrowUp") { sel = Math.max(0, sel - 1); draw(); e.preventDefault(); }
    else if (e.key === "Enter") { runAt(sel); e.preventDefault(); }
  });
  palEl = h("div", { class: "pal", onmousedown: (e) => { if (e.target === palEl) closePalette(); } },
    h("div", { class: "pal-box", role: "dialog", "aria-label": t("palette") }, h("div", { class: "pal-in" }, icon("search"), input, h("kbd", null, "Esc")), list));
  document.body.append(palEl);
  draw();
  input.focus();
}

/* ───────────────────────────── modal sheets */

let sheetStack = [];
function openSheet({ title, wide, onclose, label }) {
  const prev = document.activeElement;
  const scrim = h("div", { class: "scrim" });
  const sheet = h("div", { class: "sheet" + (wide ? "" : " narrow"), role: "dialog", "aria-modal": "true", "aria-label": label || title });
  const titleEl = h("h2", null, title);
  const head = h("div", { class: "sheet-head" }, h("div", { class: "sheet-title" }, titleEl, h("button", { class: "ib small", type: "button", "aria-label": t("close"), "data-tip": t("close"), "data-kbd": "Esc", onclick: () => close() }, icon("x"))));
  const body = h("div", { class: "sheet-body" });
  const foot = h("div", { class: "sheet-foot" });
  sheet.append(head, body, foot);
  scrim.append(sheet);
  document.body.append(scrim);
  const close = () => {
    scrim.remove();
    sheetStack = sheetStack.filter((x) => x !== me);
    onclose?.();
    prev?.focus?.();
  };
  const me = { scrim, sheet, head, body, foot, close, titleEl };
  sheetStack.push(me);
  scrim.addEventListener("mousedown", (e) => { if (e.target === scrim) close(); });
  sheet.addEventListener("keydown", (e) => { if (e.key === "Tab") trapFocus(sheet, e); });
  setTimeout(() => (sheet.querySelector("[autofocus]") || body.querySelector("button, input, select, textarea") || sheet.querySelector("button"))?.focus(), 0);
  return me;
}
function trapFocus(root, e) {
  const f = [...root.querySelectorAll("button, input, select, textarea, summary, [tabindex]:not([tabindex='-1'])")].filter((x) => !x.disabled && x.offsetParent !== null);
  if (!f.length) return;
  const first = f[0];
  const last = f[f.length - 1];
  if (e.shiftKey && document.activeElement === first) { last.focus(); e.preventDefault(); }
  else if (!e.shiftKey && document.activeElement === last) { first.focus(); e.preventDefault(); }
}

// Escape closes the topmost thing (palette, menu, sheet); Tab can't leave a sheet.
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (palEl) { closePalette(); e.preventDefault(); e.stopPropagation(); return; }
    if (popEl) { closePop(); e.preventDefault(); e.stopPropagation(); return; }
    const top = sheetStack[sheetStack.length - 1];
    if (top) { top.close(); e.preventDefault(); e.stopPropagation(); }
    return;
  }
  const top = sheetStack[sheetStack.length - 1];
  if (top && e.key === "Tab" && !top.sheet.contains(document.activeElement)) {
    e.preventDefault();
    top.sheet.querySelector("button, input, select, textarea")?.focus();
  }
}, true);

/* ───────────────────────────── split panes */

/**
 * Two panes with a handle between them. The handle drags, and with focus the
 * arrow keys move it (Shift: further), Home/End go to the limits, and
 * Enter or a double-click puts it back. Widths are kept in settings.
 */
function splitPane(key, { def, min, max, end = false }, first, second) {
  const el = h("div", { class: "split" + (end ? " end" : "") });
  const handle = h("div", { class: "split-handle", role: "separator", tabindex: "0", "aria-orientation": "vertical", "aria-label": t("resize"), "aria-valuemin": String(min), "aria-valuemax": String(max), "data-tip": t("resize"), "data-tip-sub": t("resize_hint") });
  const width = () => prefs().splits?.[key] ?? def;
  const set = (w, keep) => {
    const v = Math.round(clamp(w, min, max));
    el.style.setProperty("--split", `${v}px`);
    handle.setAttribute("aria-valuenow", String(v));
    if (keep) {
      prefs().splits = { ...(prefs().splits || {}), [key]: v };
      savePrefs();
    }
    return v;
  };
  set(width());
  handle.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    handle.setPointerCapture(e.pointerId);
    handle.classList.add("dragging");
    document.body.classList.add("resizing");
    const rect = el.getBoundingClientRect();
    let last = width();
    const move = (ev) => { last = set(end ? rect.right - ev.clientX - 3 : ev.clientX - rect.left - 3); };
    const up = () => {
      handle.classList.remove("dragging");
      document.body.classList.remove("resizing");
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      set(last, true);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  });
  handle.addEventListener("dblclick", () => set(def, true));
  handle.addEventListener("keydown", (e) => {
    const step = e.shiftKey ? 64 : 16;
    const dir = end ? -1 : 1;
    const cur = width();
    if (e.key === "ArrowLeft") set(cur - step * dir, true);
    else if (e.key === "ArrowRight") set(cur + step * dir, true);
    else if (e.key === "Home") set(end ? max : min, true);
    else if (e.key === "End") set(end ? min : max, true);
    else if (e.key === "Enter") set(def, true);
    else return;
    e.preventDefault();
  });
  const a = h("div", { class: "pane" }, first);
  const b = h("div", { class: "pane" }, second);
  el.append(a, handle, b);
  return el;
}

/* ───────────────────────────── shell */

function applyTheme() {
  const pref = S.settings?.theme || "dark";
  const dark = pref === "dark" || (pref === "system" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}

const PAGES = [["library", "library", "tab_library", "Ctrl 1"], ["expert", "expert", "tab_expert", "Ctrl 2"], ["backups", "backups", "tab_backups", "Ctrl 3"]];

function renderShell() {
  const app = $("#app");
  app.removeAttribute("aria-busy");
  const tabs = h("nav", { class: "tabs", role: "tablist", "aria-label": t("pages") },
    PAGES.map(([id, ic, label, kbd]) => h("button", { class: "tab", role: "tab", type: "button", id: `tab-${id}`, "aria-selected": String(S.page === id), "data-tip": t(label), "data-kbd": kbd, onclick: () => go(id) },
      icon(ic), h("span", { class: "lbl" }, t(label)), id === "library" && S.items.length ? h("span", { class: "badge" }, String(S.items.length)) : null)));
  const bar = h("header", { class: "bar" },
    h("div", { class: "mark" }, icon("logo"), "SaveBridge"),
    tabs,
    h("div", { class: "bar-spacer" }),
    h("button", { class: "palette-btn", type: "button", onclick: openPalette, "aria-label": t("palette") }, icon("search"), h("span", null, t("palette_btn")), h("kbd", { class: "kbd" }, "Ctrl K")),
    h("div", { class: "bar-actions" },
      h("button", { class: "ib", type: "button", id: "add-btn", "aria-label": t("add_saves"), "data-tip": t("add_saves"), "data-tip-sub": t("add_saves_sub"), "aria-haspopup": "menu", onclick: (e) => openAddMenu(e.currentTarget) }, icon("plus")),
      h("button", { class: "ib" + (keyCount() ? " dotted" : ""), type: "button", id: "keys-btn", "aria-label": t("keys"), "data-tip": t("keys"), "data-tip-sub": keyCount() ? tn("keys_some", keyCount()) : t("keys_none"), onclick: openKeys }, icon("keys")),
      h("button", { class: "ib", type: "button", id: "settings-btn", "aria-label": t("settings"), "data-tip": t("settings"), onclick: openSettings }, icon("settings"))));
  fill(app,
    h("div", { class: "app" }, bar, h("div", { class: "page", id: "page" }), h("footer", { class: "status", id: "status", role: "status" })));
  if (!$("#toasts")) document.body.append(h("div", { class: "toasts", id: "toasts", "aria-live": "polite" }));
  renderPage();
  renderStatus();
}

function refreshBar() {
  for (const [id] of PAGES) $(`#tab-${id}`)?.setAttribute("aria-selected", String(S.page === id));
  const badge = $("#tab-library .badge");
  if (S.items.length) {
    if (badge) badge.textContent = String(S.items.length);
    else $("#tab-library")?.append(h("span", { class: "badge" }, String(S.items.length)));
  } else badge?.remove();
  const kb = $("#keys-btn");
  if (kb) {
    kb.classList.toggle("dotted", keyCount() > 0);
    kb.setAttribute("data-tip-sub", keyCount() ? tn("keys_some", keyCount()) : t("keys_none"));
  }
}

function go(page) {
  if (S.page === page) return;
  S.page = page;
  refreshBar();
  renderPage();
}

function renderPage() {
  const page = $("#page");
  if (!page) return;
  if (S.page === "library") renderLibraryPage(page);
  else if (S.page === "expert") renderExpertPage(page);
  else renderBackupsPage(page);
}

function openAddMenu(anchor) {
  menu(anchor, [
    [t("add_folder"), () => chooseFolder(t("add_folder"), (p) => addFolder(p)), { icon: "folder", kbd: "Ctrl O", sub: t("add_folder_sub") }],
    [t("watch_folder"), () => watchFolder(), { icon: "eye", sub: t("watch_folder_sub") }],
    "-",
    [t("rescan"), () => scan(), { icon: "refresh", kbd: "F5" }],
  ]);
}

function watchFolder() {
  chooseFolder(t("watch_folder"), async (p) => {
    await saveSettings({ watch_folders: [...new Set([...(S.settings.watch_folders || []), p])] }, true);
    scan();
  });
}

async function saveSettings(patch, quiet) {
  try {
    const next = { ...S.settings, ...patch };
    S.settings = await api("/api/settings", next);
    setLang(S.settings.language);
    applyTheme();
    renderShell();
    if (!quiet) toast(t("saved"));
  } catch (e) {
    errToast(e);
  }
}

/* ───────────────────────────── scanning */

async function scan(silent) {
  S.scanning = true;
  renderStatus();
  if (!silent && !S.items.length) renderLibrary();
  try {
    const list = await api("/api/scan", {});
    const before = new Set(S.items.map(itemKey));
    // saves added by hand (a chosen or dropped folder) stay until the window closes
    const added = S.items.filter((i) => i.added && !list.some((x) => itemKey(x) === itemKey(i)));
    S.items = [...list, ...added];
    S.lastScan = new Date();
    if (silent && S.known.size) {
      for (const it of list) {
        if (!before.has(itemKey(it)) && !S.known.has(itemKey(it))) {
          toast(t("new_save", { name: itemTitle(it) }), { action: { label: t("view"), run: () => { go("library"); select([itemKey(it)]); } } });
        }
      }
    }
    for (const it of S.items) S.known.add(itemKey(it));
    S.selected = S.selected.filter((k) => itemByKey(k));
    if (!S.selected.length && S.items.length && !silent) S.selected = [itemKey(visibleItems()[0] || S.items[0])];
  } catch (e) {
    if (!silent) errToast(e);
  } finally {
    S.scanning = false;
    refreshBar();
    if (S.page === "library") {
      renderLibrary();
      renderDetails();
    } else if (S.page === "expert" && (!silent || !itemByKey(S.xp.key))) renderExpertPage($("#page"));
    renderStatus();
  }
}

async function addFolder(path, origin = "folder") {
  try {
    const found = await api("/api/scan", { known: false, folders: [path] });
    const items = found.length ? found : [];
    if (!items.length) {
      const det = await api("/api/detect", { path });
      if (!det.length) {
        toast(t("dropped_none"), { bad: true });
        return;
      }
      items.push({ ...det[0], origin, hint: {} });
    }
    for (const it of items) {
      it.added = true;
      if (origin === "dropped") it.origin = "dropped";
      if (!S.items.some((x) => itemKey(x) === itemKey(it))) S.items.unshift(it);
      S.known.add(itemKey(it));
    }
    go("library");
    refreshBar();
    renderStatus();
    select([itemKey(items[0])]);
  } catch (e) {
    errToast(e);
  }
}

async function loadDetails(it, fresh) {
  const key = itemKey(it);
  S.details.set(key, { loading: true });
  refreshRow(key);
  if (fresh && S.selected.includes(key)) renderDetails();
  try {
    const data = await api("/api/inspect", { path: it.root, format: it.format, fresh: !!fresh });
    S.details.set(key, { data });
    if (!it.summary && data.ok) {
      const sv = data.save;
      it.summary = {
        title: sv.title.name || data.profile?.name || sv.title.ps_title_id || sv.title.xbox_title_id || sv.title.package || null,
        platform: sv.platform,
        slots: sv.slots.length,
        size: sv.total_size,
        modified: Math.max(0, ...sv.slots.map((x) => x.modified || 0)) || null,
        has_icon: sv.slots.some((x) => x.has_icon),
      };
    }
  } catch (e) {
    S.details.set(key, { data: null, error: e });
  }
  refreshRow(key);
  if (S.selected.includes(key) && S.page === "library") renderDetails();
  if (S.page === "expert" && S.xp.key === key) renderExpertPage($("#page"));
  if (isSorting("status")) resortWhenSettled();
}

/* ───────────────────────────── library page */

function renderLibraryPage(page) {
  const q = h("input", { class: "in", id: "lib-q", type: "search", placeholder: t("search_saves"), "aria-label": t("search_saves"), value: S.query, oninput: (e) => { S.query = e.target.value; renderLibrary(); } });
  const list = h("div", { class: "lib" },
    h("div", { class: "lib-tools" },
      h("label", { class: "search" }, icon("search"), q),
      h("button", { class: "ib", type: "button", id: "filter-btn", "aria-label": t("filter"), "data-tip": t("filter"), "data-tip-sub": t("filter_sub"), "aria-haspopup": "menu", onclick: (e) => openFilterPop(e.currentTarget) }, icon("filter")),
      h("button", { class: "ib", type: "button", id: "sort-btn", "aria-label": t("sort"), "data-tip": t("sort"), "data-tip-sub": t(`sort_${sortState().by}`), "aria-haspopup": "menu", onclick: (e) => openSortPop(e.currentTarget) }, icon("sort"))),
    h("div", { class: "chips", id: "lib-chips" }),
    h("div", { class: "lib-scroll", id: "library", role: "listbox", "aria-multiselectable": "true", "aria-label": t("tab_library") }),
    h("div", { class: "lib-foot", id: "lib-foot" }));
  const det = h("div", { class: "det", id: "details", tabindex: "-1" });
  fill(page, splitPane("library", { def: 360, min: 260, max: 640 }, list, det));
  renderLibrary();
  renderDetails();
}

const filterState = () => {
  const f = prefs().filters || {};
  return { platform: new Set(f.platform || []), status: new Set(f.status || []) };
};
function setFilters(f) {
  prefs().filters = { platform: [...f.platform], status: [...f.status] };
  savePrefs();
  renderLibrary();
}
const sortState = () => prefs().sort || { by: "status", dir: 1 };
const isSorting = (by) => S.page === "library" && sortState().by === by;
let libTimer = null;
function scheduleLibrary() {
  clearTimeout(libTimer);
  libTimer = setTimeout(renderLibrary, 120);
}

/* Sorting by status moves rows as checks finish. Rows stay put until the
   last check is in, and never move under the pointer: a click lands on the
   save it was aimed at. */
let resortPending = false;
function resortWhenSettled() {
  if (S.items.some((it) => S.details.get(itemKey(it))?.loading)) return;
  const box = $("#library");
  if (box && box.matches(":hover")) {
    if (!resortPending) {
      resortPending = true;
      box.addEventListener("pointerleave", () => { resortPending = false; scheduleLibrary(); }, { once: true });
    }
    return;
  }
  scheduleLibrary();
}

function openFilterPop(anchor) {
  openPop(anchor, (pop) => {
    const f = filterState();
    const toggle = (set, v, btn) => {
      set.has(v) ? set.delete(v) : set.add(v);
      setFilters(f);
      btn?.setAttribute("aria-checked", String(set.has(v)));
    };
    add(pop,
      h("div", { class: "ph cap" }, t("filter_platform")),
      FAMILIES.map(([id, label]) => opt(t(label), (btn) => toggle(f.platform, id, btn), { check: f.platform.has(id), keep: true })),
      h("hr"),
      h("div", { class: "ph cap" }, t("filter_status")),
      [["ready", "st_ready"], ["warn", "st_warning"], ["error", "st_error"]].map(([id, label]) => opt(t(label), (btn) => toggle(f.status, id, btn), { check: f.status.has(id), keep: true })),
      f.platform.size || f.status.size ? [h("hr"), opt(t("filter_clear"), () => setFilters({ platform: new Set(), status: new Set() }), { icon: "x" })] : null);
  });
}

function openSortPop(anchor) {
  const s = sortState();
  const pick = (by) => {
    prefs().sort = { by, dir: 1 };
    savePrefs();
    renderLibrary();
    $("#sort-btn")?.setAttribute("data-tip-sub", t(`sort_${by}`));
  };
  menu(anchor, [["status", "sort_status"], ["name", "sort_name"], ["modified", "sort_modified"], ["size", "sort_size"]].map(([by, label]) => [t(label), () => pick(by), { check: s.by === by, radio: true }]));
}

function visibleItems() {
  const q = S.query.trim().toLowerCase();
  const f = filterState();
  const s = sortState();
  let list = S.items.filter((it) => {
    if (f.platform.size && !f.platform.has(family(it))) return false;
    if (f.status.size && !f.status.has(statusOf(itemKey(it)).cls)) return false;
    if (!q) return true;
    return [itemTitle(it), it.label, it.root, fmtName(it.format), ...(it.summary?.slot_names || [])].filter(Boolean).join(" ").toLowerCase().includes(q);
  });
  const cmp = {
    status: (a, b) => statusOf(itemKey(a)).rank - statusOf(itemKey(b)).rank || itemTitle(a).localeCompare(itemTitle(b)),
    name: (a, b) => itemTitle(a).localeCompare(itemTitle(b), loc(), { numeric: true }),
    modified: (a, b) => (b.summary?.modified || 0) - (a.summary?.modified || 0),
    size: (a, b) => (b.summary?.size || 0) - (a.summary?.size || 0),
  }[s.by] || (() => 0);
  list = [...list].sort(cmp);
  return list;
}

function renderChips() {
  const box = $("#lib-chips");
  if (!box) return;
  const f = filterState();
  const chips = [];
  for (const id of f.platform) chips.push([t(FAMILIES.find((x) => x[0] === id)?.[1] || id), () => { f.platform.delete(id); setFilters(f); }]);
  for (const id of f.status) chips.push([t({ ready: "st_ready", warn: "st_warning", error: "st_error" }[id]), () => { f.status.delete(id); setFilters(f); }]);
  box.hidden = !chips.length;
  fill(box, chips.map(([label, rm]) => h("button", { class: "chip", type: "button", "aria-label": t("filter_remove", { name: label }), onclick: rm }, label, icon("x"))));
  $("#filter-btn")?.classList.toggle("on", chips.length > 0);
}

function renderLibrary() {
  const box = $("#library");
  if (!box) return;
  renderChips();
  const items = visibleItems();
  const foot = $("#lib-foot");
  if (foot) fill(foot,
    h("span", null, items.length === S.items.length ? tn("n_saves", S.items.length) : t("n_shown", { n: items.length, total: S.items.length })),
    h("span", null, S.scanning ? h("span", { class: "spin" }) : S.lastScan ? t("last_scan", { time: S.lastScan.toLocaleTimeString(loc(), { timeStyle: "short" }) }) : ""));
  if (S.scanning && !S.items.length) {
    return fill(box, h("div", { class: "lib-empty" }, h("p", null, h("span", { class: "spin" }), "  ", t("scanning"))));
  }
  if (!S.items.length) {
    return fill(box, h("div", { class: "lib-empty" },
      h("div", { class: "drop" }, icon("upload"), h("b", null, t("empty_title")), h("span", null, t("empty_body")), h("small", null, t("empty_scan"))),
      h("button", { class: "b main", type: "button", onclick: () => chooseFolder(t("add_folder"), (p) => addFolder(p)) }, icon("folder"), t("add_folder"))));
  }
  if (!items.length) {
    return fill(box, h("div", { class: "lib-empty" }, h("p", null, t("no_match")), h("button", { class: "b small", type: "button", onclick: () => { S.query = ""; $("#lib-q").value = ""; setFilters({ platform: new Set(), status: new Set() }); } }, t("filter_clear"))));
  }
  const groups = [];
  for (const [fam, label] of FAMILIES) {
    const list = items.filter((it) => family(it) === fam);
    if (!list.length) continue;
    groups.push(h("section", { class: "group", "aria-label": t(label) }, h("div", { class: "cap" }, h("span", null, t(label)), h("span", null, String(list.length))), list.map(libraryRow)));
  }
  const focused = document.activeElement?.closest?.("#library .row")?.dataset.key;
  fill(box, groups);
  if (focused) box.querySelector(`.row[data-key="${CSS.escape(focused)}"]`)?.focus();
}

function libraryRow(it) {
  const key = itemKey(it);
  const selected = S.selected.includes(key);
  const row = h("div", { class: "row", role: "option", tabindex: selected || (!S.selected.length && S.items[0] === it) ? "0" : "-1", "aria-selected": String(selected), "data-key": key },
    sq(it.format),
    h("div", { class: "txt" }, h("div", { class: "nm", title: it.root }, itemTitle(it)), h("div", { class: "sub" }, rowSub(it))),
    statusPill(key, true));
  row.addEventListener("click", (e) => {
    if (e.ctrlKey || e.metaKey) toggleSelect(key);
    else if (e.shiftKey && S.selected.length) rangeSelect(key);
    else select([key]);
  });
  row.addEventListener("dblclick", () => openWizard());
  row.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    if (!S.selected.includes(key)) select([key]);
    const n = S.selected.length;
    const entries = [[n > 1 ? t("convert_n", { n }) : t("convert"), () => openWizard(), { icon: "convert", kbd: "Ctrl Enter" }]];
    if (n === 1) {
      entries.push([t("verify_again"), () => loadDetails(it, true), { icon: "refresh" }]);
      entries.push([t("open_in_expert"), () => openExpert(key), { icon: "hex" }]);
      if (it.summary) entries.push([t("export_sbif"), () => openExpert(key, "sbif"), { icon: "archive" }]);
      entries.push("-", [t("reveal"), () => reveal(it.root), { icon: "reveal" }]);
    }
    menu(row, entries, { x: e.clientX || row.getBoundingClientRect().left + 20, y: e.clientY || row.getBoundingClientRect().bottom });
  });
  row.addEventListener("keydown", (e) => {
    const rows = [...document.querySelectorAll("#library .row")];
    const i = rows.indexOf(row);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const next = rows[i + (e.key === "ArrowDown" ? 1 : -1)];
      if (next) {
        if (e.shiftKey) toggleSelect(next.dataset.key, true);
        else select([next.dataset.key]);
        document.querySelector(`#library .row[data-key="${CSS.escape(next.dataset.key)}"]`)?.focus();
      }
      e.preventDefault();
    } else if (e.key === " ") {
      toggleSelect(key);
      e.preventDefault();
    } else if (e.key === "Enter") {
      openWizard();
      e.preventDefault();
    }
  });
  if (!S.details.has(key)) loadDetails(it);
  return row;
}

function refreshRow(key) {
  const row = document.querySelector(`#library .row[data-key="${CSS.escape(key)}"]`);
  if (!row) return;
  const it = itemByKey(key);
  row.replaceChild(statusPill(key, true), row.lastChild);
  const nm = row.querySelector(".nm");
  if (nm && it) nm.textContent = itemTitle(it);
  const sub = row.querySelector(".sub");
  if (sub && it) sub.textContent = rowSub(it);
}

function select(keys) {
  S.selected = keys;
  if (S.page !== "library") return;
  renderLibrary();
  renderDetails();
  const row = document.querySelector(`#library .row[data-key="${CSS.escape(keys[0] || "")}"]`);
  row?.focus({ preventScroll: true });
  row?.scrollIntoView({ block: "nearest" });
}
function toggleSelect(key, forceOn) {
  const has = S.selected.includes(key);
  if (has && !forceOn) S.selected = S.selected.filter((k) => k !== key);
  else if (!has) S.selected = [...S.selected, key];
  renderLibrary();
  renderDetails();
}
function rangeSelect(key) {
  const keys = visibleItems().map(itemKey);
  const a = keys.indexOf(S.selected[S.selected.length - 1]);
  const b = keys.indexOf(key);
  if (a < 0 || b < 0) return select([key]);
  S.selected = keys.slice(Math.min(a, b), Math.max(a, b) + 1);
  renderLibrary();
  renderDetails();
}

/* ───────────────────────────── details */

function titleIdOf(it) {
  const d = S.details.get(itemKey(it))?.data;
  return d?.save?.title?.xbox_title_id || d?.profile?.xbox?.title_id || it.hint?.title_id || null;
}

function renderDetails() {
  const box = $("#details");
  if (!box) return;
  const keepScroll = box.scrollTop;
  if (!S.selected.length) {
    return fill(box, h("div", { class: "blank" }, h("div", null, h("h2", null, S.items.length ? t("pick_title") : t("empty_title")), h("p", null, S.items.length ? t("pick_body") : t("empty_body")))));
  }
  if (S.selected.length > 1) return fill(box, batchView());
  const it = itemByKey(S.selected[0]);
  if (!it) return fill(box);
  const d = S.details.get(itemKey(it));
  const inner = h("div", { class: "det-in" });
  fill(box, inner);
  if (!d || d.loading) {
    add(inner, detailHead(it, null), h("p", { class: "muted" }, h("span", { class: "spin" }), "  ", t("checking_files")));
    return;
  }
  if (d.error) {
    add(inner, detailHead(it, null), noteGroups([d.error.body || { message: d.error.message, severity: "error" }], null));
    return;
  }
  const data = d.data;
  add(inner, detailHead(it, data));
  if (data.ok) add(inner, routeRow([it]));
  add(inner, verifySection(it, data));
  if (data.ok) {
    const p = data.profile;
    if (p && (p.notes || p.mapping?.note || p.cross_platform?.note)) {
      add(inner, h("div", { class: "profile" }, h("b", null, t("game_note", { game: p.name })), p.notes ? h("p", null, p.notes) : null, p.mapping?.note ? h("p", null, p.mapping.note) : null, p.cross_platform?.note ? h("p", null, p.cross_platform.note) : null));
    }
    add(inner, savesSection(it, data.save));
  } else if (KEY_CODES.includes(data.error?.error)) {
    add(inner, h("div", { class: "callout" }, icon("keys"), h("div", null, h("b", null, t("needs_key")), h("p", { class: "muted" }, t("needs_key_body")), h("div", { style: { marginTop: "8px" } }, h("button", { class: "b main small", type: "button", onclick: openKeys }, icon("keys"), t("open_keys"))))));
  }
  add(inner, techSection(it, data));
  box.scrollTop = keepScroll;
}

function detailHead(it, data) {
  const save = data?.save;
  const title = save ? (save.title.name || data.profile?.name || it.summary?.title || save.title.ps_title_id || save.title.xbox_title_id || it.label) : itemTitle(it);
  const art = save?.slots?.some((s) => s.has_icon) || it.summary?.has_icon;
  const box = h("div", { class: "sq big" });
  if (art) {
    const img = h("img", { alt: "", src: `/api/icon?t=${encodeURIComponent(token)}&path=${encodeURIComponent(it.root)}&format=${encodeURIComponent(it.format)}` });
    img.addEventListener("error", () => img.replaceWith(icon(platformIcon(it.format))));
    box.append(img);
  } else box.append(icon(platformIcon(it.format)));
  const n = save ? save.slots.length : it.summary?.slots;
  const modified = save ? Math.max(0, ...save.slots.map((s) => s.modified || 0)) : it.summary?.modified;
  const one = !!data;
  const ids = save?.title || {};
  const nameable = save && !ids.name && !data.profile && (ids.ps_title_id || ids.xbox_title_id || ids.package);
  return h("div", { class: "head" },
    box,
    h("div", { style: { minWidth: "0" } },
      h("h1", null, title),
      h("div", { class: "sub" },
        h("span", null, icon(platformIcon(it.format), 13), fmtName(it.format)),
        prefixOf(it) ? h("span", null, icon("drive", 13), prefixOf(it)) : null,
        n != null ? h("span", null, tn("n_saves", n)) : null,
        save ? h("span", { class: "num" }, bytes(save.total_size)) : null,
        modified ? h("span", null, t("changed_at", { when: when(modified) })) : null,
        nameable ? h("button", { class: "linkish", type: "button", onclick: () => openNameGame(it, ids), "data-tip": t("name_game"), "data-tip-sub": t("name_game_tip") }, t("name_game")) : null)),
    h("div", { class: "head-actions" },
      h("button", { class: "b main", type: "button", disabled: !one || !data.ok, onclick: () => openWizard(), "data-tip": t("convert"), "data-tip-sub": t("convert_sub"), "data-kbd": "Ctrl Enter" }, icon("convert"), t("convert")),
      h("button", { class: "b", type: "button", onclick: () => loadDetails(it, true), "data-tip": t("verify_again"), "data-tip-sub": t("verify_again_sub") }, icon("refresh"), t("verify_again_short")),
      h("button", { class: "ib", type: "button", "aria-label": t("more_actions"), "data-tip": t("more_actions"), "aria-haspopup": "menu", onclick: (e) => menu(e.currentTarget, [
        [t("open_in_expert"), () => openExpert(itemKey(it)), { icon: "hex" }],
        it.summary || save ? [t("export_sbif"), () => openExpert(itemKey(it), "sbif"), { icon: "archive" }] : null,
        [t("reveal"), () => reveal(it.root), { icon: "reveal" }],
        [t("copy_path"), () => copyText(it.root), { icon: "copy" }],
      ].filter(Boolean)) }, icon("more"))));
}

/** Names a game SaveBridge has no profile for; the name goes into your profiles folder. */
function openNameGame(it, ids) {
  const sheet = openSheet({ title: t("name_game") });
  const yours = (S.info?.profiles || []).filter((p) => p.source === "yours").map((p) => p.name);
  const list = h("datalist", { id: "known-games" }, yours.map((n) => h("option", { value: n })));
  const input = h("input", { class: "in", id: "game-name", autofocus: true, maxlength: "100", list: "known-games", autocomplete: "off", placeholder: t("game_name_ph") });
  const idRows = [
    ids.ps_title_id ? [t("ps_title_id"), ids.ps_title_id] : null,
    ids.xbox_title_id ? [t("xbox_title_id"), ids.xbox_title_id] : null,
    ids.package ? [t("package"), String(ids.package).split("!")[0]] : null,
  ].filter(Boolean);
  const save = h("button", { class: "b main", type: "button", disabled: true, onclick: async () => {
    save.disabled = true;
    try {
      const r = await api("/api/profiles/name", { name: input.value.trim(), ps_title_id: ids.ps_title_id || "", xbox_title_id: ids.xbox_title_id || "", package: ids.package || "" });
      if (S.info) {
        S.info.profiles = r.all.profiles;
        S.info.profile_problems = r.all.problems;
      }
      sheet.close();
      toast(t("game_named", { name: r.profile.name }));
      await scan(true);
      loadDetails(it, true);
    } catch (e) {
      save.disabled = false;
      errToast(e);
    }
  } }, t("save"));
  input.addEventListener("input", () => { save.disabled = !input.value.trim(); });
  input.addEventListener("keydown", (e) => { if (e.key === "Enter" && !save.disabled) save.click(); });
  fill(sheet.body,
    h("p", { class: "muted" }, t("name_game_sub")),
    h("label", { class: "field", for: "game-name" }, h("span", null, t("game_name")), input, list),
    h("dl", { class: "ids" }, idRows.map(([k, v]) => [h("dt", null, k), h("dd", { class: "num" }, v)])));
  fill(sheet.foot, h("button", { class: "b", type: "button", onclick: sheet.close }, t("cancel")), save);
}

function routeRow(items) {
  const def = defaultTarget(items[0]);
  return h("div", { class: "route" },
    h("div", { class: "end" }, sq(items[0].format, "small"), h("div", { style: { minWidth: "0" } }, h("div", { class: "k" }, t("from")), h("div", { class: "v" }, items.length > 1 ? tn("n_saves", items.length) : fmtName(items[0].format)))),
    h("div", { class: "line", "aria-hidden": "true" }),
    h("div", { class: "end" }, def ? sq(def.format, "small") : null, h("div", { style: { minWidth: "0" } }, h("div", { class: "k" }, t("suggested_to")), h("div", { class: "v" }, def ? fmtName(def.format) : t("choose_target")))),
    h("button", { class: "b ghost small", type: "button", onclick: () => openWizard() }, t("change"), icon("chevron")));
}

/** Compact summary of the checks: the status, the counts, the list on demand. */
function verifySection(it, data) {
  const key = itemKey(it);
  const r = data.report;
  const checks = r?.checks || [];
  const count = (s) => checks.filter((c) => c.status === s).length;
  const open = !!prefs().checksOpen;
  const list = h("div", { class: "checklist", hidden: !open }, groupedChecks(checks));
  const toggle = h("button", { class: "disclose", type: "button", "aria-expanded": String(open), onclick: () => {
    const now = list.hidden;
    list.hidden = !now;
    toggle.setAttribute("aria-expanded", String(now));
    toggle.lastChild.textContent = now ? t("hide_checks") : t("show_checks");
    prefs().checksOpen = now;
    savePrefs();
  } }, icon("chevron"), h("span", null, open ? t("hide_checks") : t("show_checks")));
  const notes = r?.notes || [];
  return h("section", { class: "section", "aria-label": t("verification") },
    h("div", { class: "section-h" }, h("h2", null, t("verification")), h("div", { class: "grow" })),
    h("div", { class: "verify" },
      statusPill(key),
      h("div", { class: "counts" },
        h("span", null, h("b", null, String(count("pass"))), t("c_passed")),
        count("warn") ? h("span", null, h("b", null, String(count("warn"))), t("c_warnings")) : null,
        count("fail") ? h("span", null, h("b", null, String(count("fail"))), t("c_failed")) : null,
        count("skip") ? h("span", { "data-tip": t("c_skipped"), "data-tip-sub": t("c_skipped_sub") }, h("b", null, String(count("skip"))), t("c_skipped")) : null),
      checks.length ? toggle : null),
    list,
    notes.length && !KEY_CODES.includes(data.error?.error) ? noteGroups(notes, data.save) : null);
}

function groupedChecks(checks) {
  const general = checks.filter((c) => !String(c.id).includes(":"));
  const bySlot = new Map();
  for (const c of checks) {
    const slot = String(c.id).split(":")[1];
    if (!slot) continue;
    if (!bySlot.has(slot)) bySlot.set(slot, []);
    bySlot.get(slot).push(c);
  }
  const marks = { pass: "✓", warn: "!", fail: "✗", skip: "–" };
  const row = (c, inSlot) => {
    let label = checkLabel(c.id, c.label);
    if (inSlot) label = label.replace(/ \([^)]*\)$/, "");
    return h("div", { class: `check ${c.status}` }, h("span", { class: "mk", "aria-label": c.status }, marks[c.status] || ""), h("span", { class: "lbl" }, label), h("span", { class: "dt" }, sentence(c.detail)));
  };
  return [
    general.length && bySlot.size ? h("div", { class: "grp" }, t("checks_general")) : null,
    general.map((c) => row(c, false)),
    [...bySlot.entries()].map(([slot, list]) => [h("div", { class: "grp" }, slot), list.map((c) => row(c, true))]),
  ];
}

/** Findings, one group per save they are about; identical ones merged. */
/** What a note's context adds to its text: who holds a busy folder, which file is open. */
function noteDetail(code, c) {
  if (code === "TARGET_BUSY" && (c.holder_pid || c.holder_app)) {
    const who = [
      c.holder_app ? t(c.holder_app === "window" ? "holder_window" : "holder_cli") : null,
      c.holder_pid ? t("holder_pid", { pid: c.holder_pid }) : null,
      c.holder_started ? t("holder_since", { when: when(c.holder_started) }) : null,
      c.holder_source ? t("holder_source", { source: c.holder_source }) : null,
    ].filter(Boolean).join(", ");
    return t("busy_by", { who });
  }
  if (code === "TARGET_IN_USE" && c.path) return t("in_use_path", { path: c.path });
  return "";
}

function noteGroups(notes, save) {
  const groups = new Map();
  for (const n of notes) {
    const code = n.code || n.error;
    const [raw, fix] = errText(code, n.message, n.suggestion);
    const msg = sentence(raw);
    const c = n.context || {};
    const where = c.save || c.slot || c.container || "";
    const g = groups.get(where) || [];
    const sev = n.severity || "info";
    if (!g.some((x) => x.code === code && x.msg === msg)) g.push({ code, msg, detail: noteDetail(code, c), fix: fix ? sentence(fix) : "", severity: sev });
    groups.set(where, g);
  }
  if (!groups.size) return null;
  const order = [...groups.keys()].sort((a, b) => (a === "" ? -1 : b === "" ? 1 : a.localeCompare(b)));
  const sevIcon = { warning: "warning", error: "error", fatal: "error", info: "info" };
  const noteEl = (m) => h("li", { class: `note ${m.severity}` }, h("span", { class: "ic" }, icon(sevIcon[m.severity] || "info")),
    h("div", null, h("b", null, m.msg), m.detail ? h("div", { class: "detail" }, m.detail) : null, m.fix ? h("div", { class: "fix" }, m.fix) : null, m.code ? h("div", { class: "code" }, m.code) : null));
  if (groups.size === 1 && order[0] === "") {
    return h("ul", { class: "notes-plain" }, groups.get("").map(noteEl));
  }
  return h("div", { class: "findings" }, order.map((where) => {
    const list = groups.get(where);
    const tally = {};
    for (const m of list) tally[m.severity] = (tally[m.severity] || 0) + 1;
    const serious = list.some((m) => m.severity !== "info");
    const body = h("ul", { hidden: !serious }, list.map(noteEl));
    const btn = h("button", { type: "button", "aria-expanded": String(serious), onclick: () => { body.hidden = !body.hidden; btn.setAttribute("aria-expanded", String(!body.hidden)); } },
      icon("chevron"),
      h("span", { class: "nm" }, where || t("all_saves")),
      h("span", { class: "tally" },
        tally.error || tally.fatal ? h("span", { class: "pill small error" }, tn("n_errors", (tally.error || 0) + (tally.fatal || 0))) : null,
        tally.warning ? h("span", { class: "pill small warn" }, tn("n_warnings", tally.warning)) : null,
        tally.info ? h("span", { class: "pill small" }, tn("n_notes", tally.info)) : null));
    btn.firstChild.classList.add("chev");
    return h("div", { class: "fgroup" }, btn, body);
  }));
}

function savesSection(it, save) {
  const rows = [h("div", { class: "save-row head-row" }, h("span"), h("span", null, t("col_name")), h("span", null, t("col_title")), h("span", { class: "r" }, t("col_files")), h("span", { class: "r" }, t("col_size")), h("span", { class: "r" }, t("col_modified")))];
  for (const slot of save.slots) {
    const all = [...slot.blobs.map((b) => ({ ...b, system: false })), ...slot.system.map((b) => ({ ...b, system: true }))];
    const blobs = h("div", { class: "blobs", hidden: true }, all.map((b) => h("div", { class: "blob" },
      icon("file", 13),
      h("span", { class: "nm", title: b.name }, b.name, b.system ? h("small", null, t("system_file")) : null),
      h("span", { class: "hash", title: b.sha256 }, b.sha256.slice(0, 12)),
      h("span", { class: "r" }, bytes(b.size)),
      h("button", { class: "b", type: "button", onclick: () => openExpert(itemKey(it), "hex", { slot: slot.name, blob: b.name, system: b.system }), "data-tip": t("hex_view_tip") }, t("view")))));
    const exp = h("button", { class: "exp", type: "button", "aria-expanded": "false", "aria-label": t("show_files"), onclick: () => {
      blobs.hidden = !blobs.hidden;
      exp.setAttribute("aria-expanded", String(!blobs.hidden));
    } }, icon("chevron"));
    rows.push(h("div", { class: "save-row" },
      exp,
      h("span", { class: "nm", title: slot.name }, slot.name),
      h("span", { class: "t2", title: slot.subtitle || "" }, slot.display_name && slot.display_name !== slot.name ? slot.display_name : slot.subtitle || ""),
      h("span", { class: "r" }, String(all.length)),
      h("span", { class: "r" }, bytes(slot.size)),
      h("span", { class: "r" }, shortWhen(slot.modified))), blobs);
  }
  return h("section", { class: "section" },
    h("div", { class: "section-h" }, h("h2", null, t("saves_inside")), h("span", { class: "count" }, String(save.slots.length)), h("div", { class: "grow" })),
    h("div", { class: "saves" }, rows));
}

/** Paths, ids, scores and hashes: there when wanted, closed by default. */
function techSection(it, data) {
  const save = data?.save;
  const r = data?.report;
  const det = (data?.detections || []).find((x) => x.format === it.format) || (data?.detections || [])[0];
  const open = !!prefs().techOpen;
  const dl = h("dl", { hidden: !open },
    h("dt", null, t("tech_layout")), h("dd", null, `${fmtName(it.format)} (${it.format})`),
    h("dt", null, t("tech_location")), h("dd", null, h("span", { class: "selectable" }, it.root), h("button", { class: "ib small copy", type: "button", "aria-label": t("copy_path"), "data-tip": t("copy_path"), onclick: () => copyText(it.root) }, icon("copy"))),
    save?.title?.ps_title_id ? [h("dt", null, t("f_ps_title")), h("dd", null, save.title.ps_title_id)] : null,
    save?.title?.xbox_title_id ? [h("dt", null, t("f_xbox_title")), h("dd", null, save.title.xbox_title_id)] : null,
    save?.title?.package ? [h("dt", null, t("f_package")), h("dd", null, save.title.package)] : null,
    det ? [h("dt", null, t("tech_detection")), h("dd", null, `${det.confidence}%`)] : null,
    r ? [h("dt", null, t("tech_score")), h("dd", null, `${r.score}%  (${t("conf_meaning")})`)] : null,
    save?.semantic_hash ? [h("dt", null, t("sem_hash")), h("dd", null, save.semantic_hash)] : null,
    data?.error?.error ? [h("dt", null, t("tech_error")), h("dd", null, data.error.error)] : null,
    data?.pfs_images?.length ? [h("dt", null, t("pfs_header")), h("dd", null, h("pre", { class: "pre", style: { margin: "0", width: "100%" } }, JSON.stringify(data.pfs_images, null, 2)))] : null);
  const btn = h("button", { type: "button", "aria-expanded": String(open), onclick: () => {
    dl.hidden = !dl.hidden;
    btn.setAttribute("aria-expanded", String(!dl.hidden));
    prefs().techOpen = !dl.hidden;
    savePrefs();
  } }, icon("chevron"), t("technical"));
  return h("section", { class: "tech" }, btn, dl);
}

function batchView() {
  const items = S.selected.map(itemByKey).filter(Boolean);
  const total = items.reduce((n, it) => n + (it.summary?.size || 0), 0);
  const blocked = items.filter((it) => !S.details.get(itemKey(it))?.data?.ok).length;
  return h("div", { class: "det-in" },
    h("div", { class: "head" },
      h("div", { class: "sq big" }, icon("library")),
      h("div", null, h("h1", null, t("batch_title", { n: items.length })), h("div", { class: "sub" }, h("span", { class: "num" }, bytes(total)), h("span", null, t("batch_body")))),
      h("div", { class: "head-actions" }, h("button", { class: "b main", type: "button", disabled: blocked === items.length, onclick: () => openWizard() }, icon("convert"), t("convert_n", { n: items.length - blocked })))),
    blocked ? h("div", { class: "callout" }, icon("warning"), h("div", null, h("b", null, tn("batch_blocked", blocked)), h("span", { class: "muted" }, t("batch_blocked_sub")))) : null,
    routeRow(items),
    h("div", { class: "saves" }, items.map((it) => h("div", { class: "save-row", style: { gridTemplateColumns: "32px minmax(0,1fr) auto" } }, sq(it.format, "small"), h("div", { style: { minWidth: "0" } }, h("div", { class: "nm" }, itemTitle(it)), h("div", { class: "t2" }, rowSub(it))), statusPill(itemKey(it), true)))));
}

function copyText(text) {
  navigator.clipboard?.writeText(text).then(() => toast(t("copied")), () => toast(t("copy_failed"), { bad: true }));
}
function reveal(path) {
  api("/api/reveal", { path }).catch(errToast);
}

/* ───────────────────────────── where saves can go */

function foundTargets() {
  return S.items.filter((x) => ["scarlett", "leonida-d3d12", "xcl", "gta6rt", "anyps5", "wgs"].includes(x.format));
}

function defaultTarget(src) {
  if (!src) return null;
  const rec = recommended(src);
  return rec.length ? rec[0] : null;
}

/** Destinations worth suggesting for this save, best first, each with why. */
function recommended(src) {
  const fam = family(src);
  const tid = titleIdOf(src);
  const out = [];
  const seen = new Set();
  const push = (r) => {
    const k = `${r.format}|${r.path}`;
    if (seen.has(k)) return;
    seen.add(k);
    out.push(r);
  };
  // PC layers before the Xbox app's store: that's where a console save usually goes
  const found = foundTargets().filter((x) => itemKey(x) !== itemKey(src) && x.format !== src.format).sort((a, b) => (a.format === "wgs") - (b.format === "wgs"));
  // the same game already set up somewhere on this PC
  for (const x of found) {
    const xt = titleIdOf(x);
    if (tid && xt && xt.toUpperCase() === tid.toUpperCase()) push({ format: x.format, path: x.root, why: t("why_same_game", { name: itemTitle(x) }), found: x });
  }
  for (const x of found) push({ format: x.format, path: x.root, why: t("why_found", { name: itemTitle(x) }), found: x });
  // the usual route for where this save comes from
  const usual = fam === "pc" ? "ps5-folder" : "scarlett";
  push({ format: usual, path: suggestPath(usual, src), why: t(fam === "pc" ? "why_back_to_console" : "why_usual_pc") });
  return out.slice(0, 4);
}

function suggestPath(format, src) {
  const tg = S.info?.targets || {};
  // A ScarlettPort folder is named by the game's Xbox title ID; without it
  // there is no folder to suggest (the wizard says how to get one).
  const tid = src && titleIdOf(src);
  switch (format) {
    case "scarlett": return tg.scarlett_data && tid ? join(tg.scarlett_data, tid, "saves") : "";
    case "leonida-d3d12": return tg.leonida_saves || "";
    case "gta6rt": return tg.gta6rt_saves || "";
    case "xcl": return tg.xcl_data || "";
    case "anyps5": return S.settings?.anyps5_games?.[0] || "";
    case "wgs": return "";
    case "ps5-folder": return tg.export ? join(tg.export, "ps5") : "";
    case "loose": return tg.export ? join(tg.export, "loose") : "";
    case "sbif": {
      const name = (src ? itemTitle(src) : "save").replace(/[^\w.-]+/g, "_");
      return tg.export ? join(tg.export, `${name}.sbif`) : "";
    }
    default: return "";
  }
}

/* ───────────────────────────── the wizard: Destination, Review, Convert */

const STAGES = ["detect", "read", "map", "plan", "backup", "write", "verify"];

function openWizard() {
  const sources = S.selected.map(itemByKey).filter(Boolean).filter((s) => S.details.get(itemKey(s))?.data?.ok);
  if (!sources.length) {
    if (S.selected.length) toast(t("nothing_convertible"), { bad: true });
    return;
  }
  const rec = recommended(sources[0]);
  const W = {
    sources,
    stage: 1,
    target: rec[0] ? { format: rec[0].format, path: rec[0].path, options: {} } : { format: "scarlett", path: suggestPath("scarlett", sources[0]), options: {} },
    slots: new Map(),
    renames: new Map(),
    overwrite: false,
    backup: true,
    verify: true,
    dry: false,
    previews: [],
  };
  for (const s of sources) W.slots.set(itemKey(s), new Set((S.details.get(itemKey(s))?.data?.save?.slots || []).map((x) => x.name)));
  const title = sources.length > 1 ? t("wizard_title_n", { n: sources.length }) : t("wizard_title_one", { name: itemTitle(sources[0]) });
  W.sheet = openSheet({ title, wide: true });
  W.stagesEl = h("div", { class: "stages", role: "list", "aria-label": t("stages") });
  W.sheet.head.append(W.stagesEl);
  W.sheet.sheet.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      W.sheet.foot.querySelector(".b.main:not(:disabled)")?.click();
      e.preventDefault();
    }
  });
  stage1(W);
}

function drawStages(W) {
  const names = [["stage1", "stage1_sub"], ["stage2", "stage2_sub"], ["stage3", "stage3_sub"]];
  fill(W.stagesEl, names.map(([n, sub], i) => {
    const k = i + 1;
    const cls = k < W.stage ? "done" : k === W.stage ? "current" : "";
    return h("div", { class: `stage ${cls}`, role: "listitem", "aria-current": k === W.stage ? "step" : null },
      h("span", { class: "n" }, k < W.stage ? icon("check") : String(k)),
      h("span", { class: "tx" }, h("b", null, t(n)), h("small", null, t(sub))));
  }));
}

function stage1(W) {
  W.stage = 1;
  drawStages(W);
  const { sheet } = W;
  const src = W.sources[0];
  const body = fill(sheet.body);
  // what is moving
  add(body, h("div", { class: "src" }, sq(src.format),
    h("div", { class: "txt" }, h("div", { class: "nm" }, W.sources.length > 1 ? t("batch_title", { n: W.sources.length }) : itemTitle(src)), h("div", { class: "sub" }, W.sources.length > 1 ? W.sources.map((s) => itemTitle(s)).join(", ") : rowSub(src))),
    statusPill(itemKey(src), true)));
  for (const s of W.sources) {
    const save = S.details.get(itemKey(s))?.data?.save;
    if (!save || save.slots.length < 2) continue;
    const set = W.slots.get(itemKey(s));
    add(body, h("div", { class: "subsec" }, h("div", { class: "cap" }, W.sources.length > 1 ? `${t("slots_to_copy")}: ${itemTitle(s)}` : t("slots_to_copy")),
      h("div", { class: "slotpick" }, save.slots.map((sl) => h("label", null,
        h("input", { type: "checkbox", checked: set.has(sl.name), onchange: (e) => { e.target.checked ? set.add(sl.name) : set.delete(sl.name); next.disabled = !ready(); } }),
        sl.name, h("small", null, bytes(sl.size)))))));
  }
  // where to: recommended first, the rest below
  const rec = recommended(src);
  const writable = (S.info?.formats || []).filter((f) => f.can_write);
  const destRow = (format, path, why, isRec) => {
    const on = W.target.format === format && (!isRec || W.target.path === path);
    return h("button", { class: "dest", type: "button", role: "radio", "aria-checked": String(on), onclick: () => { W.target = { format, path: path ?? suggestPath(format, src), options: {} }; stage1(W); } },
      h("span", { class: "rd" }), sq(format, "small"),
      h("span", { style: { minWidth: "0" } }, h("div", { class: "nm" }, fmtName(format)), h("div", { class: "ds" }, fmtDesc(format)), why ? h("div", { class: "why" }, why) : null));
  };
  add(body, h("div", { class: "subsec" }, h("div", { class: "cap" }, t("recommended")),
    h("div", { class: "dests", role: "radiogroup", "aria-label": t("recommended") }, rec.map((r) => destRow(r.format, r.path, r.why, true)))));
  const recFormats = new Set(rec.map((r) => r.format));
  const others = writable.filter((f) => !recFormats.has(f.id) && f.id !== src.format);
  const otherSelected = others.some((f) => f.id === W.target.format);
  const alt = h("div", { class: "dests alt", role: "radiogroup", "aria-label": t("alternatives") }, others.map((f) => destRow(f.id, null, null, false)));
  const altBox = h("details", { class: "more", open: otherSelected || null }, h("summary", null, t("alternatives_n", { n: others.length })), alt);
  add(body, h("div", { class: "subsec" }, altBox));
  // the folder
  const pathInput = h("input", { class: "in mono", value: W.target.path, "aria-label": t("target_folder"), oninput: (e) => { W.target.path = e.target.value; next.disabled = !ready(); } });
  const fmtInfo = writable.find((f) => f.id === W.target.format);
  add(body, h("label", { class: "field" }, h("span", null, t("target_folder")),
    h("div", { class: "input-row" }, pathInput, h("button", { class: "b", type: "button", onclick: () => chooseFolder(t("target_folder"), (p) => { W.target.path = W.target.format === "sbif" ? join(p, "save.sbif") : p; stage1(W); }) }, icon("folder"), t("browse"))),
    fmtInfo?.target_hint ? h("span", { class: "hint" }, sentence(fmtInfo.target_hint)) : null,
    W.target.format === "scarlett" && !titleIdOf(src) && !W.target.path ? h("span", { class: "hint" }, t("need_xbox_id")) : null));
  const opts = optionsFor(W.target.format, W);
  if (opts.length) add(body, h("details", { class: "more", open: Object.values(W.target.options).some(Boolean) || null }, h("summary", null, t("layout_options")), opts));

  const ready = () => W.target.path.trim().length > 0 && [...W.slots.values()].every((s, i) => s.size > 0 || !(S.details.get(itemKey(W.sources[i]))?.data?.save?.slots?.length));
  const next = h("button", { class: "b main", type: "button", onclick: () => stage2(W) }, t("next_review"), icon("arrow"));
  next.disabled = !ready();
  fill(sheet.foot, h("span", { class: "hint" }, h("kbd", null, "Ctrl Enter"), " ", t("to_continue")), h("button", { class: "b", type: "button", onclick: sheet.close }, t("cancel")), next);
}

function optionField(W, key, label, hint, placeholder) {
  const input = h("input", { class: "in mono", value: W.target.options[key] || "", placeholder: placeholder || "", oninput: (e) => { W.target.options[key] = e.target.value.trim(); } });
  return h("label", { class: "field" }, h("span", null, label), input, hint ? h("span", { class: "hint" }, hint) : null);
}

function optionsFor(format, W) {
  const src = W.sources[0];
  const d = S.details.get(itemKey(src))?.data;
  switch (format) {
    case "scarlett":
    case "leonida-d3d12":
    case "xcl":
      return [optionField(W, "scid", t("opt_scid"), t("opt_scid_hint"), "default")];
    case "ps5-folder": {
      if (!W.target.options.title_id && d?.save?.title?.ps_title_id) W.target.options.title_id = d.save.title.ps_title_id;
      const layout = h("select", { class: "in", onchange: (e) => { W.target.options.layout = e.target.value === "flat" ? "flat" : ""; } },
        h("option", { value: "", selected: W.target.options.layout !== "flat" }, t("layout_title")),
        h("option", { value: "flat", selected: W.target.options.layout === "flat" }, t("layout_flat")));
      return [
        optionField(W, "title_id", t("opt_title_id"), t("opt_title_id_hint"), "PPSA01234"),
        optionField(W, "account_id", t("opt_account_id"), t("opt_account_id_hint"), "0000000000000000"),
        h("label", { class: "field" }, h("span", null, t("opt_layout")), layout),
      ];
    }
    case "wgs":
      return [optionField(W, "package", t("opt_package"), t("opt_package_hint"), "Publisher.Game_xxxxxxxxxxxxx!App")];
    default:
      return [];
  }
}

function requestFor(W, src) {
  const key = itemKey(src);
  const save = S.details.get(key)?.data?.save;
  const chosen = W.slots.get(key);
  const all = (save?.slots || []).map((s) => s.name);
  const renames = W.sources.length === 1 ? [...W.renames.entries()].map(([from, to]) => ({ from, to })) : [];
  return {
    source: src.root,
    source_format: src.format,
    target: { format: W.target.format, path: W.target.path.trim(), options: W.target.options },
    slots: chosen && chosen.size !== all.length ? [...chosen] : null,
    renames,
    overwrite: W.overwrite,
    backup: W.backup,
    verify: W.verify,
    dry_run: W.dry,
  };
}

async function stage2(W) {
  W.stage = 2;
  drawStages(W);
  const { sheet } = W;
  fill(sheet.body, h("p", { class: "muted" }, h("span", { class: "spin" }), "  ", t("plan_loading")));
  fill(sheet.foot);
  W.previews = [];
  for (const src of W.sources) {
    try {
      W.previews.push({ src, data: await api("/api/preview", requestFor(W, src)) });
    } catch (e) {
      W.previews.push({ src, error: e });
    }
  }
  if (W.stage === 2) renderStage2(W);
}

function renderStage2(W) {
  const { sheet } = W;
  const body = fill(sheet.body);
  let existing = 0;
  let blocked = false;
  let created = 0;
  let files = 0;
  const allNotes = [];
  for (const p of W.previews) {
    if (p.error) {
      blocked = true;
      continue;
    }
    if (p.data.plan?.error) blocked = true;
    existing += p.data.plan?.existing_slots?.length || 0;
    created += p.data.slots?.length || 0;
    files += (p.data.plan?.creates?.length || 0) + (p.data.plan?.touches?.length || 0);
    allNotes.push(...(p.data.notes || []));
  }
  add(body, h("div", { class: "summary-grid" },
    h("div", { class: "stat" }, h("b", null, String(created)), h("span", null, tn("will_write", created))),
    h("div", { class: "stat" + (existing ? " warn" : "") }, h("b", null, String(existing)), h("span", null, tn("will_replace_n", existing))),
    h("div", { class: "stat" }, h("b", null, String(files)), h("span", null, tn("paths_touched", files)))));

  for (const p of W.previews) {
    const head = W.sources.length > 1 ? h("div", { class: "cap", style: { marginTop: "16px" } }, itemTitle(p.src)) : null;
    if (p.error) {
      add(body, head, noteGroups([p.error.body || { message: p.error.message, severity: "error" }], null));
      continue;
    }
    const d = p.data;
    const rows = d.slots.map((s) => {
      const cell = W.sources.length === 1
        ? h("input", { class: "in mono", value: s.to, "aria-label": `${t("to")}: ${s.from}`, onchange: (e) => {
            const v = e.target.value.trim();
            if (v && v !== s.from) W.renames.set(s.from, v);
            else W.renames.delete(s.from);
            stage2(W);
          } })
        : h("span", { class: "mono" }, s.to);
      return h("tr", null, h("td", { class: "from" }, s.from), h("td", { class: "arrow", "aria-hidden": "true" }, "→"), h("td", null, cell), h("td", { class: "r" }, bytes(s.size)));
    });
    add(body, head, h("div", { class: "subsec" }, h("div", { class: "cap" }, t("mapping")),
      W.sources.length === 1 ? h("p", { class: "hint", style: { marginTop: "6px" } }, t("mapping_hint")) : null,
      h("table", { class: "map" }, h("tbody", null, rows))));
    if (d.plan?.error) add(body, noteGroups([d.plan.error], null));
    W.lastCli = d.cli;
  }
  if (existing) {
    add(body, h("div", { class: "callout" }, icon("warning"), h("div", null,
      h("b", null, tn("existing_warn", existing)),
      h("label", { class: "switch", style: { borderTop: "0", padding: "6px 0 0" } },
        h("span", { class: "k" }, h("b", null, tn("replace_existing", existing)), h("small", null, t("replace_existing_hint"))),
        h("input", { type: "checkbox", role: "switch", checked: W.overwrite, onchange: (e) => { W.overwrite = e.target.checked; go2.disabled = !ready(); } })))));
  }
  const notes = allNotes.filter((n, i, a) => a.findIndex((x) => x.code === n.code && x.message === n.message) === i);
  if (notes.length) add(body, h("div", { class: "subsec" }, h("div", { class: "cap" }, t("findings")), h("div", { style: { marginTop: "8px" } }, noteGroups(notes, null))));
  // Once, before the first conversion: what moving a save cannot carry over.
  if (!prefs().risks_seen) {
    const box = h("div", { class: "callout info", role: "note" }, icon("info"), h("div", null,
      h("b", null, t("risks_title")),
      h("ul", { class: "risks" }, h("li", null, t("risk_online")), h("li", null, t("risk_trophies")), h("li", null, t("risk_game"))),
      h("button", { class: "b small", type: "button", onclick: () => { prefs().risks_seen = true; savePrefs(); box.remove(); } }, t("risks_ok"))));
    add(body, box);
  }
  const sw = (label, sub, value, on) => h("label", { class: "switch" }, h("span", { class: "k" }, h("b", null, label), sub ? h("small", null, sub) : null), h("input", { type: "checkbox", role: "switch", checked: value, onchange: (e) => on(e.target.checked) }));
  add(body, h("div", { class: "subsec" }, h("div", { class: "cap" }, t("options")), h("div", { class: "toggles" },
    sw(t("backup_first"), t("backup_first_sub"), W.backup, (v) => (W.backup = v)),
    sw(t("verify_after"), t("verify_after_sub"), W.verify, (v) => (W.verify = v)),
    sw(t("dry_run"), t("dry_run_sub"), W.dry, (v) => { W.dry = v; go2.lastChild.textContent = v ? t("start_dry") : t("start"); go2.disabled = !ready(); }))));
  const tech = [];
  for (const p of W.previews) {
    const d = p.data;
    if (!d) continue;
    if (d.plan?.creates?.length) tech.push(h("div", { class: "cap", style: { marginTop: "10px" } }, t("will_create")), h("div", { class: "pre" }, d.plan.creates.join("\n")));
    if (d.plan?.touches?.length) tech.push(h("div", { class: "cap", style: { marginTop: "10px" } }, t("will_replace")), h("div", { class: "pre" }, d.plan.touches.join("\n")));
  }
  if (W.lastCli) {
    S.lastCli = W.lastCli;
    tech.push(h("div", { class: "cap", style: { marginTop: "10px" } }, t("cli_equiv")), h("div", { class: "pre" }, W.lastCli));
  }
  if (tech.length) add(body, h("details", { class: "more" }, h("summary", null, t("technical")), tech));

  const ready = () => !blocked && (W.dry || !existing || W.overwrite);
  const go2 = h("button", { class: "b main", type: "button", onclick: () => stage3(W) }, icon("play"), h("span", null, W.dry ? t("start_dry") : t("start")));
  go2.disabled = !ready();
  fill(sheet.foot, h("button", { class: "b ghost left", type: "button", onclick: () => stage1(W) }, icon("back"), t("back")), h("button", { class: "b", type: "button", onclick: sheet.close }, t("cancel")), go2);
}

async function stage3(W) {
  W.stage = 3;
  drawStages(W);
  const { sheet } = W;
  const fillEl = h("div", { class: "fill" });
  const stops = STAGES.map((s) => h("div", { class: "stop", "data-stage": s }, h("i"), t(`stage_${s}`)));
  const track = h("div", { class: "track", role: "progressbar", "aria-valuemin": "0", "aria-valuemax": String(STAGES.length), "aria-valuenow": "0", "aria-label": t("stage3") }, h("div", { class: "rail" }, fillEl), h("div", { class: "stops" }, stops));
  const log = h("ul", { class: "log", "aria-live": "polite" });
  const meter = h("p", { class: "muted num meter" });
  const resultBox = h("div");
  fill(sheet.body,
    h("p", { class: "muted" }, t("convert_from", { from: W.sources.length > 1 ? tn("n_saves", W.sources.length) : fmtName(W.sources[0].format), to: fmtName(W.target.format) })),
    track,
    meter,
    h("details", { class: "more" }, h("summary", null, t("show_log")), log),
    resultBox);
  fill(sheet.foot, h("button", { class: "b", type: "button", disabled: true }, h("span", { class: "spin" }), t("working")));
  S.busy = t("converting");
  renderStatus();
  const reqs = W.sources.map((s) => requestFor(W, s));
  let job;
  try {
    job = await api("/api/convert", reqs.length === 1 ? reqs[0] : { batch: reqs });
  } catch (e) {
    S.busy = null;
    showResult(W, resultBox, track, { state: "failed", results: [{ ok: false, error: e.body }] });
    return;
  }
  let since = 0;
  const reached = new Set();
  const moveTo = (stage, failed) => {
    const i = STAGES.indexOf(stage);
    if (i < 0) return;
    stops.forEach((p, k) => {
      p.classList.toggle("done", k < i);
      p.classList.toggle("active", k === i && !failed);
      p.classList.toggle("failed", k === i && !!failed);
    });
    fillEl.style.width = `${((i + 0.5) / STAGES.length) * 100}%`;
    track.setAttribute("aria-valuenow", String(i + 1));
  };
  const show = (ev) => {
    const prefix = W.sources.length > 1 ? `${(ev.item ?? 0) + 1}/${W.sources.length}  ` : "";
    if (ev.type === "stage") {
      reached.add(ev.id);
      moveTo(ev.id);
      add(log, h("li", null, prefix + ev.label));
    } else if (ev.type === "detail") {
      add(log, h("li", null, prefix + ev.text));
    } else if (ev.type === "note") {
      const [msg] = errText(ev.note.code, ev.note.message);
      add(log, h("li", { class: ev.note.severity }, `${prefix}${ev.note.code}: ${sentence(msg)}`));
    }
    log.scrollTop = log.scrollHeight;
  };
  const finish = (st) => {
    stops.forEach((p) => { if (!reached.has(p.dataset.stage)) p.classList.add("skipped"); });
    if (st.state === "done") {
      stops.forEach((p) => { p.classList.remove("active"); if (reached.has(p.dataset.stage)) p.classList.add("done"); });
      fillEl.style.width = "100%";
      track.setAttribute("aria-valuenow", String(STAGES.length));
    } else moveTo([...reached].pop() || "detect", true);
    S.busy = null;
    renderStatus();
    showResult(W, resultBox, track, st);
  };
  // The track follows the job: each stage as it starts, and within the
  // write stage the bytes written so far (not a timer).
  const writeAt = STAGES.indexOf("write");
  let lastBytes = null;
  const setBytes = (p) => {
    if (!p || !p.total) return;
    lastBytes = p;
    if (![...reached].includes("write") || reached.has("verify")) return;
    const f = Math.min(1, p.done / p.total);
    fillEl.style.width = `${((writeAt + f) / STAGES.length) * 100}%`;
    meter.textContent = t("bytes_written", { done: bytes(p.done), total: bytes(p.total) });
    track.setAttribute("aria-valuetext", meter.textContent);
  };
  const poll = async () => {
    let st;
    try {
      st = await api(`/api/job?id=${encodeURIComponent(job.job)}&since=${since}`);
    } catch {
      setTimeout(poll, 800);
      return;
    }
    since += st.events.length;
    for (const ev of st.events) show(ev);
    setBytes(st.progress);
    if (st.state === "running") {
      setTimeout(poll, 250);
      return;
    }
    if (lastBytes?.total) meter.textContent = t("bytes_done", { total: bytes(lastBytes.total) });
    else meter.hidden = true;
    finish(st);
  };
  poll();
}

function showResult(W, box, track, st) {
  const results = st.results || [];
  const oks = results.filter((r) => r.ok);
  const allOk = results.length > 0 && oks.length === results.length;
  track.classList.add(allOk ? "finished" : "failed");
  const { sheet } = W;
  const first = oks[0]?.report;
  const dry = first?.dry_run;
  const headline = allOk ? (dry ? t("result_dry") : t("result_ok")) : oks.length ? t("result_partial", { ok: oks.length, n: results.length }) : t("result_bad");
  const sub = allOk ? (dry ? t("result_dry_sub") : t("result_ok_sub", { to: fmtName(W.target.format) })) : t("result_bad_sub");
  const parts = [h("div", { class: "rh" }, h("span", { class: "badge" }, icon(allOk ? "check" : "error")), h("div", null, h("h3", null, headline), h("p", null, sub)))];
  for (const r of results) {
    if (r.ok) {
      const rep = r.report;
      parts.push(h("dl", null,
        W.sources.length > 1 ? [h("dt", null, t("source")), h("dd", null, rep.source_path)] : null,
        h("dt", null, t("written_to")), h("dd", null, rep.plan?.readback_root || rep.target_path),
        rep.backup_dir ? [h("dt", null, t("backup_at")), h("dd", null, rep.backup_dir)] : null,
        dry ? null : [h("dt", null, t("verification")), h("dd", null, rep.verified === true ? t("verified_yes") : rep.verified === false ? t("verified_no") : t("verified_skip"))],
        rep.readback_hash ? [h("dt", null, t("sem_hash")), h("dd", null, rep.readback_hash.slice(0, 32))] : null));
    } else {
      const e = r.error || {};
      parts.push(noteGroups([{ ...e, severity: e.severity || "error" }], null));
      if (e.context?.backup) parts.push(h("div", null, h("button", { class: "b small", type: "button", onclick: () => restoreBackup(e.context.backup) }, icon("backups"), t("restore_backup"))));
    }
  }
  fill(box, h("div", { class: "result " + (allOk ? "ok" : "bad"), role: "alert" }, parts));
  const done = h("button", { class: "b main", type: "button", onclick: () => { sheet.close(); scan(true); for (const s of W.sources) loadDetails(s, true); } }, t("done"));
  fill(sheet.foot,
    first ? h("button", { class: "b ghost left", type: "button", onclick: () => reveal(first.plan?.readback_root || first.target_path) }, icon("reveal"), t("open_folder")) : null,
    h("button", { class: "b", type: "button", onclick: () => { W.overwrite = false; stage1(W); } }, t("convert_another")),
    done);
  setStatus(allOk ? (dry ? t("result_dry") : t("status_converted", { to: fmtName(W.target.format) })) : t("result_bad"), allOk ? null : "err");
  done.focus();
}

/* ───────────────────────────── folders */

async function chooseFolder(title, cb) {
  title = String(title || t("folder_browser")).replace(/…$/, "");
  if (S.info?.can_pick_folder) {
    try {
      const r = await api("/api/pick-folder", { title });
      if (r.supported) {
        if (r.path) cb(r.path);
        return;
      }
    } catch {
      /* fall back to the built-in browser */
    }
  }
  openFolderBrowser(title, cb);
}

function openFolderBrowser(title, cb) {
  let current = null;
  const pathInput = h("input", { class: "in mono", "aria-label": t("target_folder"), onkeydown: (e) => { if (e.key === "Enter") goTo(pathInput.value); } });
  const list = h("div", { class: "fb-list", role: "list" });
  const found = h("div", { class: "fb-found", "aria-live": "polite" });
  const use = h("button", { class: "b main", type: "button", disabled: true, onclick: () => { sheet.close(); cb(current); } }, t("use_folder"));
  const up = h("button", { class: "b", type: "button", "aria-label": t("up"), onclick: () => goTo(parentOf) }, icon("back"), t("up"));
  let parentOf = null;
  let latest = 0;
  const goTo = async (path) => {
    const mine = ++latest;
    const typed = pathInput.value;
    try {
      const r = await api("/api/list-dir", path ? { path } : {});
      if (mine !== latest) return; // a later request (typed path, click) wins over the first listing
      current = r.path;
      parentOf = r.parent;
      // don't wipe a path typed while this listing was on its way
      if (pathInput.value === typed) pathInput.value = r.path || "";
      use.disabled = !r.path;
      up.disabled = !r.path;
      fill(list, r.entries.filter((e) => e.kind !== "file").map((e) => h("button", { type: "button", role: "listitem", onclick: () => goTo(e.path) }, icon(e.kind === "drive" ? "drive" : "folder"), h("span", { class: "ellipsis" }, e.name))));
      const det = r.detections || [];
      found.textContent = det.length ? t("found_here", { label: det[0].label }) : "";
    } catch (e) {
      errToast(e);
    }
  };
  const sheet = openSheet({ title });
  fill(sheet.body, h("div", { class: "fb-path" }, up, pathInput), list, found);
  fill(sheet.foot, h("button", { class: "b", type: "button", onclick: () => sheet.close() }, t("cancel")), use);
  goTo(null);
}

/* ───────────────────────────── keys */

async function refreshKeys() {
  S.keys = await api("/api/keys", { action: "status" });
  refreshBar();
  renderStatus();
}

function openKeys() {
  const sheet = openSheet({ title: t("keys") });
  const render = () => {
    const k = S.keys || { keys: [] };
    const fields = new Map();
    const rows = (k.keys || []).map((x) => {
      const input = h("input", { class: "in mono", placeholder: t("key_hex"), "aria-label": t(`k_${x.name}`), autocomplete: "off", spellcheck: "false" });
      fields.set(x.name, input);
      return h("li", { class: x.loaded ? "on" : "" },
        h("span", { class: "mk", "aria-hidden": "true" }, x.loaded ? "✓" : "–"),
        h("div", null, h("div", { class: "name" }, t(`k_${x.name}`)), h("div", { class: "purpose" }, x.purpose), x.fingerprint ? h("div", { class: "fp" }, t("fingerprint", { fp: x.fingerprint })) : null, input));
    });
    const pass = h("input", { class: "in mono", type: "password", placeholder: k.passcode_loaded ? "••••••••" : "", autocomplete: "off" });
    const paste = h("textarea", { class: "in", placeholder: '{"ps": {"pfs_ekpfs": "…"}}', spellcheck: "false", "aria-label": t("keys_paste") });
    fill(sheet.body,
      h("p", { class: "legal" }, t("keys_intro")),
      h("div", { class: "field" }, h("span", null, t("keys_load_title")), h("div", { class: "input-row" },
        h("button", { class: "b", type: "button", onclick: () => openFilePrompt(async (path) => act({ action: "load_file", path }, t("keys_saved"))) }, icon("file"), t("keys_load_file")))),
      h("label", { class: "field" }, h("span", null, t("keys_paste")), paste),
      h("ul", { class: "keys" }, rows),
      k.vaults?.length ? h("div", { class: "field" }, h("span", null, t("vaults")), h("ul", { class: "list-plain" }, k.vaults.map((v) => h("li", null, h("span", { class: "grow" }, v.name), h("span", { class: "mono" }, v.fingerprint))))) : null,
      h("label", { class: "field" }, h("span", null, t("passcode")), pass, h("span", { class: "hint" }, t("passcode_hint"))),
      k.can_remember ? h("div", { class: "toggles", style: { marginTop: "14px" } }, h("label", { class: "switch" },
        h("span", { class: "k" }, h("b", null, t("keys_remember")), h("small", null, t("keys_remember_hint"))),
        h("input", { type: "checkbox", role: "switch", checked: !!k.remembered, onchange: (e) => act({ action: e.target.checked ? "remember" : "forget" }, e.target.checked ? t("keys_remembered") : null) }))) : null);
    const apply = h("button", { class: "b main", type: "button", onclick: async () => {
      try {
        if (paste.value.trim()) await api("/api/keys", { action: "load_json", text: paste.value });
        const typed = {};
        for (const [name, input] of fields) if (input.value.trim()) typed[name] = input.value.trim();
        if (Object.keys(typed).length) await api("/api/keys", { action: "set", fields: typed });
        if (pass.value) await api("/api/keys", { action: "passcode", passcode: pass.value });
        await afterKeys(t("keys_saved"));
      } catch (e) {
        errToast(e);
      }
    } }, t("keys_apply"));
    fill(sheet.foot, h("button", { class: "b danger left", type: "button", onclick: () => act({ action: "clear" }, t("keys_cleared")) }, t("keys_clear")), h("button", { class: "b", type: "button", onclick: sheet.close }, t("close")), apply);
  };
  const afterKeys = async (msg) => {
    await refreshKeys();
    S.details.clear();
    if (S.page === "library") {
      renderLibrary();
      renderDetails();
    }
    render();
    if (msg) toast(msg);
  };
  const act = async (body, msg) => {
    try {
      await api("/api/keys", body);
      await afterKeys(msg);
    } catch (e) {
      errToast(e);
    }
  };
  render();
}

function openFilePrompt(cb) {
  const input = h("input", { class: "in mono", placeholder: "C:\\…\\keys.json", autofocus: true });
  const sheet = openSheet({ title: t("keys_load_file") });
  fill(sheet.body, h("label", { class: "field" }, h("span", null, "keys.json"), h("div", { class: "input-row" }, input, h("button", { class: "b", type: "button", onclick: () => chooseFolder(t("browse"), (p) => { input.value = join(p, "keys.json"); }) }, icon("folder"), t("browse")))));
  fill(sheet.foot, h("button", { class: "b", type: "button", onclick: () => sheet.close() }, t("cancel")), h("button", { class: "b main", type: "button", onclick: () => { sheet.close(); cb(input.value.trim()); } }, t("keys_apply")));
}

/* ───────────────────────────── backups page */

async function renderBackupsPage(page) {
  const inner = h("div", { class: "bk-in" }, h("h1", null, t("tab_backups")), h("p", { class: "muted" }, t("backups_intro")), h("p", { class: "muted" }, h("span", { class: "spin" })));
  fill(page, h("div", { class: "bk" }, inner));
  let list = [];
  try {
    list = await api("/api/backups");
  } catch (e) {
    errToast(e);
  }
  if (S.page !== "backups") return;
  fill(inner, h("h1", null, t("tab_backups")), h("p", { class: "muted" }, t("backups_intro")),
    list.length ? h("div", { class: "bk-list" }, list.map((b) => h("div", { class: "bk-row" },
      sq(b.target_format, "small"),
      h("div", { style: { minWidth: "0" } },
        h("div", { class: "nm" }, `${when(Date.parse(b.created) / 1000)}  `, h("span", { class: "muted" }, fmtName(b.target_format))),
        h("div", { class: "sub", title: (b.entries || []).map((e) => e.original).join("\n") }, tn("items", (b.entries || []).length), ": ", (b.entries || []).map((e) => e.original).join(", "))),
      h("div", { class: "acts" },
        h("button", { class: "b small", type: "button", onclick: () => reveal(b.path) }, icon("reveal"), t("reveal_short")),
        h("button", { class: "b small", type: "button", onclick: async () => { await restoreBackup(b.path); renderBackupsPage(page); } }, icon("backups"), t("restore")))))) :
      h("div", { class: "drop" }, icon("backups"), h("b", null, t("backups_empty")), h("small", null, t("backups_empty_sub"))));
}

async function restoreBackup(path) {
  if (!window.confirm(t("restore_confirm"))) return;
  try {
    const r = await api("/api/restore", { path });
    toast(t("restored", { n: r.restored.length }));
    S.details.clear();
    scan(true);
  } catch (e) {
    errToast(e);
  }
}

/* ───────────────────────────── settings */

function openSettings() {
  const st = JSON.parse(JSON.stringify(S.settings || {}));
  const sheet = openSheet({ title: t("settings") });
  const seg = (key, choices) => h("div", { class: "seg", role: "radiogroup" }, choices.map(([v, label]) => {
    const b = h("button", { type: "button", role: "radio", "aria-pressed": String(st[key] === v), "aria-checked": String(st[key] === v), onclick: () => { st[key] = v; for (const x of b.parentNode.children) { x.setAttribute("aria-pressed", String(x === b)); x.setAttribute("aria-checked", String(x === b)); } } }, label);
    return b;
  }));
  const listEditor = (key) => {
    const ul = h("ul", { class: "list-plain" });
    const draw = () => fill(ul, (st[key] || []).map((p, i) => h("li", null, h("span", { class: "grow", title: p }, p), h("button", { class: "ib small", type: "button", "aria-label": t("remove"), "data-tip": t("remove"), onclick: () => { st[key].splice(i, 1); draw(); } }, icon("x")))));
    draw();
    return h("div", { style: { display: "grid", gap: "6px" } }, ul, h("div", null, h("button", { class: "b small", type: "button", onclick: () => chooseFolder(t("add"), (p) => { st[key] = [...new Set([...(st[key] || []), p])]; draw(); }) }, icon("plus"), t("add"))));
  };
  const depth = h("input", { class: "in", type: "number", "aria-label": t("scan_depth"), min: "1", max: "6", value: st.scan_depth || 3, style: { width: "90px" }, onchange: (e) => (st.scan_depth = Number(e.target.value)) });
  fill(sheet.body,
    h("div", { class: "form-row" }, h("span", null, h("b", null, t("language"))), seg("language", LANGS)),
    h("div", { class: "form-row" }, h("span", null, h("b", null, t("theme"))), seg("theme", [["dark", t("theme_dark")], ["light", t("theme_light")], ["system", t("theme_system")]])),
    h("div", { class: "form-row" }, h("span", null, h("b", null, t("watch_folders")), h("small", null, t("watch_hint"))), listEditor("watch_folders")),
    h("div", { class: "form-row" }, h("span", null, h("b", null, t("anyps5_games")), h("small", null, t("anyps5_hint"))), listEditor("anyps5_games")),
    h("div", { class: "form-row" }, h("span", null, h("b", null, t("scan_depth")), h("small", null, t("scan_depth_hint"))), depth),
    h("div", { class: "form-row" }, h("span", null, h("b", null, t("profiles")), h("small", null, t("profiles_hint"))), profilesBox()));
  fill(sheet.foot, h("button", { class: "b", type: "button", onclick: sheet.close }, t("cancel")), h("button", { class: "b main", type: "button", onclick: async () => {
    sheet.close();
    await saveSettings(st);
    scan(true);
  } }, t("save")));
}

/** Settings: the game profiles SaveBridge knows, and any it had to skip. */
function profilesBox() {
  const all = S.info?.profiles || [];
  const problems = S.info?.profile_problems || [];
  const yours = all.filter((p) => p.source === "yours");
  return h("div", { style: { display: "grid", gap: "6px" } },
    h("p", { class: "muted" }, t("profiles_count", { builtin: all.length - yours.length, yours: yours.length })),
    yours.length ? h("ul", { class: "list-plain" }, yours.map((p) => h("li", null, h("span", { class: "grow" }, p.name), h("span", { class: "muted num" }, [...(p.ps?.title_ids || []), p.xbox?.title_id].filter(Boolean).join(", "))))) : null,
    problems.length ? h("ul", { class: "notes-plain" }, problems.map((pr) => h("li", { class: "note warning" }, h("span", { class: "ic" }, icon("warning")), h("div", null, h("b", null, baseName(pr.path)), h("div", { class: "fix" }, pr.reason))))) : null,
    h("div", null, h("button", { class: "b small", type: "button", onclick: () => api("/api/profiles/folder", {}).catch(errToast) }, icon("folder"), t("profiles_open"))));
}

/* ───────────────────────────── expert workspace */

function openExpert(key, tab, file) {
  if (key) S.xp.key = key;
  if (tab) S.xp.tab = tab;
  if (file) {
    S.xp.file = file;
    S.xp.offset = 0;
    S.xp.sel = 0;
    S.xp.page = null;
  }
  if (S.page !== "expert") {
    S.page = "expert";
    refreshBar();
  }
  renderExpertPage($("#page"));
}

/** The files of a save as the expert tree lists them. */
function xpFiles(it) {
  const data = S.details.get(itemKey(it))?.data;
  const out = [];
  for (const slot of data?.save?.slots || []) {
    for (const b of slot.blobs) out.push({ slot: slot.name, blob: b.name, system: false, size: b.size });
    for (const b of slot.system) out.push({ slot: slot.name, blob: b.name, system: true, size: b.size });
  }
  for (const img of data?.pfs_images || []) if (img.image) out.push({ raw: true, path: img.image, slot: t("raw_images"), blob: baseName(img.image), size: img.size });
  return out;
}
const sameFile = (a, b) => a && b && !!a.raw === !!b.raw && a.slot === b.slot && a.blob === b.blob && !!a.system === !!b.system;

function renderExpertPage(page) {
  if (!page) return;
  if (!S.xp.key || !itemByKey(S.xp.key)) S.xp.key = S.selected[0] || (S.items[0] && itemKey(S.items[0])) || null;
  const it = S.xp.key && itemByKey(S.xp.key);
  if (it && !S.details.has(S.xp.key)) loadDetails(it);
  const files = it ? xpFiles(it) : [];
  if (it && !files.some((f) => sameFile(f, S.xp.file))) {
    S.xp.file = files[0] || null;
    S.xp.offset = 0;
    S.xp.sel = 0;
    S.xp.page = null;
  }
  // left: which save, which file
  const picker = h("select", { class: "in", "aria-label": t("xp_save"), onchange: (e) => { S.xp.key = e.target.value; S.xp.file = null; renderExpertPage(page); } },
    S.items.map((x) => h("option", { value: itemKey(x), selected: itemKey(x) === S.xp.key }, `${itemTitle(x)}  (${fmtName(x.format)})`)));
  const filterIn = h("input", { class: "in", type: "search", placeholder: t("xp_filter"), "aria-label": t("xp_filter"), value: S.xp.filter, oninput: (e) => { S.xp.filter = e.target.value; drawTree(); } });
  const tree = h("div", { class: "tree", role: "tree", "aria-label": t("xp_files") });
  const drawTree = () => {
    if (!it) return fill(tree, h("div", { class: "empty" }, t("hex_none")));
    const d = S.details.get(S.xp.key);
    if (!d || d.loading) return fill(tree, h("div", { class: "empty" }, h("span", { class: "spin" })));
    const q = S.xp.filter.trim().toLowerCase();
    const list = files.filter((f) => !q || `${f.slot} ${f.blob}`.toLowerCase().includes(q));
    if (!list.length) return fill(tree, h("div", { class: "empty" }, t(files.length ? "no_match" : "xp_no_files")));
    const bySlot = new Map();
    for (const f of list) bySlot.set(f.slot, [...(bySlot.get(f.slot) || []), f]);
    fill(tree, [...bySlot.entries()].map(([slot, fs]) => [
      h("div", { class: "slot", role: "presentation" }, icon("folder"), slot),
      fs.map((f) => h("button", { class: "file", type: "button", role: "treeitem", "aria-selected": String(sameFile(f, S.xp.file)), title: f.blob, onclick: () => { S.xp.file = f; S.xp.offset = 0; S.xp.sel = 0; S.xp.page = null; renderExpertPage(page); } },
        icon(f.raw ? "drive" : "file"), h("span", { class: "nm" }, f.blob), h("small", null, f.size != null ? bytes(f.size) : ""))),
    ]));
  };
  drawTree();
  const nav = h("div", { class: "xp-nav" }, h("div", { class: "top" }, picker, h("label", { class: "search" }, icon("search"), filterIn)), tree);

  // right: compact header, tabs above the editor, the editor
  const head = h("div", { class: "xp-head" });
  const tabs = h("div", { class: "seg", role: "tablist", "aria-label": t("expert") },
    [["hex", "tab_hex", "hex"], ["cli", "tab_cli", "terminal"], ["sbif", "tab_sbif", "archive"], ["errors", "tab_errors", "list"], ["selftest", "tab_selftest", "shield"]].map(([id, label, ic]) =>
      h("button", { type: "button", role: "tab", "aria-selected": String(S.xp.tab === id), onclick: () => { S.xp.tab = id; renderExpertPage(page); } }, icon(ic), t(label))));
  const tools = h("div", { class: "tools" });
  const body = h("div", { class: "xp-body" });
  const main = h("div", { class: "xp-main" }, head, h("div", { class: "xp-tabs" }, tabs, tools), body);
  fill(page, splitPane("expert-nav", { def: 280, min: 200, max: 520 }, nav, main));
  drawXpHead(head, it);
  ({ hex: drawHexTab, cli: drawCliTab, sbif: drawSbifTab, errors: drawErrorsTab, selftest: drawSelftestTab }[S.xp.tab] || drawHexTab)(body, tools, it, head);
}

function drawXpHead(head, it, extra) {
  const f = S.xp.file;
  const pg = S.xp.page;
  fill(head,
    h("div", { class: "file" }, it ? sq(it.format, "small") : null, h("b", { title: f ? `${f.slot} / ${f.blob}` : "" }, f ? f.blob : it ? itemTitle(it) : t("expert")), f ? h("small", null, f.slot) : it ? h("small", null, fmtName(it.format)) : null),
    h("div", { class: "meta" },
      pg ? h("span", null, t("m_size"), h("b", null, bytes(pg.total))) : null,
      pg?.entropy != null ? h("span", { "data-tip": t("m_entropy"), "data-tip-sub": t("m_entropy_sub") }, t("m_entropy"), h("b", null, `${pg.entropy}`)) : null,
      pg?.payload ? h("span", null, t("m_payload"), h("b", null, pg.payload.kind)) : null,
      pg?.highlights?.length ? h("span", null, t("m_fields"), h("b", null, String(pg.highlights.length))) : null,
      extra || null));
}

/* hex view: pages of 4 KiB; most of the width; an inspector beside it */
const PAGE = 4096;

async function drawHexTab(body, tools, it, head) {
  const f = S.xp.file;
  if (!it || !f) {
    return fill(body, h("div", { class: "xp-empty" }, h("div", null, h("h2", null, t("xp_pick_title")), h("p", null, it ? t("xp_pick_body") : t("hex_none")))));
  }
  const gotoIn = h("input", { class: "in mono goto", placeholder: t("goto_ph"), "aria-label": t("goto"), "data-tip": t("goto"), "data-tip-sub": t("goto_sub"), onkeydown: (e) => {
    if (e.key !== "Enter") return;
    const v = e.target.value.trim();
    const n = /^0x/i.test(v) ? parseInt(v, 16) : /^[0-9a-f]+$/i.test(v) && /[a-f]/i.test(v) ? parseInt(v, 16) : parseInt(v, 10);
    if (Number.isFinite(n) && n >= 0) jump(n);
  } });
  const prev = h("button", { class: "ib small", type: "button", "aria-label": t("hex_prev"), "data-tip": t("hex_prev"), "data-kbd": "PgUp", onclick: () => jump(Math.max(0, S.xp.offset - PAGE)) }, icon("back"));
  const next = h("button", { class: "ib small", type: "button", "aria-label": t("hex_next"), "data-tip": t("hex_next"), "data-kbd": "PgDn", onclick: () => jump(S.xp.offset + PAGE) }, icon("chevron"));
  fill(tools, gotoIn, prev, next);
  const grid = h("div", { class: "hex", tabindex: "0", role: "grid", "aria-label": t("tab_hex") }, h("p", { class: "muted" }, h("span", { class: "spin" })));
  const foot = h("div", { class: "hex-foot" });
  const inspector = h("div", { class: "inspector" });
  fill(body, splitPane("expert-inspector", { def: 300, min: 220, max: 520, end: true }, h("div", { class: "hexwrap" }, grid, foot), inspector));
  const it2 = it;
  async function jump(offset) {
    const total = S.xp.page?.total;
    const target = total != null ? Math.min(offset, Math.max(0, total - 1)) : offset;
    const pageStart = Math.floor(target / PAGE) * PAGE;
    S.xp.sel = target;
    if (S.xp.page && S.xp.page.offset === pageStart && S.xp.page.forFile === S.xp.file) {
      selectByte(target, true);
      return;
    }
    S.xp.offset = pageStart;
    await load();
    selectByte(target, true);
  }
  async function load() {
    const req = f.raw
      ? { raw: true, path: f.path, offset: S.xp.offset, length: PAGE }
      : { path: it2.root, format: it2.format, slot: f.slot, blob: f.blob, system: f.system, offset: S.xp.offset, length: PAGE };
    try {
      const r = await api("/api/hex", req);
      if (S.xp.file !== f) return;
      r.forFile = f;
      r.bytes = new Uint8Array(r.rows.flatMap((row) => row.hex ? row.hex.split(" ").map((x) => parseInt(x, 16)) : []));
      if (r.offset === 0 || !S.xp.fieldsFor || S.xp.fieldsFor !== f) {
        if (r.offset === 0) {
          S.xp.fields = r.highlights || [];
          S.xp.fieldsFor = f;
        }
      }
      r.highlights = S.xp.fieldsFor === f ? S.xp.fields : r.highlights || [];
      S.xp.page = r;
      drawGrid();
      drawXpHead(head, it2);
    } catch (e) {
      fill(grid, h("p", { class: "err" }, sentence(e.body?.message || e.message)));
    }
  }
  const fieldAt = (off) => (S.xp.page?.highlights || []).find((x) => off >= x.offset && off < x.offset + x.length);
  function drawGrid() {
    const pg = S.xp.page;
    const rows = [];
    for (const row of pg.rows) {
      const vals = row.hex ? row.hex.split(" ") : [];
      const bytesEl = h("span", { class: "bytes" });
      const asc = h("span", { class: "asc" });
      vals.forEach((hx, i) => {
        const off = row.offset + i;
        const hl = fieldAt(off);
        bytesEl.append(h("span", { class: `by${hx === "00" ? " z" : ""}${i === 7 ? " gap" : ""}${hl ? " hl" : ""}`, "data-off": String(off), title: hl ? hl.label : null }, hx));
        const c = row.ascii[i] || ".";
        asc.append(h("span", { class: `ch${c === "." ? " dot" : ""}${hl ? " hl" : ""}`, "data-off": String(off) }, c));
      });
      rows.push(h("div", { class: "hex-row", role: "row" }, h("span", { class: "off" }, row.offset.toString(16).toUpperCase().padStart(8, "0")), bytesEl, asc));
    }
    fill(grid, rows.length ? rows : h("p", { class: "muted" }, t("hex_end")));
    const end = Math.min(pg.offset + PAGE, pg.total);
    fill(foot, h("span", null, `${hex8(pg.offset)} – ${hex8(Math.max(pg.offset, end - 1))}`), h("span", null, t("hex_of", { total: bytes(pg.total) })), h("span", { class: "grow" }), h("span", null, t("hex_keys")));
    prev.disabled = pg.offset === 0;
    next.disabled = end >= pg.total;
    selectByte(S.xp.sel ?? pg.offset, false);
  }
  function selectByte(off, scroll) {
    const pg = S.xp.page;
    if (!pg) return;
    off = clamp(off, pg.offset, Math.max(pg.offset, Math.min(pg.total, pg.offset + PAGE) - 1));
    S.xp.sel = off;
    grid.querySelectorAll(".sel").forEach((x) => x.classList.remove("sel"));
    const els = grid.querySelectorAll(`[data-off="${off}"]`);
    els.forEach((x) => x.classList.add("sel"));
    if (scroll) els[0]?.scrollIntoView({ block: "nearest" });
    drawInspector(off);
  }
  function drawInspector(off) {
    const pg = S.xp.page;
    const local = off - pg.offset;
    const b = pg.bytes;
    const dv = new DataView(b.buffer);
    const can = (n) => local >= 0 && local + n <= b.length;
    const v = can(1) ? b[local] : null;
    const fld = fieldAt(off);
    const ch = v != null && v >= 0x20 && v < 0x7f ? `'${String.fromCharCode(v)}'` : "–";
    fill(inspector,
      h("div", null, h("h3", null, t("insp_byte")), h("dl", { style: { marginTop: "8px" } },
        h("dt", null, t("insp_offset")), h("dd", null, `${hex8(off)}  (${off})`),
        v != null ? [h("dt", null, "u8"), h("dd", null, `${v}  0x${v.toString(16).padStart(2, "0")}`), h("dt", null, t("insp_bits")), h("dd", null, v.toString(2).padStart(8, "0")), h("dt", null, t("insp_char")), h("dd", null, ch)] : null,
        can(2) ? [h("dt", null, "u16 LE"), h("dd", null, String(dv.getUint16(local, true)))] : null,
        can(4) ? [h("dt", null, "u32 LE"), h("dd", null, String(dv.getUint32(local, true))), h("dt", null, "i32 LE"), h("dd", null, String(dv.getInt32(local, true))), h("dt", null, "f32 LE"), h("dd", null, Number(dv.getFloat32(local, true).toPrecision(7)).toString())] : null,
        can(8) ? [h("dt", null, "u64 LE"), h("dd", null, dv.getBigUint64(local, true).toString())] : null)),
      fld ? h("div", null, h("h3", null, t("insp_field")), h("p", { style: { marginTop: "8px" } }, h("b", null, fld.label)), h("p", { class: "dim mono", style: { marginTop: "3px" } }, `${hex8(fld.offset)} +${fld.length}`)) : null,
      (pg.highlights || []).length ? h("div", null, h("h3", null, t("insp_fields")), h("div", { class: "legend", style: { marginTop: "8px" } }, pg.highlights.map((x) =>
        h("button", { type: "button", class: fld === x ? "on" : "", onclick: () => jump(x.offset) }, h("span", { class: "o" }, `0x${x.offset.toString(16).toUpperCase()}`), h("span", null, x.label))))) : null,
      pg.payload ? h("div", null, h("h3", null, t("insp_payload")), h("pre", { class: "pre" }, JSON.stringify(pg.payload, null, 2))) : null);
  }
  grid.addEventListener("click", (e) => {
    const off = e.target.closest?.("[data-off]")?.getAttribute("data-off");
    if (off != null) selectByte(Number(off), false);
  });
  grid.addEventListener("keydown", (e) => {
    const pg = S.xp.page;
    if (!pg) return;
    const cur = S.xp.sel ?? pg.offset;
    const mv = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: 16, ArrowUp: -16 }[e.key];
    if (mv) {
      const to = cur + mv;
      if (to < pg.offset && pg.offset > 0) jump(to);
      else if (to >= pg.offset + PAGE && to < pg.total) jump(to);
      else selectByte(to, true);
      e.preventDefault();
    } else if (e.key === "PageDown") { jump(Math.min(cur + PAGE, Math.max(0, pg.total - 1))); e.preventDefault(); }
    else if (e.key === "PageUp") { jump(Math.max(0, cur - PAGE)); e.preventDefault(); }
    else if (e.key === "Home") { jump(e.ctrlKey ? 0 : cur - (cur % 16)); e.preventDefault(); }
    else if (e.key === "End") { jump(e.ctrlKey ? Math.max(0, pg.total - 1) : Math.min(pg.total - 1, cur - (cur % 16) + 15)); e.preventDefault(); }
  });
  if (S.xp.page && S.xp.page.forFile === f) drawGrid();
  else await load();
}

function drawCliTab(body, tools, it) {
  fill(tools);
  const q = (s) => (/[\s"'&()]/.test(s) ? `"${s.replace(/"/g, '\\"')}"` : s);
  const block = (title, text) => [h("div", { class: "cap", style: { marginTop: "16px" } }, title), h("div", { class: "input-row", style: { alignItems: "flex-start" } }, h("div", { class: "pre grow" }, text), h("button", { class: "b small", type: "button", onclick: () => copyText(text), style: { marginTop: "6px" } }, icon("copy"), t("copy")))];
  fill(body, h("div", { class: "xp-panel" },
    h("p", { class: "muted" }, t("cli_intro")),
    it ? block(t("cli_inspect"), `savebridge inspect ${q(it.root)} --from ${it.format}`) : h("p", { class: "muted" }, t("cli_none")),
    it ? block(t("cli_verify"), `savebridge verify ${q(it.root)}`) : null,
    S.lastCli ? block(t("cli_last"), S.lastCli) : null));
}

function drawSbifTab(body, tools, it) {
  fill(tools);
  if (!it) return fill(body, h("div", { class: "xp-panel" }, h("p", { class: "muted" }, t("cli_none"))));
  const out = h("input", { class: "in mono", value: suggestPath("sbif", it) });
  const status = h("div", { "aria-live": "polite", style: { marginTop: "12px" } });
  const goBtn = h("button", { class: "b main", type: "button", onclick: async () => {
    goBtn.disabled = true;
    fill(status, h("span", { class: "spin" }));
    try {
      const { job } = await api("/api/export-sbif", { path: it.root, format: it.format, output: out.value.trim() });
      const wait = async () => {
        const st = await api(`/api/job?id=${encodeURIComponent(job)}`);
        if (st.state === "running") return setTimeout(wait, 300);
        goBtn.disabled = false;
        const r = st.results[0];
        if (r?.ok) fill(status, h("div", { class: "callout", style: { borderColor: "var(--line)", background: "none" } }, icon("check"), h("div", null, h("b", null, t("sbif_done_title")), h("span", { class: "mono selectable" }, r.report.output))));
        else fill(status, noteGroups([{ ...(r?.error || {}), severity: "error" }], null));
      };
      wait();
    } catch (e) {
      goBtn.disabled = false;
      errToast(e);
    }
  } }, icon("archive"), t("sbif_export"));
  fill(body, h("div", { class: "xp-panel" }, h("p", { class: "muted", style: { maxWidth: "640px" } }, t("sbif_intro")),
    h("label", { class: "field", style: { maxWidth: "760px" } }, h("span", null, t("sbif_out")), h("div", { class: "input-row" }, out, goBtn)), status));
}

function drawErrorsTab(body, tools) {
  const q = h("input", { class: "in", type: "search", placeholder: t("errors_filter"), "aria-label": t("errors_filter"), style: { width: "220px", height: "26px" } });
  fill(tools, q);
  const list = h("div", { class: "codes" });
  const draw = () => {
    const s = q.value.trim().toLowerCase();
    const items = (S.info?.errors || []).filter((e) => !s || `${e.code} ${e.message} ${e.suggestion}`.toLowerCase().includes(s));
    fill(list, items.map((e) => {
      const [msg, fix] = errText(e.code, e.message, e.suggestion);
      const sevIcon = { warning: "warning", error: "error", fatal: "error", info: "info" }[e.severity] || "info";
      return h("div", { class: `note ${e.severity}` }, h("span", { class: "ic" }, icon(sevIcon)), h("div", null, h("b", null, sentence(msg)), h("div", { class: "fix" }, sentence(fix)), h("div", { class: "code" }, e.code)));
    }));
  };
  q.addEventListener("input", draw);
  draw();
  fill(body, h("div", { class: "xp-panel" }, list));
}

function drawSelftestTab(body, tools) {
  fill(tools);
  const out = h("ul", { class: "st-list" });
  const run = async () => {
    fill(out, h("li", null, h("span", { class: "spin" })));
    try {
      const r = await api("/api/selftest", {});
      const ok = r.every((x) => x.ok);
      fill(out, r.map((x) => h("li", { class: x.ok ? "pass" : "fail" }, h("span", { class: "mk" }, x.ok ? "✓" : "✗"), h("span", null, x.name))),
        h("li", { class: ok ? "pass" : "fail" }, h("span", { class: "mk" }, ok ? "✓" : "✗"), h("b", null, ok ? t("selftest_ok") : t("selftest_fail"))));
    } catch (e) {
      errToast(e);
    }
  };
  fill(body, h("div", { class: "xp-panel" }, h("p", { class: "muted", style: { maxWidth: "640px" } }, t("no_keys_shipped")), h("div", { style: { marginTop: "12px" } }, h("button", { class: "b main", type: "button", onclick: run }, icon("shield"), t("selftest_run"))), out));
}

/* ───────────────────────────── drag and drop */

let dragDepth = 0;
function showDrop(on) {
  let el = $("#dropzone");
  if (on && !el) {
    el = h("div", { class: "dropzone", id: "dropzone", "aria-hidden": "true" }, h("div", null, icon("upload"), h("b", null, t("drop_title")), h("small", null, t("drop_hint"))));
    document.body.append(el);
  } else if (!on && el) el.remove();
}

async function readEntries(entry, prefix, out) {
  if (entry.isFile) {
    const file = await new Promise((res, rej) => entry.file(res, rej));
    out.push({ path: prefix + entry.name, file });
  } else if (entry.isDirectory) {
    const reader = entry.createReader();
    for (;;) {
      const batch = await new Promise((res, rej) => reader.readEntries(res, rej));
      if (!batch.length) break;
      for (const e of batch) await readEntries(e, `${prefix}${entry.name}/`, out);
    }
  }
}

async function handleDrop(dt) {
  const entries = [...dt.items].map((i) => i.webkitGetAsEntry?.()).filter(Boolean);
  if (!entries.length) return;
  const files = [];
  for (const e of entries) await readEntries(e, "", files);
  if (!files.length) return;
  const name = entries.length === 1 ? entries[0].name : "dropped";
  S.busy = t("uploading", { n: files.length });
  renderStatus();
  try {
    const { session } = await api("/api/upload/start", { name });
    let done = 0;
    for (const f of files) {
      const res = await fetch(`/api/upload/file?session=${encodeURIComponent(session)}&path=${encodeURIComponent(f.path)}`, { method: "PUT", headers: { "X-SaveBridge-Token": token }, body: f.file });
      if (!res.ok) throw new ApiError(await res.json().catch(() => ({})), res.status);
      done++;
      if (done % 10 === 0) {
        S.busy = t("uploading_n", { n: done, total: files.length });
        renderStatus();
      }
    }
    const r = await api("/api/upload/finish", { session });
    if (!r.found.length) {
      toast(t("dropped_none"), { bad: true });
      return;
    }
    for (const it of r.found) {
      it.origin = "dropped";
      it.added = true;
      if (!S.items.some((x) => itemKey(x) === itemKey(it))) S.items.unshift(it);
      S.known.add(itemKey(it));
    }
    go("library");
    refreshBar();
    select([itemKey(r.found[0])]);
  } catch (e) {
    errToast(e);
  } finally {
    S.busy = null;
    renderStatus();
  }
}

document.addEventListener("dragenter", (e) => { if (e.dataTransfer?.types?.includes("Files")) { dragDepth++; showDrop(true); e.preventDefault(); } });
document.addEventListener("dragover", (e) => { if (e.dataTransfer?.types?.includes("Files")) e.preventDefault(); });
document.addEventListener("dragleave", () => { dragDepth = Math.max(0, dragDepth - 1); if (!dragDepth) showDrop(false); });
document.addEventListener("drop", (e) => { e.preventDefault(); dragDepth = 0; showDrop(false); if (e.dataTransfer) handleDrop(e.dataTransfer); });

/* ───────────────────────────── keyboard */

document.addEventListener("keydown", (e) => {
  const mod = e.ctrlKey || e.metaKey;
  if (mod && e.key.toLowerCase() === "k") {
    e.preventDefault();
    openPalette();
    return;
  }
  if (sheetStack.length || palEl) return;
  if (mod && e.key.toLowerCase() === "o") {
    e.preventDefault();
    chooseFolder(t("add_folder"), (p) => addFolder(p));
  } else if (mod && e.key === "Enter" && S.selected.length) {
    e.preventDefault();
    openWizard();
  } else if (mod && ["1", "2", "3"].includes(e.key)) {
    e.preventDefault();
    go(PAGES[Number(e.key) - 1][0]);
  } else if (e.key === "F5") {
    e.preventDefault();
    scan();
  } else if (e.key === "/" && S.page === "library" && !/input|textarea|select/i.test(document.activeElement?.tagName || "")) {
    e.preventDefault();
    $("#lib-q")?.focus();
  }
});

/* ───────────────────────────── boot */

async function boot() {
  try {
    S.info = await api("/api/info");
  } catch (e) {
    fill($("#app"), h("div", { class: "blank" }, h("div", null, h("h2", null, "SaveBridge"), h("p", null, e.status === 403 ? "Open SaveBridge from its own window or the address it printed; this page doesn't have the session key." : e.message))));
    return;
  }
  S.settings = S.info.settings;
  S.keys = S.info.keys;
  setLang(S.settings.language);
  applyTheme();
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", applyTheme);
  renderShell();
  scan();
  // keep a windowless SaveBridge alive while this window is open
  const beat = () => api("/api/heartbeat", {}).catch(() => {});
  beat();
  setInterval(beat, 3000);
  // watch for new exports while visible
  setInterval(() => { if (document.visibilityState === "visible" && !S.scanning && !sheetStack.length && !S.busy) scan(true); }, 20000);
}

boot();
