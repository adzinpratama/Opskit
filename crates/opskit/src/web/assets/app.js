// Dashboard opskit. Semua data dirender sebagai teks (textContent), tidak pernah sebagai HTML.
// Satu-satunya innerHTML adalah ikon SVG konstan di ICON.
"use strict";

const $ = (id) => document.getElementById(id);

/** Membuat elemen: h("td", { class: "num" }, "12 ms"). */
function h(tag, attrs, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "on") for (const [ev, fn] of Object.entries(v)) el.addEventListener(ev, fn);
    else el.setAttribute(k, v === true ? "" : String(v));
  }
  for (const c of children.flat()) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}

function fill(id, ...nodes) { $(id).replaceChildren(...nodes); }

// ── Ikon (garis 1.5, 24×24, gaya lucide) ────────────────────────────────────
const ICON = {
  activity: '<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>',
  route: '<circle cx="6" cy="19" r="3"/><path d="M9 19h8.5a3.5 3.5 0 0 0 0-7h-11a3.5 3.5 0 0 1 0-7H15"/><circle cx="18" cy="5" r="3"/>',
  requests: '<path d="m16 3 4 4-4 4"/><path d="M20 7H4"/><path d="m8 21-4-4 4-4"/><path d="M4 17h16"/>',
  database: '<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/>',
  alert: '<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
  logs: '<path d="M17 6H3"/><path d="M21 12H3"/><path d="M15 18H3"/>',
  gauge: '<path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/>',
  lock: '<rect width="18" height="11" x="3" y="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>',
  layers: '<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/>',
  chevron: '<path d="m9 18 6-6-6-6"/>',
  back: '<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>',
  x: '<path d="M18 6 6 18"/><path d="m6 6 12 12"/>',
  search: '<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>',
  pause: '<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>',
  play: '<path d="M6 3l14 9-14 9V3z"/>',
  timer: '<path d="M10 2h4"/><path d="m12 14 3-3"/><circle cx="12" cy="14" r="8"/>',
};
const SVG = "http://www.w3.org/2000/svg";
function icon(name, cls = "icon") {
  const el = document.createElementNS(SVG, "svg");
  el.setAttribute("class", cls);
  el.setAttribute("viewBox", "0 0 24 24");
  el.setAttribute("aria-hidden", "true");
  el.innerHTML = ICON[name];
  return el;
}
for (const a of document.querySelectorAll("[data-icon]")) a.prepend(icon(a.dataset.icon));
for (const el of document.querySelectorAll("[data-icon-svg]")) el.innerHTML = ICON[el.dataset.iconSvg];

// ── Format ──────────────────────────────────────────────────────────────────
const fmt = {
  ms(v) {
    if (v === null || v === undefined) return "—";
    if (v >= 1000) return (v / 1000).toFixed(1) + " s";
    if (v >= 100) return v.toFixed(0) + " ms";
    if (v >= 1) return v.toFixed(1) + " ms";
    return v.toFixed(2) + " ms";
  },
  ago(sec) {
    if (sec === null || sec === undefined) return "—";
    if (sec < 2) return "baru saja";
    if (sec < 60) return Math.round(sec) + " dtk lalu";
    if (sec < 3600) return Math.floor(sec / 60) + " mnt lalu";
    if (sec < 86400) return Math.floor(sec / 3600) + " jam lalu";
    return Math.floor(sec / 86400) + " hari lalu";
  },
  agoMs(ms) { return fmt.ago((Date.now() - ms) / 1000); },
  clock(ms) { return new Date(ms).toLocaleTimeString("id-ID", { hour12: false }).replaceAll(".", ":"); },
  stamp(ms) {
    const d = new Date(ms);
    const pad = (n, w = 2) => String(n).padStart(w, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  },
  pct(v) { return v === null || v === undefined ? "—" : v.toFixed(1) + "%"; },
  ratio(v) { return v === null || v === undefined ? "—" : (v * 100).toFixed(1) + "%"; },
  num(v) {
    if (v === null || v === undefined) return "—";
    return Number.isInteger(v) ? v.toLocaleString("id-ID") : v.toFixed(2);
  },
  bytes(v) {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let i = 0;
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
    return i === 0 ? v + " B" : v.toFixed(1) + " " + units[i];
  },
  unit(unit, v) {
    if (v === null || v === undefined) return "—";
    if (unit === "seconds") return fmt.ms(v * 1000);
    if (unit === "percent") return fmt.pct(v);
    if (unit === "bytes") return fmt.bytes(v);
    return fmt.num(v);
  },
  oneLine(sql) { return sql.replace(/\s+/g, " ").trim(); },
};

/** Jam tepat + waktu relatif; teks relatif diperbarui tiap detik oleh `tickAgo`. */
function when(ms) {
  return h("span", { class: "when", title: fmt.stamp(ms) },
    h("span", { class: "mono" }, fmt.clock(ms)),
    h("span", { class: "ago", "data-ms": ms }, fmt.agoMs(ms)));
}
function tickAgo() {
  for (const el of document.querySelectorAll("[data-ms]")) {
    const text = fmt.agoMs(Number(el.dataset.ms));
    if (el.textContent !== text) el.textContent = text;
  }
}

function statusClass(code) { return "status s" + String(code)[0]; }

const FLAG = { slow: "lambat", low_cache_hit: "baca-disk", temp_files: "file-temp", erratic: "tidak-stabil", many_rows: "banyak-baris" };
/** Query yang sama lebih dari ini dalam satu request ditandai (kemungkinan N+1). */
const REPEAT_WARN = 3;
/** Query di atas ini ditandai lambat di daftar Query. */
const SLOW_QUERY_MS = 100;

function table(headers, rows, opts = {}) {
  if (!rows.length) return h("div", { class: "empty" }, opts.empty || "Belum ada data");
  return h("div", { class: "table-wrap" },
    h("table", {},
      h("thead", {}, h("tr", {}, headers.map(([label, cls]) => h("th", { class: cls }, label)))),
      h("tbody", {}, rows)));
}

// ── Grafik garis SVG dengan crosshair dan tooltip ───────────────────────────
function s(tag, attrs) {
  const el = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
}

/** Batas atas sumbu yang bulat dan jumlah garis bantu agar setiap label juga bulat. */
function niceScale(v) {
  if (v <= 0) return { max: 1, ticks: 4 };
  const p = Math.pow(10, Math.floor(Math.log10(v)));
  for (const [m, ticks] of [[1, 5], [2, 4], [2.5, 5], [5, 5], [10, 5]]) {
    if (m * p >= v) return { max: m * p, ticks };
  }
  return { max: 10 * p, ticks: 5 };
}

function lineChart(container, points, format) {
  container.replaceChildren();
  const data = points.filter((p) => p.y !== null && p.y !== undefined);
  if (data.length < 2) {
    container.append(h("div", { class: "empty" }, "Menunggu beberapa scrape…"));
    return;
  }
  const W = container.clientWidth || 800, H = container.clientHeight || 280;
  const pad = { l: 56, r: 12, t: 8, b: 24 };
  const xs = data.map((p) => p.x), x0 = Math.min(...xs), x1 = Math.max(...xs);
  const { max: yMax, ticks } = niceScale(Math.max(...data.map((p) => p.y)));
  const X = (x) => pad.l + ((x - x0) / Math.max(1, x1 - x0)) * (W - pad.l - pad.r);
  const Y = (y) => pad.t + (1 - y / yMax) * (H - pad.t - pad.b);
  const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": "Grafik latensi p95" });
  for (let i = 0; i <= ticks; i++) {
    const v = (yMax * i) / ticks, y = Y(v);
    svg.append(s("line", { class: "grid", x1: pad.l, x2: W - pad.r, y1: y, y2: y }));
    const t = s("text", { class: "axis", x: pad.l - 8, y: y + 4, "text-anchor": "end" });
    t.textContent = format(v);
    svg.append(t);
  }
  const path = data.map((p, i) => `${i ? "L" : "M"}${X(p.x).toFixed(1)},${Y(p.y).toFixed(1)}`).join("");
  svg.append(s("path", { class: "area", d: `${path}L${X(x1)},${Y(0)}L${X(x0)},${Y(0)}Z` }));
  svg.append(s("path", { class: "line", d: path }));
  const ago = s("text", { class: "axis", x: pad.l, y: H - 6 });
  ago.textContent = `${Math.round(x1 - x0)} dtk terakhir`;
  svg.append(ago);
  const cross = s("line", { class: "cross", y1: pad.t, y2: H - pad.b, visibility: "hidden" });
  const marker = s("circle", { class: "marker", r: 4, visibility: "hidden" });
  svg.append(cross, marker);
  const tip = h("div", { class: "tip", hidden: true });
  container.append(svg, tip);
  svg.addEventListener("pointermove", (ev) => {
    const box = svg.getBoundingClientRect();
    const px = ((ev.clientX - box.left) / box.width) * W;
    let best = data[0];
    for (const p of data) if (Math.abs(X(p.x) - px) < Math.abs(X(best.x) - px)) best = p;
    const cx = X(best.x), cy = Y(best.y);
    cross.setAttribute("x1", cx); cross.setAttribute("x2", cx); cross.setAttribute("visibility", "visible");
    marker.setAttribute("cx", cx); marker.setAttribute("cy", cy); marker.setAttribute("visibility", "visible");
    tip.hidden = false;
    tip.textContent = `${format(best.y)} · ${Math.round(x1 - best.x)} dtk lalu`;
    tip.style.left = `${Math.min((cx / W) * box.width + 8, box.width - 140)}px`;
    tip.style.top = `${(cy / H) * box.height - 32}px`;
  });
  svg.addEventListener("pointerleave", () => {
    cross.setAttribute("visibility", "hidden"); marker.setAttribute("visibility", "hidden"); tip.hidden = true;
  });
}

// ── Catatan request dari aplikasi ───────────────────────────────────────────
/**
 * Aplikasi hanya menyimpan sedikit request per rute; dashboard menyimpan yang sudah pernah
 * dilihatnya sampai STORE_KEEP, jadi riwayat di sini lebih panjang dari buffer aplikasi.
 */
const STORE_KEEP = 1000;
const REQUESTS_POLL_MS = 2000;
const FETCH_LIMIT = 200;
const store = {
  byId: new Map(),
  list: [],          // terbaru dulu
  error: null,
  loaded: false,
  version: 0,
  probes: [],
  hasRequests: true,
  hasLogs: false,
  slowMs: 100,
};

/** ID stabil lintas restart aplikasi (`seq` mulai lagi dari 1 setelah restart). */
const rid = (r) => `${r.started_ms}-${r.seq}`;

/** Request dari probe opskit sendiri (health/ready tanpa halaman). */
function isProbe(r) { return !r.page && store.probes.includes(r.path); }

async function loadMeta() {
  try {
    const res = await fetch("/api/meta");
    if (!res.ok) return;
    const m = await res.json();
    store.probes = m.probes || [];
    store.hasRequests = m.requests;
    store.hasLogs = m.logs;
    if (typeof m.slow_query_ms === "number") store.slowMs = m.slow_query_ms;
  } catch { /* meta opsional */ }
}

async function pollRequests() {
  if (!paused && store.hasRequests) {
    try {
      const res = await fetch(`/api/requests?limit=${FETCH_LIMIT}`);
      const body = await res.json().catch(() => ({}));
      if (res.ok) mergeRequests(body);
      else if (store.error !== (body.error || res.statusText)) {
        store.error = body.error || res.statusText;
        store.version++;
        onRequestsChanged(false);
      }
    } catch (e) {
      store.error = String(e);
    }
  }
  setTimeout(pollRequests, REQUESTS_POLL_MS);
}

function mergeRequests(records) {
  let added = 0;
  for (const r of records) {
    const id = rid(r);
    if (store.byId.has(id)) continue;
    r.id = id;
    store.byId.set(id, r);
    added++;
  }
  const wasLoaded = store.loaded;
  store.loaded = true;
  if (store.error) { store.error = null; added++; }
  if (!added && wasLoaded) return;
  store.list = [...store.byId.values()].sort((a, b) => b.started_ms - a.started_ms || b.seq - a.seq);
  for (const r of store.list.splice(STORE_KEEP)) store.byId.delete(r.id);
  store.version++;
  onRequestsChanged(wasLoaded && added > 0);
}

// ── Halaman asal ────────────────────────────────────────────────────────────
const ID_SEGMENT = /^(\d+|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{16,}|[A-Za-z0-9_-]{24,})$/i;
const NO_PAGE = "Tanpa halaman";

/** `/sesi/3f2a…` dan `/sesi/91b0…` menjadi satu kelompok `/sesi/:id`. */
function pageKey(page) {
  if (!page) return NO_PAGE;
  const parts = page.split("/").map((p) => (ID_SEGMENT.test(p) ? ":id" : p));
  const out = parts.join("/").replace(/\/+$/, "");
  return out || "/";
}

/** Kelompok per halaman; urutan kelompok mengikuti request terbarunya. */
function groupByPage(items, reqOf) {
  const groups = new Map();
  for (const it of items) {
    const key = pageKey(reqOf(it).page);
    if (!groups.has(key)) groups.set(key, { key, items: [], requests: new Set() });
    const g = groups.get(key);
    g.items.push(it);
    g.requests.add(reqOf(it).id);
  }
  return [...groups.values()];
}

// ── Filter, mode, kelompok yang dilipat ─────────────────────────────────────
const prefs = {
  mode: loadPref("opskit.mode", "page"),
  probes: loadPref("opskit.probes", "0") === "1",
  slowSort: loadPref("opskit.slowSort", "max"),
  slowOnly: loadPref("opskit.slowOnly", "0") === "1",
};
function loadPref(key, fallback) {
  try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; }
}
function savePref(key, value) {
  try { localStorage.setItem(key, value); } catch { /* penyimpanan tidak tersedia */ }
}
/** Kelompok yang dilipat, per menu (bertahan antar render). */
const collapsed = { requests: new Set(), queries: new Set(), warnings: new Set(), routes: new Set() };
/** Kelompok yang baru dibuka (animasi sekali). */
let justOpened = null;
let search = "";

