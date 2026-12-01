// Dashboard opskit. Semua data dirender sebagai teks (textContent), tidak pernah sebagai HTML.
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
    if (sec < 1) return "baru saja";
    if (sec < 60) return Math.round(sec) + " dtk lalu";
    if (sec < 3600) return Math.round(sec / 60) + " mnt lalu";
    return Math.round(sec / 3600) + " jam lalu";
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
};

const FLAG = { slow: "lambat", low_cache_hit: "baca-disk", temp_files: "file-temp", erratic: "tidak-stabil", many_rows: "banyak-baris" };
const GROUP = { overview: "Ringkas", queues: "Antrean & cache", quality: "Kualitas" };

function table(headers, rows, opts = {}) {
  if (!rows.length) return h("div", { class: "empty" }, opts.empty || "Belum ada data");
  return h("div", { class: "table-wrap" },
    h("table", {},
      h("thead", {}, h("tr", {}, headers.map(([label, cls]) => h("th", { class: cls }, label)))),
      h("tbody", {}, rows)));
}

function fill(id, ...nodes) { $(id).replaceChildren(...nodes); }

// ── Grafik garis SVG dengan crosshair dan tooltip ───────────────────────────
const SVG = "http://www.w3.org/2000/svg";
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
  const W = container.clientWidth || 800, H = container.clientHeight || 260;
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