function matchesSearch(r, extra = "") {
  if (!search) return true;
  const hay = `${r.method} ${r.path} ${r.route} ${r.status} ${r.request_id || ""} ${r.page || ""} ${extra}`.toLowerCase();
  return search.split(/\s+/).every((t) => hay.includes(t));
}

function filteredRequests() {
  const f = route.params;
  return store.list.filter((r) =>
    (prefs.probes || !isProbe(r)) &&
    (!f.route || `${r.method} ${r.route}` === f.route) &&
    (!f.page || pageKey(r.page) === f.page));
}

// ── Router (hash) ───────────────────────────────────────────────────────────
const VIEWS = {
  overview: { title: "Ringkas", sub: "Kesehatan, latensi, dan panel dari ops.toml" },
  routes: { title: "Rute", sub: "Metrik per rute; terakhir diakses di atas. Klik rute untuk melihat request-nya" },
  requests: { title: "Request", sub: "Request terbaru di atas, dengan jam dan halaman asal", records: true },
  queries: { title: "Query", sub: "Query SQL dari request terbaru, dikelompokkan menurut halaman", records: true },
  slow: { title: "Query lambat", sub: "Query yang sama digabung dan diurutkan dari yang paling lambat, dengan rute dan halaman asalnya", records: true },
  warnings: { title: "Peringatan", sub: "Event WARN dan ERROR yang terjadi selama request", records: true },
  request: { title: "Request", sub: "" },
  logs: { title: "Log", sub: "Log aplikasi langsung" },
  top: { title: "Query teratas", sub: "pg_stat_statements · klik untuk rencana" },
  activity: { title: "Aktivitas & lock", sub: "Koneksi PostgreSQL dan query yang menunggu" },
  queues: { title: "Antrean & cache", sub: "Panel antrean, cache, kualitas, dan statistik PostgreSQL" },
};
/** Nama lama (`#http`) tetap jalan. */
const ALIASES = { http: "routes" };

let route = { view: "overview", params: {}, id: null };

function parseHash() {
  const raw = location.hash.slice(1);
  const [pathPart, queryPart = ""] = raw.split("?");
  const [first, ...rest] = pathPart.split("/");
  let view = ALIASES[first] || first;
  if (!VIEWS[view]) view = null;
  const params = Object.fromEntries(new URLSearchParams(queryPart));
  // `#http/GET%20/x` lama → request rute itu.
  if (first === "http" && rest.length) return { view: "requests", params: { route: decodeURIComponent(rest.join("/")) }, id: null };
  return { view, params, id: rest.length ? decodeURIComponent(rest.join("/")) : null };
}

function hrefFor(view, params = {}, id = null) {
  const q = new URLSearchParams(Object.entries(params).filter(([, v]) => v)).toString();
  return "#" + view + (id ? "/" + encodeURIComponent(id) : "") + (q ? "?" + q : "");
}