// ── Render per bagian ───────────────────────────────────────────────────────
function renderHeader(snap) {
  const ready = snap.ready ? snap.ready.ok : true;
  const [cls, text] = snap.live.ok && ready ? ["ok", "sehat"] : snap.live.ok ? ["warn", "tidak siap"] : ["bad", snap.live.error || "mati"];
  $("dot").className = "dot " + cls;
  $("state").textContent = text;
  $("project").textContent = snap.project;
  $("url").textContent = snap.base_url;
  $("at").textContent = snap.at.slice(11, 19) + " UTC";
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
function routeGroup(route) {
  const parts = route.split("/").filter(Boolean);
  const head = [];
  while (parts.length > 1 && /^(api|v\d+)$/i.test(parts[0])) head.push(parts.shift());
  if (parts.length) head.push(parts[0]);
  return "/" + head.join("/");
}

/** Kelompok yang dilipat pengguna (bertahan antar refresh). */
const collapsedGroups = new Set();

function renderHttp(snap) {
  const key = (r) => `${r.method} ${r.route}`;
  // `snap.routes` sudah terurut dari yang terakhir diakses; urutan kelompok mengikuti rute
  // terbarunya.
  const groups = new Map();
  for (const r of snap.routes) {
    const g = routeGroup(r.route);
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(r);
  }
  const COLS = 8;
  const rows = [];
  for (const [g, routes] of groups) {
    const open = !collapsedGroups.has(g);
    const toggle = () => {
      if (open) collapsedGroups.add(g); else collapsedGroups.delete(g);
      renderHttp(snap);
    };
    const total = routes.reduce((n, r) => n + r.requests, 0);
    const last = routes[0].last_seen_s;
    rows.push(h("tr", {
        class: "group-row clickable",
        tabindex: 0,
        "aria-expanded": String(open),
        on: { click: toggle, keydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggle(); } } },
      },
      h("td", { colspan: COLS },
        h("span", { class: "group-caret" }, open ? "▾" : "▸"),
        h("span", { class: "group-name" }, g),
        h("span", { class: "muted" }, ` · ${routes.length} rute · ${fmt.num(total)} request · ${fmt.ago(last)}`))));
    if (!open) continue;
    for (const r of routes) {
      rows.push(h("tr", {
          class: "clickable route-row" + (drawer.route === key(r) ? " selected" : ""),
          tabindex: 0,
          "aria-label": `Detail ${key(r)}`,
          on: { click: () => openRoute(key(r)), keydown: (e) => { if (e.key === "Enter") openRoute(key(r)); } },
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
  if (drawer.route) refreshDrawer(snap);
}

// ── Panel kanan: detail satu rute dan request terbarunya ────────────────────
/** Batas lebar panel (px) dan sisa minimum untuk halaman di kirinya. */
const DRAWER_MIN = 360, PAGE_MIN = 420, DRAWER_STEP = 32, DRAWER_DEFAULT = 560;

function setDrawerWidth(px) {
  const max = Math.max(DRAWER_MIN, window.innerWidth - PAGE_MIN);
  const w = Math.round(Math.min(max, Math.max(DRAWER_MIN, px)));
  document.documentElement.style.setProperty("--drawer-w", w + "px");
  const handle = $("drawer-resize");
  handle.setAttribute("aria-valuemin", String(DRAWER_MIN));
  handle.setAttribute("aria-valuemax", String(max));
  handle.setAttribute("aria-valuenow", String(w));
  return w;
}

function drawerWidth() {
  return parseInt(getComputedStyle(document.documentElement).getPropertyValue("--drawer-w"), 10) || DRAWER_DEFAULT;
}

function saveDrawerWidth() {
  try { localStorage.setItem("opskit.drawer", String(drawerWidth())); } catch { /* penyimpanan tidak tersedia */ }
}

(function initDrawerResize() {
  let saved = null;
  try { saved = Number(localStorage.getItem("opskit.drawer")); } catch { /* abaikan */ }
  setDrawerWidth(saved || DRAWER_DEFAULT);
  const handle = $("drawer-resize");
  handle.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    handle.setPointerCapture(e.pointerId);
    document.body.classList.add("resizing");
    const move = (ev) => setDrawerWidth(window.innerWidth - ev.clientX);
    const up = () => {
      document.body.classList.remove("resizing");
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      saveDrawerWidth();
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
  });
  // Keyboard: panah kiri melebarkan panel, panah kanan menyempitkan.
  handle.addEventListener("keydown", (e) => {
    const delta = { ArrowLeft: DRAWER_STEP, ArrowRight: -DRAWER_STEP }[e.key];
    if (!delta) return;
    e.preventDefault();
    setDrawerWidth(drawerWidth() + delta);
    saveDrawerWidth();
  });
  window.addEventListener("resize", () => setDrawerWidth(drawerWidth()));
})();
/** Query yang sama lebih dari ini dalam satu request ditandai (kemungkinan N+1). */
const REPEAT_WARN = 3;
const drawer = { route: null, open: new Set(), requests: null, error: null, loading: false };

function openRoute(route) {
  if (drawer.route !== route) {
    drawer.route = route;
    drawer.open = new Set();
    drawer.requests = null;
    drawer.error = null;
  }
  $("drawer").hidden = false;
  document.body.classList.add("drawer-open");
  $("drawer-title").textContent = route;
  history.replaceState(null, "", "#http/" + encodeURIComponent(route));
  if (latest) { renderHttp(latest); }
  $("drawer-close").focus();
}

function closeDrawer() {
  const was = drawer.route;
  drawer.route = null;
  $("drawer").hidden = true;
  document.body.classList.remove("drawer-open");
  history.replaceState(null, "", "#http");
  if (latest && tab === "http") renderHttp(latest);
  const row = [...document.querySelectorAll("#routes tr.clickable")].find((tr) => tr.getAttribute("aria-label") === `Detail ${was}`);
  row?.focus();
}

async function refreshDrawer(snap) {
  if (drawer.loading) return;
  const route = drawer.route;
  drawer.loading = true;
  try {
    const res = await fetch("/api/requests?route=" + encodeURIComponent(route));
    const body = await res.json().catch(() => ({}));
    if (route !== drawer.route) return;
    if (res.ok) {
      // Pertama dibuka: tampilkan langsung isi request terbaru.
      if (drawer.requests === null && body.length) drawer.open.add(body[0].seq);
      drawer.requests = body;
      drawer.error = null;
    }
    else drawer.error = body.error || res.statusText;
  } catch (e) {
    drawer.error = String(e);
  } finally {
    drawer.loading = false;
  }
  if (route === drawer.route) renderDrawer(snap);
}

function renderDrawer(snap) {
  const r = snap.routes.find((x) => `${x.method} ${x.route}` === drawer.route);
  const stats = r
    ? h("div", { class: "drawer-stats" },
        miniStat("Request", fmt.num(r.requests)),
        miniStat("p50", fmt.ms(r.p50_ms)),
        miniStat("p95", fmt.ms(r.p95_ms)),
        miniStat("p99", fmt.ms(r.p99_ms)),
        miniStat("5xx", fmt.pct(r.error_pct)))
    : null;
  let body;
  if (drawer.error) body = h("div", { class: "empty warn" }, drawer.error);
  else if (drawer.requests === null) body = h("div", { class: "empty" }, "Memuat…");
  else if (!drawer.requests.length) body = h("div", { class: "empty" }, "Belum ada request tercatat untuk rute ini sejak server start");
  else body = h("ol", { class: "reqs" }, drawer.requests.map(requestItem));
  fill("drawer-body", stats,
    h("div", { class: "card-head" }, h("h2", {}, "Request terbaru"), h("span", { class: "muted" }, "maks. 25 per rute")),
    body);
}

function miniStat(label, value) {
  return h("div", {}, h("div", { class: "muted" }, label), h("div", { class: "mono" }, value));
}

function requestItem(q) {
  const expanded = drawer.open.has(q.seq);
  const repeated = q.queries.filter((x) => x.repeated > REPEAT_WARN).length;
  const time = new Date(q.started_ms).toLocaleTimeString("id-ID", { hour12: false });
  const statusClass = q.status >= 500 ? "bad" : q.status >= 400 ? "warn" : "good";
  const summary = h("button", {
      class: "req-row", type: "button", "aria-expanded": String(expanded),
      on: { click: () => { expanded ? drawer.open.delete(q.seq) : drawer.open.add(q.seq); renderDrawer(latest); } },
    },
    h("span", { class: "mono muted" }, time),
    h("span", { class: "mono " + statusClass }, String(q.status)),
    h("span", { class: "mono" }, fmt.ms(q.duration_ms)),
    h("span", { class: "muted" }, `${q.queries.length + q.queries_dropped} query · DB ${fmt.ms(q.db_ms)}`),
    h("span", {},
      repeated ? h("span", { class: "flag" }, "query berulang") : null,
      q.events.length ? h("span", { class: "flag" }, `${q.events.length} peringatan`) : null));
  if (!expanded) return h("li", {}, summary);
  const detail = h("div", { class: "req-detail" },
    h("div", { class: "kv" },
      h("div", { class: "k" }, "Path"), h("div", { class: "v" }, q.path),
      h("div", { class: "k" }, "request_id"), h("div", { class: "v" }, q.request_id || "—")),
    q.request_id ? h("pre", { class: "mono hint" }, `opskit trace ${q.request_id}`) : null,
    q.events.length ? h("div", { class: "events" }, q.events.map((e) =>
      h("div", { class: e.level === "ERROR" ? "bad" : "warn" }, `${e.level} ${e.target}: ${e.message}`))) : null,
    q.queries.length
      ? h("ol", { class: "queries" }, q.queries.map((x) => h("li", {},
          h("div", { class: "q-meta mono" },
            h("span", {}, fmt.ms(x.duration_ms)),
            h("span", { class: "muted" }, rowsText(x)),
            x.repeated > 1 ? h("span", { class: x.repeated > REPEAT_WARN ? "flag" : "muted" }, `×${x.repeated} di request ini`) : null),
          h("pre", { class: "mono sqltext" }, x.sql))))
      : h("div", { class: "muted" }, "Tanpa query database di task request ini"),
    q.queries_dropped ? h("div", { class: "muted" }, `${q.queries_dropped} query lain tidak disimpan`) : null);
  return h("li", { class: "open" }, summary, detail);
}

/** Postgres juga melaporkan jumlah baris SELECT sebagai `rows_affected`: baris hasil didahulukan. */
function rowsText(x) {
  if (x.rows_returned) return `${x.rows_returned} baris`;
  if (x.rows_affected) return `${x.rows_affected} baris diubah`;
  return "0 baris";
}

function renderQueries(snap) {
  if (!snap.db) return fill("queries", h("div", { class: "empty" }, snap.db_error || "Database tidak dikonfigurasi"));
  if (snap.db.top.Err) return fill("queries", h("div", { class: "empty warn" }, snap.db.top.Err));
  const rows = snap.db.top.Ok.map((q) => h("tr", {
      class: "clickable", tabindex: 0,
      on: { click: () => explain(q.query), keydown: (e) => { if (e.key === "Enter") explain(q.query); } },
    },
    h("td", { class: "num" }, fmt.ms(q.total_ms)),
    h("td", { class: "num" }, fmt.ms(q.mean_ms)),
    h("td", { class: "num" }, fmt.num(q.calls)),
    h("td", { class: "num" }, fmt.ratio(q.hit_ratio)),
    h("td", {}, q.flags.map((f) => h("span", { class: "flag" }, FLAG[f] || f))),
    h("td", { class: "sql" }, q.query)));
  fill("queries", table([["Total", "num"], ["Rata-rata", "num"], ["Panggil", "num"], ["Cache", "num"], ["Tanda"], ["Query"]], rows));
}

async function explain(sql) {
  $("explain-card").hidden = false;
  $("explain-sql").textContent = sql;
  fill("explain", h("div", { class: "muted" }, "Menyusun rencana…"));
  try {
    const res = await fetch("/api/explain", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ sql }) });
    const body = await res.json();
    if (!res.ok) return fill("explain", h("div", { class: "bad" }, body.error || res.statusText));
    const nodes = body.nodes.map((n) => h("div", { class: n.misestimated ? "warn" : "" },
      "  ".repeat(n.depth) + n.node_type + (n.relation ? ` on ${n.relation}` : "") + (n.index ? ` using ${n.index}` : ""),
      h("span", { class: "muted" }, `  perkiraan ${fmt.num(n.plan_rows)} baris · biaya ${n.cost.toFixed(0)}`)));
    const notes = body.notes.map((t) => h("div", { class: "warn" }, "• " + t));
    fill("explain", h("div", { class: "plan" }, nodes, notes,
      h("div", { class: "muted" }, "Rencana tanpa ANALYZE. Untuk waktu nyata: opskit db explain \"…\" di terminal.")));
  } catch (e) {
    fill("explain", h("div", { class: "bad" }, String(e)));
  }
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
    ? h("div", {}, snap.db.locks.map((b) => h("div", { class: "card" },
        h("div", { class: "bad" }, `pid ${b.pid} menunggu ${fmt.ms(b.waiting_ms)} · ditahan ${b.blocked_by.join(", ")} (${b.blocker_state})`),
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

// ── Data live ───────────────────────────────────────────────────────────────
let latest = null;
let paused = false;
let tab = "overview";

function render() {
  if (!latest) return;
  renderHeader(latest);
  ({ overview: renderOverview, http: renderHttp, queries: renderQueries, activity: renderActivity, queues: renderQueues })[tab]?.(latest);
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
  es.onerror = () => { $("state").textContent = "terputus, mencoba lagi…"; $("dot").className = "dot warn"; };
}

// ── Log ─────────────────────────────────────────────────────────────────────
const LEVEL = { TRACE: 0, DEBUG: 1, INFO: 2, WARN: 3, ERROR: 4 };
const LOG_KEEP = 1000;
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
  if (logSource) return;
  logSource = new EventSource("/api/logs");
  logSource.addEventListener("log", (e) => {
    const l = JSON.parse(e.data);
    logLines.push(l);
    if (logLines.length > LOG_KEEP) logLines.shift();
    if (tab === "logs" && logVisible(l)) {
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

// ── Tab dan kontrol ─────────────────────────────────────────────────────────
function show(name) {
  tab = name;
  if (name !== "http" && drawer.route) {
    drawer.route = null;
    $("drawer").hidden = true;
    document.body.classList.remove("drawer-open");
  }
  for (const b of $("tabs").querySelectorAll("button")) b.setAttribute("aria-selected", String(b.dataset.tab === name));
  for (const p of document.querySelectorAll("[data-panel]")) p.hidden = p.dataset.panel !== name;
  try { localStorage.setItem("opskit.tab", name); } catch { /* penyimpanan tidak tersedia */ }
  history.replaceState(null, "", "#" + name);
  if (name === "logs") { startLogs(); redrawLogs(); }
  render();
}

$("tabs").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) show(b.dataset.tab); });
$("pause").addEventListener("click", () => {
  paused = !paused;
  $("pause").textContent = paused ? "Lanjut" : "Jeda";
  if (!paused) render();
});
$("explain-close").addEventListener("click", () => { $("explain-card").hidden = true; });
$("drawer-close").addEventListener("click", closeDrawer);
document.addEventListener("keydown", (e) => { if (e.key === "Escape" && drawer.route) closeDrawer(); });
$("log-level").addEventListener("change", redrawLogs);
$("log-filter").addEventListener("input", redrawLogs);
window.addEventListener("resize", () => { if (tab === "overview") render(); });

// Tab dari alamat (#http, #queries, …; #http/<rute> membuka panel rute) lebih dulu, lalu tab
// terakhir yang dibuka.
const [hashTab, hashRoute] = location.hash.slice(1).split("/", 2).length > 1
  ? [location.hash.slice(1, location.hash.indexOf("/")), decodeURIComponent(location.hash.slice(location.hash.indexOf("/") + 1))]
  : [location.hash.slice(1), null];
let saved = hashTab || null;
if (!saved) try { saved = localStorage.getItem("opskit.tab"); } catch { /* abaikan */ }
show(saved && document.querySelector(`[data-panel="${saved}"]`) ? saved : "overview");
if (tab === "http" && hashRoute) openRoute(hashRoute);
connectLive();