function go(view, params = {}, id = null) { location.hash = hrefFor(view, params, id); }

function applyRoute() {
  const prev = route;
  const parsed = parseHash();
  if (!parsed.view) {
    const saved = loadPref("opskit.view", "overview");
    location.replace(hrefFor(VIEWS[saved] && saved !== "request" ? saved : "overview"));
    return;
  }
  route = parsed;
  if (route.view !== "request") savePref("opskit.view", route.view);
  const changedView = prev.view !== route.view || prev.id !== route.id;

  const meta = VIEWS[route.view];
  document.querySelectorAll("[data-panel]").forEach((p) => {
    const show = p.dataset.panel === route.view;
    if (show && (p.hidden || changedView)) {
      p.hidden = false;
      p.classList.remove("enter", "enter-detail");
      void p.offsetWidth; // mulai ulang animasi masuk
      p.classList.add(route.view === "request" ? "enter-detail" : "enter");
    } else if (!show) p.hidden = true;
  });
  for (const a of $("nav").querySelectorAll("a")) {
    const active = a.dataset.view === (route.view === "request" ? "requests" : route.view);
    if (active) a.setAttribute("aria-current", "page"); else a.removeAttribute("aria-current");
  }
  moveIndicator();
  $("title").textContent = meta.title;
  $("subtitle").textContent = meta.sub;
  $("back").hidden = route.view !== "request";
  $("toolbar").hidden = !meta.records;
  $("probes-toggle").hidden = route.view !== "requests";
  const slowView = route.view === "slow";
  $("mode").hidden = slowView;
  $("slow-sort").hidden = !slowView;
  $("slow-only-toggle").hidden = !slowView;
  $("slow-only-label").textContent = `Hanya ≥ ${fmt.ms(store.slowMs)}`;
  renderChips();
  if (route.view === "logs") { startLogs(); redrawLogs(); }
  if (changedView) {
    lastSig = "";
    window.scrollTo({ top: 0, behavior: "instant" });
  }
  render();
}

function moveIndicator() {
  const active = $("nav").querySelector('a[aria-current="page"]');
  const ind = $("nav-indicator");
  if (!active) { ind.style.opacity = "0"; return; }
  ind.style.transform = `translateY(${active.offsetTop}px)`;
  ind.style.height = active.offsetHeight + "px";
  ind.style.opacity = "1";
}

function renderChips() {
  const chips = [];
  const p = route.params;
  if (VIEWS[route.view].records) {
    if (p.route) chips.push(["Rute", p.route, "route"]);
    if (p.page) chips.push(["Halaman", p.page, "page"]);
  }
  $("chips").hidden = !chips.length;
  fill("chips", chips.map(([label, value, key]) => h("span", { class: "chip" },
    h("span", { class: "k" }, label), h("span", { class: "mono" }, value),
    h("button", { type: "button", "aria-label": `Hapus saringan ${label.toLowerCase()}`, on: { click: () => {
      const next = { ...route.params };
      delete next[key];
      go(route.view, next);
    } } }, icon("x")))));
}

// ── Render daftar catatan ───────────────────────────────────────────────────
/** ID yang sudah pernah tampil; yang belum diberi animasi masuk. */
const seen = new Set();
let lastSig = "";

/** Hanya data baru di menu yang sama yang diberi animasi, bukan isi menu yang baru dibuka. */
let animateNew = false;
let lastPainted = { view: null, version: -1 };

function rowClass(id) {
  if (seen.has(id)) return "entry";
  seen.add(id);
  return animateNew ? "entry new" : "entry";
}

function recordsBody(viewName, items, reqOf, cols, colsClass, rowFn, emptyText) {
  if (!store.hasRequests) return h("div", { class: "list" }, h("div", { class: "empty" }, "requests_url tidak diketahui. Isi app.metrics_url atau app.requests_url di ops.toml, dan aktifkan Telemetry::with_request_log di aplikasi"));
  if (store.error && !store.list.length) return h("div", { class: "list" }, h("div", { class: "empty warn" }, store.error));
  if (!store.loaded) return h("div", { class: "list" }, h("div", { class: "empty" }, "Memuat…"));
  if (!items.length) return h("div", { class: "list" }, h("div", { class: "empty" }, emptyText));
  const head = () => h("div", { class: "cols " + colsClass, "aria-hidden": "true" }, cols.map(([label, cls]) => h("span", { class: cls }, label)));
  if (prefs.mode === "time") return h("div", { class: "list" }, head(), items.map(rowFn));
  return h("div", {}, groupByPage(items, reqOf).map((g) => {
    const open = !collapsed[viewName].has(g.key);
    const toggle = () => {
      if (open) collapsed[viewName].add(g.key);
      else { collapsed[viewName].delete(g.key); justOpened = g.key; }
      lastSig = "";
      render();
    };
    const latestMs = reqOf(g.items[0]).started_ms;
    const unit = viewName === "requests" ? "request" : viewName === "queries" ? "query" : "peringatan";
    const countText = viewName === "requests"
      ? `${g.items.length} request`
      : `${g.items.length} ${unit} · ${g.requests.size} request`;
    const onlyThis = g.key !== NO_PAGE && route.params.page !== g.key
      ? h("a", { class: "btn small only", href: hrefFor(viewName, { ...route.params, page: g.key }), on: { click: (e) => e.stopPropagation() } }, "Hanya halaman ini")
      : null;
    const body = open ? h("div", { class: "group-body" + (justOpened === g.key ? " opening" : "") }, head(), g.items.map(rowFn)) : null;
    return h("div", { class: "list" + (open ? "" : " collapsed") },
      h("div", {
          class: "group-head", role: "button", tabindex: 0, "aria-expanded": String(open),
          on: { click: toggle, keydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggle(); } } },
        },
        icon("chevron", "icon caret"),
        h("span", { class: "group-name", title: g.key === NO_PAGE ? "Request tanpa header Referer: curl, probe, server lain" : null }, g.key),
        h("span", { class: "group-meta" }, `${countText} · terakhir ${fmt.clock(latestMs)}`),
        h("span", { class: "spacer" }),
        onlyThis),
      body);
  }));
}

function requestRow(r) {
  const flags = [];
  if (r.queries.some((q) => q.repeated > REPEAT_WARN)) flags.push(h("span", { class: "flag" }, "query berulang"));
  if (r.events.some((e) => e.level === "ERROR")) flags.push(h("span", { class: "flag bad" }, "error"));
  else if (r.events.length) flags.push(h("span", { class: "flag" }, "peringatan"));
  return h("a", { class: rowClass(r.id) + " req-cols", href: hrefFor("request", {}, r.id) },
    h("span", { class: "method" }, r.method),
    h("span", { class: "cell-main" },
      h("span", { class: "mono" }, r.path + (r.query ? "?" + r.query : "")), flags,
      prefs.mode === "time" && r.page ? h("span", { class: "cell-sub" }, "dari " + r.page) : null),
    h("span", { class: statusClass(r.status) }, String(r.status)),
    h("span", { class: "mono r" }, fmt.ms(r.duration_ms)),
    h("span", { class: "mono r muted" }, String(r.queries.length + r.queries_dropped)),
    when(r.started_ms));
}

function renderRequests() {
  const items = filteredRequests().filter((r) => matchesSearch(r));
  fill("requests", recordsBody("requests", items, (r) => r,
    [["Metode"], ["Path"], ["Status"], ["Lama", "r"], ["Query", "r"], ["Waktu", "r"]], "req-cols", requestRow,
    search || route.params.route || route.params.page ? "Tidak ada request yang cocok" : "Belum ada request tercatat sejak aplikasi start"));
}

function renderQueries() {
  const items = [];
  for (const r of filteredRequests()) {
    r.queries.forEach((q, i) => { if (matchesSearch(r, q.sql)) items.push({ r, q, key: `${r.id}:${i}` }); });
  }
  fill("queries", recordsBody("queries", items, (x) => x.r,
    [["Lama", "r"], ["Query"], ["Waktu", "r"]], "q-cols",
    ({ r, q, key }) => h("a", { class: rowClass(key) + " q-cols", href: hrefFor("request", { tab: "queries" }, r.id) },
      h("span", { class: "mono r " + (q.duration_ms >= SLOW_QUERY_MS ? "warn" : "") }, fmt.ms(q.duration_ms)),
      h("span", { class: "cell-main" },
        h("span", { class: "sql-line" }, fmt.oneLine(q.sql)),
        h("span", { class: "cell-sub" },
          `${r.method} ${r.path}` + (q.repeated > 1 ? ` · ×${q.repeated} di request ini` : "") + (prefs.mode === "time" && r.page ? ` · dari ${r.page}` : ""))),
      when(r.started_ms)),
    "Belum ada query tercatat. Pastikan CaptureLayer terpasang dan sqlx mengirim event di level DEBUG"));
}

function renderWarnings() {
  const items = [];
  for (const r of filteredRequests()) {
    r.events.forEach((e, i) => { if (matchesSearch(r, `${e.level} ${e.target} ${e.message}`)) items.push({ r, e, key: `${r.id}:e${i}` }); });
  }
  fill("warnings", recordsBody("warnings", items, (x) => x.r,
    [["Level"], ["Pesan"], ["Waktu", "r"]], "w-cols",
    ({ r, e, key }) => h("a", { class: rowClass(key) + " w-cols", href: hrefFor("request", { tab: "events" }, r.id) },
      h("span", { class: "mono " + (e.level === "ERROR" ? "bad" : "warn") }, e.level),
      h("span", { class: "cell-main" },
        h("span", {}, e.message),
        h("span", { class: "cell-sub" }, `${e.target} · ${r.method} ${r.path} · ${r.status}` + (prefs.mode === "time" && r.page ? ` · dari ${r.page}` : ""))),
      when(r.started_ms)),
    "Tidak ada peringatan atau error dalam request terbaru"));
}

function updateCounts() {
  const visible = store.list.filter((r) => prefs.probes || !isProbe(r));
  const q = visible.reduce((n, r) => n + r.queries.length, 0);
  const w = visible.reduce((n, r) => n + r.events.length, 0);
  $("count-requests").textContent = store.loaded ? fmt.num(visible.length) : "";
  $("count-queries").textContent = store.loaded ? fmt.num(q) : "";
  $("count-warnings").textContent = store.loaded && w ? fmt.num(w) : "";
  const slow = slowStats(visible).filter((g) => g.slowCalls > 0).length;
  $("count-slow").textContent = store.loaded && slow ? fmt.num(slow) : "";
}

function onRequestsChanged(fresh) {
  updateCounts();
  if (fresh) {
    const dot = $("dot");
    dot.classList.remove("blip");
    void dot.offsetWidth;
    dot.classList.add("blip");
  }
  if (VIEWS[route.view].records || route.view === "request") render();
}

// ── Query lambat ────────────────────────────────────────────────────────────
/** Teks SQL dengan spasi dirapikan: kunci pengelompokan (sama dengan `opskit-core`). */
const sqlKey = (sql) => sql.replace(/\s+/g, " ").trim();
/** Rute/halaman asal yang ditampilkan sebelum "lainnya". */
const ORIGINS_SHOWN = 6;
/** Query yang dibuka rinciannya (kunci SQL). */
const slowOpen = new Set();
/** Sebelum pengguna membuka/menutup apa pun, rincian query teratas dibuka otomatis. */
let slowTouched = false;
const slowPlans = new Map();

function addOrigin(map, name, ms) {
  const o = map.get(name) || { name, calls: 0, max: 0, total: 0 };
  o.calls++;
  o.total += ms;
  o.max = Math.max(o.max, ms);
  map.set(name, o);
}

/** Query dari `records` dikelompokkan per teks SQL, dengan statistik dan rute/halaman asalnya. */
function slowStats(records) {
  const groups = new Map();
  for (const r of records) {
    for (const q of r.queries) {
      const key = sqlKey(q.sql);
      let g = groups.get(key);
      if (!g) {
        g = { key, sql: q.sql.trim(), times: [], routes: new Map(), pages: new Map(), slowest: null, slowestMs: -1, last: 0 };
        groups.set(key, g);
      }
      const ms = q.duration_ms;
      g.times.push(ms);
      addOrigin(g.routes, `${r.method} ${r.route}`, ms);
      if (r.page) addOrigin(g.pages, pageKey(r.page), ms);
      if (ms > g.slowestMs) { g.slowestMs = ms; g.slowest = r; }
      g.last = Math.max(g.last, r.started_ms);
    }
  }
  const byMax = (a, b) => b.max - a.max;
  return [...groups.values()].map((g) => {
    const t = g.times.sort((a, b) => a - b);
    const total = t.reduce((a, b) => a + b, 0);
    return {
      key: g.key, sql: g.sql, calls: t.length, max: t[t.length - 1], mean: total / t.length,
      p95: t[Math.max(1, Math.min(t.length, Math.ceil(t.length * 0.95))) - 1], total,
      slowCalls: t.filter((x) => x >= store.slowMs).length,
      routes: [...g.routes.values()].sort(byMax), pages: [...g.pages.values()].sort(byMax),
      slowest: g.slowest, last: g.last,
    };
  });
}

const SLOW_SORT = {
  max: (a, b) => b.max - a.max,
  mean: (a, b) => b.mean - a.mean,
  total: (a, b) => b.total - a.total,
  calls: (a, b) => b.calls - a.calls || b.max - a.max,
};

/** Asal query `pg_stat_statements` di catatan request (dipakai menu Query teratas). */
let originCache = { version: -1, map: new Map() };
function originsOf(sql) {
  if (originCache.version !== store.version) {
    const map = new Map();
    for (const g of slowStats(store.list)) map.set(g.key.toLowerCase(), g);
    originCache = { version: store.version, map };
  }
  return originCache.map.get(sqlKey(sql).toLowerCase()) || null;
}

function meter(value, max, hot) {
  const pct = max > 0 ? Math.max(1, (value / max) * 100) : 0;
  return h("span", { class: "meter-track", "aria-hidden": "true" },
    h("span", { class: "meter-fill" + (hot ? " hot" : ""), style: `width:${pct.toFixed(2)}%` }));
}

function renderSlow() {
  const records = filteredRequests();
  let list = slowStats(records).filter((g) => !search ||
    search.split(/\s+/).every((t) => `${g.sql} ${g.routes.map((o) => o.name).join(" ")} ${g.pages.map((o) => o.name).join(" ")}`.toLowerCase().includes(t)));
  if (prefs.slowOnly) list = list.filter((g) => g.slowCalls > 0);
  list.sort(SLOW_SORT[prefs.slowSort] || SLOW_SORT.max);
  if (!store.hasRequests || (store.error && !store.list.length) || !store.loaded) {
    return fill("slow", recordsBody("slow", [], (x) => x, [], "", () => null, ""));
  }
  if (!list.length) {
    return fill("slow", h("div", { class: "list" }, h("div", { class: "empty" },
      prefs.slowOnly ? `Tidak ada query yang mencapai ${fmt.ms(store.slowMs)} di ${records.length} request terakhir`
        : search ? "Tidak ada query yang cocok" : "Belum ada query tercatat")));
  }
  const metric = { max: "max", mean: "mean", total: "total", calls: "max" }[prefs.slowSort] || "max";
  const top = Math.max(...list.map((g) => g[metric]));
  const label = { max: "Terlama", mean: "Rata-rata", total: "Total", calls: "Terlama" }[prefs.slowSort] || "Terlama";
  if (!slowTouched && !slowOpen.size) slowOpen.add(list[0].key);
  const rows = [];
  list.forEach((g, i) => {
    const open = slowOpen.has(g.key);
    const toggle = () => {
      slowTouched = true;
      if (open) slowOpen.delete(g.key); else slowOpen.add(g.key);
      render();
    };
    const origin = [
      `${g.routes.length} rute`,
      g.pages.length ? `${g.pages.length} halaman` : "tanpa halaman",
      g.routes[0] ? `terlama dari ${g.routes[0].name}` : null,
    ].filter(Boolean).join(" · ");
    rows.push(h("button", {
        type: "button", class: rowClass("slow:" + g.key) + " slow-cols slow-row", "aria-expanded": String(open),
        on: { click: toggle },
      },
      h("span", { class: "rank" }, String(i + 1)),
      h("span", { class: "meter" },
        h("span", { class: "mono " + (g.max >= store.slowMs ? "warn" : "") }, fmt.ms(g[metric])),
        meter(g[metric], top, g.max >= store.slowMs)),
      h("span", { class: "mono r" }, fmt.ms(prefs.slowSort === "mean" ? g.max : g.mean)),
      h("span", { class: "mono r muted" }, `${g.calls}×`),
      h("span", { class: "cell-main" },
        h("span", { class: "sql-line" }, g.key),
        h("span", { class: "cell-sub" }, origin)),
      icon("chevron", "icon caret")));
    if (open) rows.push(slowDetail(g));
  });
  const second = prefs.slowSort === "mean" ? "Terlama" : "Rata-rata";
  fill("slow",
    h("div", { class: "list" },
      h("div", { class: "cols slow-cols", "aria-hidden": "true" },
        h("span", { class: "r" }, "#"), h("span", {}, label), h("span", { class: "r" }, second),
        h("span", { class: "r" }, "Panggil"), h("span", {}, "Query"), h("span")),
      rows),
    h("p", { class: "muted" }, `Dari ${fmt.num(records.length)} request yang tercatat di dashboard ini · ambang lambat ${fmt.ms(store.slowMs)} ([database].slow_query_ms)`));
}

function originList(title, list, view, param, emptyText) {
  const max = Math.max(0, ...list.map((o) => o.total));
  const shown = list.slice(0, ORIGINS_SHOWN);
  return h("div", {},
    h("h3", {}, title),
    list.length
      ? h("div", {}, shown.map((o) => h("div", { class: "origin" },
          h("a", { href: hrefFor(view, { [param]: o.name }), title: o.name }, o.name),
          h("span", { class: "stats" }, `${o.calls}× · maks ${fmt.ms(o.max)} · total ${fmt.ms(o.total)}`),
          meter(o.total, max, o.max >= store.slowMs))),
          list.length > shown.length ? h("div", { class: "origin muted" }, `+${list.length - shown.length} lainnya`) : null)
      : h("div", { class: "muted" }, emptyText));
}

function slowDetail(g) {
  const s = g.slowest;
  const plan = slowPlans.get(g.key);
  return h("div", { class: "slow-detail" },
    h("pre", { class: "mono sqltext" }, g.sql),
    h("div", { class: "facts" },
      h("div", { class: "k" }, "Terlama"), h("div", { class: "v" }, fmt.ms(g.max)),
      h("div", { class: "k" }, "Rata-rata · p95"), h("div", { class: "v" }, `${fmt.ms(g.mean)} · ${fmt.ms(g.p95)}`),
      h("div", { class: "k" }, "Total waktu"), h("div", { class: "v" }, `${fmt.ms(g.total)} dalam ${g.calls} eksekusi`),
      h("div", { class: "k" }, `≥ ${fmt.ms(store.slowMs)}`), h("div", { class: "v" }, `${g.slowCalls} eksekusi`),
      h("div", { class: "k" }, "Eksekusi terlama"), h("div", { class: "v" },
        h("a", { href: hrefFor("request", { tab: "queries" }, s.id) }, `${s.method} ${s.path}`),
        h("span", { class: "muted" }, ` · ${fmt.clock(s.started_ms)}` + (s.page ? ` · dari ${s.page}` : "")))),
    h("div", { class: "origins" },
      originList("Rute asal", g.routes, "requests", "route", "—"),
      originList("Halaman (menu) asal", g.pages, "requests", "page", "Tidak ada request dengan header Referer: dipanggil dari luar browser")),
    h("div", { class: "slow-actions" },
      h("button", { type: "button", class: "btn small", on: { click: async () => {
        slowPlans.set(g.key, h("div", { class: "muted" }, "Menyusun rencana…"));
        lastSig = ""; render();
        slowPlans.set(g.key, await explainNodes(g.sql));
        lastSig = ""; render();
      } } }, plan ? "Muat ulang rencana" : "Rencana"),
      copyButton(g.sql, "Salin SQL")),
    plan ? h("div", { class: "plan" }, plan) : null);
}

// ── Detail request ──────────────────────────────────────────────────────────
const detail = { tab: "queries", plans: new Map(), loadingId: null, missing: null };

async function fetchMissing(id) {
  const seq = id.split("-")[1];
  if (detail.loadingId === id) return;
  detail.loadingId = id;
  try {
    const res = await fetch("/api/requests/" + encodeURIComponent(seq));
    const body = await res.json().catch(() => ({}));
    if (res.ok && rid(body) === id) mergeRequests([body]);
    else detail.missing = body.error || "Request ini tidak ditemukan; mungkin sudah tergeser atau aplikasi sudah restart";
  } catch (e) {
    detail.missing = String(e);
  } finally {
    detail.loadingId = null;
    if (route.view === "request" && route.id === id) render();
  }
}

function renderDetail() {
  const r = store.byId.get(route.id);
  if (!r) {
    $("title").textContent = "Request";
    if (!detail.missing) fetchMissing(route.id);
    fill("request", h("div", { class: "list" }, h("div", { class: "empty" + (detail.missing ? " warn" : "") }, detail.missing || "Memuat…")));
    return;
  }
  detail.missing = null;
  if (route.params.tab && route.params.tab !== detail.tab) detail.tab = route.params.tab;
  $("title").textContent = `${r.method} ${r.path}`;
  $("subtitle").replaceChildren(
    h("span", { class: statusClass(r.status) }, String(r.status)), ` · ${fmt.ms(r.duration_ms)} · `,
    h("span", { "data-ms": r.started_ms }, fmt.agoMs(r.started_ms)));
  const others = siblings(r);

  const facts = [
    ["Waktu", fmt.stamp(r.started_ms)],
    ["Metode", r.method],
    ["Rute", r.route],
    ["Path", r.path],
    r.query ? ["Query string", r.query] : null,
    ["Halaman", r.page ? h("a", { href: hrefFor("requests", { page: pageKey(r.page) }) }, r.page) : "—"],
    ["Status", h("span", { class: statusClass(r.status) }, String(r.status))],
    ["Lama", fmt.ms(r.duration_ms)],
    ["request_id", r.request_id
      ? h("span", { class: "copy-line" }, r.request_id, copyButton(`opskit trace ${r.request_id}`, "Salin perintah trace"))
      : "—"],
  ].filter(Boolean);

  const tabs = [
    ["queries", "Query", r.queries.length + r.queries_dropped],
    ["events", "Peringatan", r.events.length],
    ["headers", "Header", r.request_headers.length + r.response_headers.length],
    ["logs", "Log", null],
    ["page", "Halaman ini", others.length],
  ];
  const tabBar = h("div", { class: "tabs", role: "tablist" },
    tabs.map(([key, label, n]) => h("button", {
        type: "button", role: "tab", "aria-selected": String(detail.tab === key), "data-tab": key,
        on: { click: () => switchTab(key) },
      }, label, n !== null ? h("span", { class: "count" }, String(n)) : null)),
    h("span", { class: "tab-line", "aria-hidden": "true" }));

  fill("request", h("div", { class: "detail" },
    h("div", { class: "card" },
      h("div", { class: "facts" }, facts.flatMap(([k, v]) => [h("div", { class: "k" }, k), h("div", { class: "v" }, v)]))),
    h("div", { class: "card" }, h("div", { class: "card-head" }, h("h2", {}, "Waktu"),
      h("span", { class: "muted" }, "query diurutkan seperti dijalankan; jeda di antaranya tidak diketahui")), timing(r)),
    h("div", { class: "card flush" }, tabBar, h("div", { class: "tab-body", id: "tab-body" }, tabContent(r, others)))));
  requestAnimationFrame(moveTabLine);
}

/** Request lain dari halaman yang sama dalam rentang ini dianggap satu kunjungan. */
const SAME_VISIT_MS = 15000;

function siblings(r) {
  return store.list.filter((x) => x !== r && x.page && x.page === r.page && Math.abs(x.started_ms - r.started_ms) < SAME_VISIT_MS);
}

function switchTab(key) {
  detail.tab = key;
  const params = { ...route.params, tab: key };
  history.replaceState(null, "", hrefFor("request", params, route.id));
  route.params = params;
  const r = store.byId.get(route.id);
  if (!r) return;
  for (const b of document.querySelectorAll(".tabs button")) b.setAttribute("aria-selected", String(b.dataset.tab === key));
  moveTabLine();
  const body = $("tab-body");
  body.replaceChildren(tabContent(r, siblings(r)));
  body.classList.remove("enter");
  void body.offsetWidth;
  body.classList.add("enter");
  if (key === "logs") startLogs();
}

function moveTabLine() {
  const bar = document.querySelector(".tabs");
  const active = bar?.querySelector('[aria-selected="true"]');
  const line = bar?.querySelector(".tab-line");
  if (!active || !line) return;
  line.style.width = active.offsetWidth + "px";
  line.style.transform = `translateX(${active.offsetLeft}px)`;
}

function copyButton(text, label) {
  const btn = h("button", { type: "button", class: "btn small", title: text }, label);
  btn.addEventListener("click", async () => {
    try { await navigator.clipboard.writeText(text); btn.textContent = "Tersalin"; }
    catch { btn.textContent = text; }
    setTimeout(() => { btn.textContent = label; }, 1500);
  });
  return btn;
}

function timing(r) {
  const total = Math.max(r.duration_ms, r.db_ms, 0.001);
  const segs = r.queries.map((q, i) => h("span", {
    class: "seg" + (q.repeated > REPEAT_WARN ? " hot" : ""),
    style: `width:${((q.duration_ms / total) * 100).toFixed(3)}%;animation-delay:${Math.min(i * 12, 240)}ms`,
    title: `${fmt.ms(q.duration_ms)} · ${fmt.oneLine(q.sql).slice(0, 120)}`,
  }));
  const share = (r.db_ms / total) * 100;
  return h("div", { class: "timing" },
    h("div", { class: "bar", role: "img", "aria-label": `DB ${fmt.ms(r.db_ms)} dari ${fmt.ms(r.duration_ms)}` }, segs),
    h("div", { class: "legend" },
      h("span", {}, h("span", { class: "sw" }), `DB ${fmt.ms(r.db_ms)} · ${share.toFixed(0)}%`),
      h("span", {}, h("span", { class: "sw rest" }), `Di luar DB ${fmt.ms(Math.max(0, r.duration_ms - r.db_ms))}`),
      h("span", { class: "muted" }, `${r.queries.length + r.queries_dropped} query`)));
}

function tabContent(r, others) {
  switch (detail.tab) {
    case "events":
      return r.events.length
        ? h("div", { class: "events" }, r.events.map((e) => h("div", { class: e.level === "ERROR" ? "bad" : "" }, `${e.level} ${e.target}: ${e.message}`)))
        : h("div", { class: "empty" }, "Tidak ada peringatan selama request ini");
    case "headers": {
      const list = (title, pairs) => [h("h3", {}, title), ...pairs.flatMap(([k, v]) => [h("div", { class: "k" }, k), h("div", { class: "v" }, v)])];
      if (!r.request_headers.length && !r.response_headers.length) return h("div", { class: "empty" }, "Header belum dicatat. Perbarui opskit-axum di aplikasi");
      return h("div", { class: "headers" }, list("Request", r.request_headers), list("Respons", r.response_headers));
    }
    case "logs": {
      if (!store.hasLogs) return h("div", { class: "empty" }, "[logs] tidak dikonfigurasi di ops.toml");
      if (!r.request_id) return h("div", { class: "empty" }, "Request ini tidak punya request_id");
      const lines = logLines.filter((l) => l.raw.includes(r.request_id));
      return h("div", {},
        lines.length ? h("div", { class: "logs mono", style: "padding:0" }, lines.map(logRow))
          : h("div", { class: "empty" }, "Belum ada baris log dengan request_id ini sejak dashboard dibuka"),
        h("p", { class: "muted" }, "Riwayat lengkap: ", h("span", { class: "mono" }, `opskit trace ${r.request_id}`)));
    }
    case "page":
      if (!r.page) return h("div", { class: "empty" }, "Request ini tidak membawa header Referer");
      return others.length
        ? h("div", { class: "list" },
            h("div", { class: "cols req-cols", "aria-hidden": "true" }, ["Metode", "Path", "Status", "Lama", "Query", "Waktu"].map((l, i) => h("span", { class: i >= 3 ? "r" : null }, l))),
            others.map(requestRow))
        : h("div", { class: "empty" }, `Tidak ada request lain dari ${r.page} dalam ${SAME_VISIT_MS / 1000} detik di sekitarnya`);
    default:
      if (!r.queries.length) return h("div", { class: "empty" }, "Tanpa query database di task request ini");
      return h("div", {},
        h("ol", { class: "qlist" }, r.queries.map((q, i) => queryItem(r, q, i))),
        r.queries_dropped ? h("p", { class: "muted" }, `${r.queries_dropped} query lain tidak disimpan`) : null);
  }
}

function rowsText(x) {
  if (x.rows_returned) return `${x.rows_returned} baris`;
  if (x.rows_affected) return `${x.rows_affected} baris diubah`;
  return "0 baris";
}

function queryItem(r, q, i) {
  const key = `${r.id}:${i}`;
  const plan = detail.plans.get(key);
  const btn = h("button", { type: "button", class: "btn small", on: { click: () => loadPlan(key, q.sql) } }, plan ? "Muat ulang rencana" : "Rencana");
  return h("li", {},
    h("div", { class: "q-meta mono" },
      h("span", { class: q.duration_ms >= SLOW_QUERY_MS ? "warn" : "" }, fmt.ms(q.duration_ms)),
      h("span", { class: "muted" }, rowsText(q)),
      q.repeated > 1 ? h("span", { class: q.repeated > REPEAT_WARN ? "flag" : "muted" }, `×${q.repeated} di request ini`) : null,
      h("span", { class: "grow" }),
      btn),
    h("pre", { class: "mono sqltext" }, q.sql.trim()),
    plan ? h("div", { class: "plan" }, plan) : null);
}

async function loadPlan(key, sql) {
  detail.plans.set(key, h("div", { class: "muted" }, "Menyusun rencana…"));
  rerenderTab();
  detail.plans.set(key, await explainNodes(sql));
  rerenderTab();
}

function rerenderTab() {
  const r = store.byId.get(route.id);
  if (!r || !$("tab-body")) return;
  $("tab-body").replaceChildren(tabContent(r, siblings(r)));
}

async function explainNodes(sql) {
  try {
    const res = await fetch("/api/explain", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ sql }) });
    const body = await res.json();
    if (!res.ok) return h("div", { class: "bad" }, body.error || res.statusText);
    return h("div", {},
      body.nodes.map((n) => h("div", { class: n.misestimated ? "warn" : "" },
        "  ".repeat(n.depth) + n.node_type + (n.relation ? ` on ${n.relation}` : "") + (n.index ? ` using ${n.index}` : ""),
        h("span", { class: "muted" }, `  perkiraan ${fmt.num(n.plan_rows)} baris · biaya ${n.cost.toFixed(0)}`))),
      body.notes.map((t) => h("div", { class: "warn" }, "• " + t)),
      h("div", { class: "muted" }, "Rencana tanpa ANALYZE. Untuk waktu nyata: opskit db explain \"…\" di terminal"));
  } catch (e) {
    return h("div", { class: "bad" }, String(e));
  }
}

// ── Render dari potret (metrik, database) ───────────────────────────────────
function renderHeader(snap) {
  const ready = snap.ready ? snap.ready.ok : true;
  const [cls, text] = snap.live.ok && ready ? ["ok", "sehat"] : snap.live.ok ? ["warn", "tidak siap"] : ["bad", snap.live.error || "mati"];
  const dot = $("dot");
  dot.classList.remove("ok", "warn", "bad");
  dot.classList.add(cls);
  $("state").textContent = text;
  $("project").textContent = snap.project;
  $("url").textContent = snap.base_url;
  const at = Date.parse(snap.at);
  $("at").textContent = "potret " + (Number.isNaN(at) ? snap.at.slice(11, 19) + " UTC" : fmt.clock(at));
  document.title = `${text} · ${snap.project} · opskit`;
}

function stat(label, value, note) {
  return h("div", { class: "stat" }, h("div", { class: "label" }, label), h("div", { class: "value" }, value), note ? h("div", { class: "note" }, note) : null);
}

function renderOverview(snap) {
  const t = snap.totals;
  const conns = snap.db ? snap.db.cache.connections.reduce((a, [, n]) => a + n, 0) : null;
  fill("stats",
    stat("Request per detik", t.rps === null ? "—" : t.rps.toFixed(2), "sejak scrape sebelumnya"),
    stat("Latensi p95", fmt.ms(t.p95_ms), "semua rute"),
    stat("Error 5xx", fmt.pct(t.error_pct), "dari semua respons"),
    stat("Koneksi database", conns === null ? "—" : String(conns), snap.db ? `maks ${snap.db.overview.max_connections}` : snap.db_error || ""));
  lineChart($("chart-latency"), snap.trend.map((p) => ({ x: p.t, y: p.p95_ms })), fmt.ms);

  const rows = [];
  const probe = (label, p) => rows.push(h("div", { class: "k" }, label), h("div", { class: "v " + (p.ok ? "good" : "bad") }, p.ok ? fmt.ms(p.ms) : p.error || `status ${p.status}`));
  probe("Hidup", snap.live);
  if (snap.ready) probe("Siap", snap.ready);
  if (snap.metrics_error) rows.push(h("div", { class: "k" }, "Metrik"), h("div", { class: "v warn" }, snap.metrics_error));
  if (snap.db) {
    const o = snap.db.overview;
    rows.push(h("div", { class: "k" }, "PostgreSQL"), h("div", { class: "v" }, `${o.version} · ${fmt.bytes(o.size_bytes)}`));
    rows.push(h("div", { class: "k" }, "Hit cache"), h("div", { class: "v " + (snap.db.cache.low_hit_ratio ? "warn" : "") }, fmt.ratio(snap.db.cache.hit_ratio)));
    rows.push(h("div", { class: "k" }, "Menunggu lock"), h("div", { class: "v " + (snap.db.locks.length ? "bad" : "") }, String(snap.db.locks.length)));
    rows.push(h("div", { class: "k" }, "pg_stat_statements"), h("div", { class: "v " + (o.statements_installed ? "" : "warn") }, o.statements_installed ? "aktif" : "mati"));
  } else if (snap.db_error) {
    rows.push(h("div", { class: "k" }, "Database"), h("div", { class: "v warn" }, snap.db_error));
  }
  fill("health", h("div", { class: "kv" }, rows));
  fill("panels-overview", panels(snap, ["overview"]));
}

function panels(snap, groups) {
  const rows = [];
  for (const [group, panel] of snap.panels) {
    if (!groups.includes(group)) continue;
    if (!panel.rows.length) rows.push(h("div", { class: "k" }, panel.title), h("div", { class: "v muted" }, "belum ada data"));
    for (const r of panel.rows) {
      const label = r.key ? `${panel.title} · ${r.key}` : panel.title;
      let value = fmt.unit(panel.unit, r.value);
      if (r.per_minute !== null && r.per_minute !== undefined) value += `  (${r.per_minute.toFixed(1)}/mnt)`;
      rows.push(h("div", { class: "k" }, label), h("div", { class: "v " + (r.warn ? "warn" : "") }, value));
    }
  }
  return rows.length ? h("div", { class: "kv" }, rows) : h("div", { class: "empty" }, "Belum ada panel untuk bagian ini di ops.toml");
}

/**
 * Kelompok rute = segmen pertama setelah awalan API (`/api`, `/v1`), mis. `/api/v1/health` dan
 * `/api/v1/health/ready` sama-sama `/api/v1/health`.
 */
function routeGroup(r) {
  const parts = r.split("/").filter(Boolean);
  const head = [];
  while (parts.length > 1 && /^(api|v\d+)$/i.test(parts[0])) head.push(parts.shift());
  if (parts.length) head.push(parts[0]);
  return "/" + head.join("/");
}

function renderRoutes(snap) {
  const key = (r) => `${r.method} ${r.route}`;
  // `snap.routes` sudah terurut dari yang terakhir diakses.
  const groups = new Map();
  for (const r of snap.routes) {
    const g = routeGroup(r.route);
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(r);
  }
  const COLS = 8;
  const rows = [];
  for (const [g, routes] of groups) {
    const open = !collapsed.routes.has(g);
    const toggle = () => {
      if (open) collapsed.routes.add(g); else collapsed.routes.delete(g);
      renderRoutes(snap);
    };
    const total = routes.reduce((n, r) => n + r.requests, 0);
    rows.push(h("tr", {
        class: "group-row clickable", tabindex: 0, "aria-expanded": String(open),
        on: { click: toggle, keydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggle(); } } },
      },
      h("td", { colspan: COLS },
        icon("chevron", "icon caret"),
        h("span", { class: "group-name" }, g),
        h("span", { class: "muted" }, `${routes.length} rute · ${fmt.num(total)} request · ${fmt.ago(routes[0].last_seen_s)}`))));
    if (!open) continue;
    for (const r of routes) {
      const open = () => go("requests", { route: key(r) });
      rows.push(h("tr", {
          class: "clickable route-row", tabindex: 0, title: "Lihat request rute ini",
          on: { click: open, keydown: (e) => { if (e.key === "Enter") open(); } },
        },
        h("td", { class: "sql route" }, key(r)),
        h("td", { class: "num muted" }, fmt.ago(r.last_seen_s)),
        h("td", { class: "num" }, r.rps === null ? "—" : r.rps.toFixed(2)),
        h("td", { class: "num" }, fmt.num(r.requests)),
        h("td", { class: "num " + ((r.error_pct || 0) > 1 ? "bad" : "") }, fmt.pct(r.error_pct)),
        h("td", { class: "num" }, fmt.ms(r.p50_ms)),
        h("td", { class: "num" }, fmt.ms(r.p95_ms)),
        h("td", { class: "num" }, fmt.ms(r.p99_ms))));
    }
  }
  fill("routes", table(
    [["Rute"], ["Terakhir", "num"], ["req/s", "num"], ["Total", "num"], ["5xx", "num"], ["p50", "num"], ["p95", "num"], ["p99", "num"]],
    rows,
    { empty: snap.metrics_error || "Belum ada request" }));
}

function renderTop(snap) {
  if (!snap.db) return fill("top", h("div", { class: "empty" }, snap.db_error || "Database tidak dikonfigurasi"));
  if (snap.db.top.Err) return fill("top", h("div", { class: "empty warn" }, snap.db.top.Err));
  const rows = snap.db.top.Ok.map((q) => h("tr", {
      class: "clickable", tabindex: 0,
      on: { click: () => explainTop(q.query), keydown: (e) => { if (e.key === "Enter") explainTop(q.query); } },
    },
    h("td", { class: "num" }, fmt.ms(q.total_ms)),
    h("td", { class: "num" }, fmt.ms(q.mean_ms)),
    h("td", { class: "num" }, fmt.num(q.calls)),
    h("td", { class: "num" }, fmt.ratio(q.hit_ratio)),
    h("td", {}, q.flags.map((f) => h("span", { class: "flag" }, FLAG[f] || f))),
    h("td", { class: "sql" }, q.query, topOrigin(q.query))));
  fill("top", table([["Total", "num"], ["Rata-rata", "num"], ["Panggil", "num"], ["Cache", "num"], ["Tanda"], ["Query"]], rows));
}

/** "dari rute … · halaman …" bila query ini juga tertangkap di catatan request. */
function topOrigin(sql) {
  const g = originsOf(sql);
  if (!g) return null;
  const parts = [g.routes[0] && `dari ${g.routes[0].name}`, g.pages[0] && `halaman ${g.pages[0].name}`].filter(Boolean);
  const more = g.routes.length + g.pages.length - parts.length;
  return h("span", { class: "origin-line" }, parts.join(" · ") + (more > 0 ? ` · +${more} lainnya` : ""));
}

async function explainTop(sql) {
  $("explain-card").hidden = false;
  $("explain-sql").textContent = sql;
  fill("explain", h("div", { class: "muted" }, "Menyusun rencana…"));
  fill("explain", h("div", { class: "plan" }, await explainNodes(sql)));
  $("explain-card").scrollIntoView({ behavior: "smooth", block: "nearest" });
}

function renderActivity(snap) {
  if (!snap.db) {
    fill("activity", h("div", { class: "empty" }, snap.db_error || "Database tidak dikonfigurasi"));
    fill("locks", h("div"));
    return;
  }
  fill("activity", table([["pid", "num"], ["Keadaan"], ["Lama", "num"], ["Tunggu"], ["Aplikasi"], ["Query"]],
    snap.db.activity.map((a) => h("tr", {},
      h("td", { class: "num" }, a.pid),
      h("td", { class: a.state.startsWith("idle in transaction") ? "warn" : "" }, a.state),
      h("td", { class: "num" }, fmt.ms(a.query_ms)),
      h("td", {}, a.wait_event || ""),
      h("td", {}, a.application),
      h("td", { class: "sql" }, a.query))),
    { empty: "Tidak ada koneksi lain" }));
  fill("locks", snap.db.locks.length
    ? h("div", { class: "events" }, snap.db.locks.map((b) => h("div", { class: "bad" },
        `pid ${b.pid} menunggu ${fmt.ms(b.waiting_ms)} · ditahan ${b.blocked_by.join(", ")} (${b.blocker_state})`,
        h("pre", {}, "menunggu: " + b.query), h("pre", {}, "penahan: " + b.blocker_query))))
    : h("div", { class: "empty good" }, "Tidak ada query yang menunggu lock"));
}

function renderQueues(snap) {
  fill("panels-queues", panels(snap, ["queues"]));
  fill("panels-quality", panels(snap, ["quality"]));
  if (!snap.db) return fill("dbcache", h("div", { class: "empty" }, snap.db_error || "—"));
  const c = snap.db.cache;
  fill("dbcache", h("div", { class: "kv" },
    h("div", { class: "k" }, "Hit buffer cache"), h("div", { class: "v " + (c.low_hit_ratio ? "warn" : "") }, fmt.ratio(c.hit_ratio)),
    h("div", { class: "k" }, "Commit / rollback"), h("div", { class: "v" }, `${fmt.num(c.commits)} / ${fmt.num(c.rollbacks)}`),
    h("div", { class: "k" }, "Deadlock"), h("div", { class: "v" }, fmt.num(c.deadlocks)),
    h("div", { class: "k" }, "File sementara"), h("div", { class: "v" }, fmt.bytes(c.temp_bytes)),
    c.connections.flatMap(([state, n]) => [h("div", { class: "k" }, `Koneksi ${state}`), h("div", { class: "v" }, String(n))])));
}

// ── Render utama ────────────────────────────────────────────────────────────
let latest = null;
let paused = false;

const RECORD_RENDER = { requests: renderRequests, queries: renderQueries, slow: renderSlow, warnings: renderWarnings, request: renderDetail };
const SNAP_RENDER = { overview: renderOverview, routes: renderRoutes, top: renderTop, activity: renderActivity, queues: renderQueues };

function render() {
  if (latest) renderHeader(latest);
  const v = route.view;
  if (RECORD_RENDER[v]) {
    // Render ulang hanya bila ada yang berubah, agar hover, fokus, dan animasi tidak terganggu.
    const sig = [v, route.id, JSON.stringify(route.params), store.version, prefs.mode, prefs.probes, search,
      prefs.slowSort, prefs.slowOnly, [...slowOpen].join(",")].join("|");
    if (sig === lastSig) return;
    lastSig = sig;
    animateNew = lastPainted.view === v && lastPainted.version >= 0 && lastPainted.version < store.version;
    RECORD_RENDER[v]();
    justOpened = null;
    lastPainted = { view: v, version: store.loaded ? store.version : -1 };
  } else if (latest && SNAP_RENDER[v]) {
    SNAP_RENDER[v](latest);
  }
}

/** `?poll`: ambil potret berkala alih-alih SSE (proxy yang memutus stream, screenshot). */
const POLL_MS = 2000;
async function poll() {
  try {
    const res = await fetch("/api/snapshot");
    if (res.ok) {
      latest = await res.json();
      if (!paused) render();
    }
  } finally {
    setTimeout(poll, POLL_MS);
  }
}

function connectLive() {
  if (new URLSearchParams(location.search).has("poll")) return void poll();
  const es = new EventSource("/api/live");
  es.addEventListener("snapshot", (e) => {
    latest = JSON.parse(e.data);
    if (!paused) render();
  });
  es.onerror = () => {
    $("state").textContent = "terputus, mencoba lagi…";
    $("dot").classList.remove("ok", "bad");
    $("dot").classList.add("warn");
  };
}

// ── Log ─────────────────────────────────────────────────────────────────────
const LEVEL = { TRACE: 0, DEBUG: 1, INFO: 2, WARN: 3, ERROR: 4 };
const LOG_KEEP = 2000;
let logSource = null;
const logLines = [];

function logVisible(l) {
  const min = Number($("log-level").value);
  const q = $("log-filter").value.trim().toLowerCase();
  const lvl = l.level ? LEVEL[l.level.toUpperCase()] ?? 0 : 0;
  return lvl >= min && (!q || l.raw.toLowerCase().includes(q));
}

function logRow(l) {
  const lvl = (l.level || "").toUpperCase();
  const fields = l.fields.map(([k, v]) => ` ${k}=${v}`).join("");
  return h("div", { class: "row lvl-" + lvl },
    h("span", { class: "muted" }, (l.timestamp || "").slice(11, 23)),
    h("span", {}, lvl),
    h("span", {}, l.message, h("span", { class: "fields" }, fields)));
}

function redrawLogs() {
  fill("logs", ...logLines.filter(logVisible).map(logRow));
  $("logs").scrollTop = $("logs").scrollHeight;
}

function startLogs() {
  if (logSource || !store.hasLogs) {
    if (!store.hasLogs) fill("logs", h("div", { class: "empty" }, "[logs] tidak dikonfigurasi di ops.toml"));
    return;
  }
  logSource = new EventSource("/api/logs");
  logSource.addEventListener("log", (e) => {
    const l = JSON.parse(e.data);
    logLines.push(l);
    if (logLines.length > LOG_KEEP) logLines.shift();
    if (route.view === "logs" && logVisible(l)) {
      const box = $("logs"), atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
      box.append(logRow(l));
      if (atBottom) box.scrollTop = box.scrollHeight;
    }
  });
  logSource.onerror = async () => {
    logSource.close();
    const res = await fetch("/api/logs").catch(() => null);
    if (res && !res.ok) {
      const body = await res.json().catch(() => ({}));
      fill("logs", h("div", { class: "empty warn" }, body.error || "Log tidak tersedia"));
    }
  };
}

// ── Kontrol ─────────────────────────────────────────────────────────────────
function setMode(mode) {
  prefs.mode = mode;
  savePref("opskit.mode", mode);
  for (const b of $("mode").querySelectorAll("button")) b.setAttribute("aria-checked", String(b.dataset.mode === mode));
  render();
}
$("mode").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) setMode(b.dataset.mode); });
$("show-probes").checked = prefs.probes;
$("show-probes").addEventListener("change", (e) => {
  prefs.probes = e.target.checked;
  savePref("opskit.probes", prefs.probes ? "1" : "0");
  updateCounts();
  render();
});
$("slow-sort").value = prefs.slowSort;
$("slow-sort").addEventListener("change", (e) => {
  prefs.slowSort = e.target.value;
  savePref("opskit.slowSort", prefs.slowSort);
  render();
});
$("slow-only").checked = prefs.slowOnly;
$("slow-only").addEventListener("change", (e) => {
  prefs.slowOnly = e.target.checked;
  savePref("opskit.slowOnly", prefs.slowOnly ? "1" : "0");
  render();
});
let searchTimer = null;
$("search").addEventListener("input", (e) => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => { search = e.target.value.trim().toLowerCase(); render(); }, 120);
});

function setPaused(p) {
  paused = p;
  $("pause-text").textContent = paused ? "Lanjut" : "Jeda";
  $("pause").setAttribute("aria-pressed", String(paused));
  $("pause-icon").innerHTML = ICON[paused ? "play" : "pause"];
  if (!paused) render();
}
$("pause").addEventListener("click", () => setPaused(!paused));
$("explain-close").addEventListener("click", () => { $("explain-card").hidden = true; });
$("log-level").addEventListener("change", redrawLogs);
$("log-filter").addEventListener("input", redrawLogs);

document.addEventListener("keydown", (e) => {
  const typing = e.target.matches("input, select, textarea");
  if (e.key === "/" && !typing && VIEWS[route.view].records) { e.preventDefault(); $("search").focus(); }
  else if (e.key === "Escape" && typing && e.target.id === "search") { e.target.value = ""; search = ""; e.target.blur(); render(); }
  else if (e.key === "Escape" && route.view === "request") history.length > 1 ? history.back() : go("requests");
});
// Tombol "kembali" ke daftar sebelumnya (dengan saringannya) bila datang dari sana.
$("back").addEventListener("click", (e) => {
  if (backTarget) { e.preventDefault(); location.hash = backTarget; }
});
let backTarget = null;
window.addEventListener("hashchange", () => {
  const before = route;
  applyRoute();
  if (route.view === "request" && before.view !== "request") {
    backTarget = hrefFor(before.view, before.params);
    $("back").lastElementChild.textContent = VIEWS[before.view].title;
    $("back").href = backTarget;
  }
});
window.addEventListener("resize", () => {
  moveIndicator();
  moveTabLine();
  if (route.view === "overview" && latest) renderOverview(latest);
});

setMode(prefs.mode);
setPaused(false);
setInterval(tickAgo, 1000);
loadMeta().then(() => {
  applyRoute();
  connectLive();
  pollRequests();
});
