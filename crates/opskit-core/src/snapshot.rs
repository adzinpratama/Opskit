//! Satu potret keadaan aplikasi: health, statistik HTTP per rute, panel `ops.toml`, dan
//! database. Dipakai bersama oleh CLI (`status`), TUI, dan web, sehingga logikanya satu.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::config::{Monitor, Ops, PanelGroup};
use crate::metrics::{self, PanelResult, Scrape, Window};
use crate::pg::{Activity, BlockedQuery, CacheStat, Inspector, Overview, QueryOrder, QueryStat};

/// Titik tren yang disimpan untuk grafik (TUI/web).
const TREND_POINTS: usize = 120;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const TOP_QUERIES: i64 = 25;

#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub ok: bool,
    pub status: Option<u16>,
    pub ms: f64,
    pub body: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteStat {
    pub method: String,
    pub route: String,
    pub requests: f64,
    /// Per detik, sejak scrape sebelumnya.
    pub rps: Option<f64>,
    /// Persen respons 5xx (jendela bila ada, selain itu kumulatif).
    pub error_pct: Option<f64>,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    /// Detik sejak rute ini terakhir menerima request, dilihat dari naiknya counter antar
    /// scrape. `None` bila belum terlihat naik sejak kolektor dimulai.
    pub last_seen_s: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct TrendPoint {
    /// Detik sejak kolektor dimulai.
    pub t: f64,
    pub rps: Option<f64>,
    pub p95_ms: Option<f64>,
    pub error_pct: Option<f64>,
    pub db_connections: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DbSnapshot {
    pub overview: Overview,
    pub cache: CacheStat,
    pub activity: Vec<Activity>,
    pub locks: Vec<BlockedQuery>,
    /// `Err` berisi alasan (mis. pg_stat_statements belum aktif).
    pub top: Result<Vec<QueryStat>, String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub project: String,
    pub at: String,
    pub base_url: String,
    pub live: Probe,
    pub ready: Option<Probe>,
    pub metrics_error: Option<String>,
    pub totals: TrendPoint,
    pub routes: Vec<RouteStat>,
    pub panels: Vec<(PanelGroup, PanelResult)>,
    pub db: Option<DbSnapshot>,
    pub db_error: Option<String>,
    pub trend: Vec<TrendPoint>,
}

/// Seberapa dalam database diperiksa tiap putaran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbDepth {
    None,
    /// Ringkas: ukuran, cache, koneksi, lock.
    Summary,
    /// Juga aktivitas dan query teratas.
    Full,
}

pub struct Collector {
    ops: Ops,
    monitor: Monitor,
    http: reqwest::Client,
    inspector: Option<Inspector>,
    inspector_error: Option<String>,
    started: Instant,
    prev: Option<(Instant, Scrape)>,
    trend: VecDeque<TrendPoint>,
    /// Kapan counter tiap rute (`METHOD route`) terakhir terlihat naik.
    last_seen: HashMap<String, Instant>,
}

impl Collector {
    /// Menyiapkan kolektor. Database opsional: gagal terhubung dicatat, bukan menggagalkan.
    pub async fn new(ops: Ops, target: Option<&str>) -> Result<Self, crate::config::ConfigError> {
        let monitor = ops.monitor(target)?;
        let (inspector, inspector_error) = match &monitor.database_url_env {
            Some(env) => match ops.database_url(env) {
                Ok(url) => match Inspector::connect(&url).await {
                    Ok(i) => (Some(i), None),
                    Err(e) => (None, Some(e.to_string())),
                },
                Err(e) => (None, Some(e.to_string())),
            },
            None => (None, Some("[database] tidak dikonfigurasi".into())),
        };
        Ok(Self {
            ops,
            monitor,
            http: reqwest::Client::new(),
            inspector,
            inspector_error,
            started: Instant::now(),
            prev: None,
            trend: VecDeque::with_capacity(TREND_POINTS),
            last_seen: HashMap::new(),
        })
    }

    pub fn inspector(&self) -> Option<&Inspector> {
        self.inspector.as_ref()
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    pub async fn collect(&mut self, depth: DbDepth) -> Snapshot {
        let base = self.monitor.base_url.trim_end_matches('/').to_owned();
        let live = probe(&self.http, &format!("{base}{}", self.monitor.health)).await;
        let ready = match &self.monitor.ready {
            Some(path) => Some(probe(&self.http, &format!("{base}{path}")).await),
            None => None,
        };

        let (scrape, metrics_error) = match &self.monitor.metrics_url {
            Some(url) => match metrics::scrape(&self.http, url).await {
                Ok(s) => (Some(s), None),
                Err(e) => (None, Some(e.to_string())),
            },
            None => (None, Some("app.metrics_url tidak diisi".into())),
        };
        let now = Instant::now();
        let window = scrape.as_ref().map(|s| Window {
            now: s,
            prev: self
                .prev
                .as_ref()
                .map(|(at, p)| (p, now.duration_since(*at))),
        });
        let mut routes = window.map(|w| self.routes(w)).unwrap_or_default();
        mark_seen(&mut self.last_seen, &mut routes, now);
        let panels = window
            .map(|w| {
                self.ops
                    .file
                    .panels
                    .iter()
                    .map(|p| (p.group, metrics::eval_panel(p, w)))
                    .collect()
            })
            .unwrap_or_default();

        let (db, db_error) = match (&self.inspector, depth) {
            (_, DbDepth::None) => (None, None),
            (None, _) => (None, self.inspector_error.clone()),
            (Some(i), depth) => match db_snapshot(i, depth, self.slow_ms()).await {
                Ok(d) => (Some(d), None),
                Err(e) => (None, Some(e.to_string())),
            },
        };

        let totals = TrendPoint {
            t: now.duration_since(self.started).as_secs_f64(),
            rps: sum_opt(routes.iter().map(|r| r.rps)),
            p95_ms: window.and_then(|w| self.overall_p95(w)),
            error_pct: error_pct(&routes),
            db_connections: db.as_ref().map(|d| {
                #[allow(clippy::cast_precision_loss)]
                let n = d.cache.connections.iter().map(|(_, n)| *n).sum::<i64>() as f64;
                n
            }),
        };
        if let Some(s) = scrape {
            self.prev = Some((now, s));
            if self.trend.len() == TREND_POINTS {
                self.trend.pop_front();
            }
            self.trend.push_back(totals);
        }

        Snapshot {
            project: self.ops.file.project.name.clone(),
            at: OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .unwrap_or_default(),
            base_url: base,
            live,
            ready,
            metrics_error,
            totals,
            routes,
            panels,
            db,
            db_error,
            trend: self.trend.iter().copied().collect(),
        }
    }

    fn slow_ms(&self) -> f64 {
        self.ops
            .file
            .database
            .as_ref()
            .map_or(100.0, |d| d.slow_query_ms)
    }

    fn routes(&self, w: Window<'_>) -> Vec<RouteStat> {
        let names = &self.ops.file.http;
        let by = [names.method_label.as_str(), names.route_label.as_str()];
        let none = BTreeMap::new();
        let counts = metrics::sums(w.now, &names.requests, &by, &none);
        let prev_counts = w
            .prev
            .map(|(p, dt)| (metrics::sums(p, &names.requests, &by, &none), dt));
        // Kesalahan server: status 5xx.
        let by_status = [
            names.method_label.as_str(),
            names.route_label.as_str(),
            names.status_label.as_str(),
        ];
        let statuses = metrics::sums(w.now, &names.requests, &by_status, &none);
        let prev_statuses = w
            .prev
            .map(|(p, _)| metrics::sums(p, &names.requests, &by_status, &none));
        let hist = metrics::histograms(w.now, &names.duration, &by, &none);
        let prev_hist = w
            .prev
            .map(|(p, _)| metrics::histograms(p, &names.duration, &by, &none));

        counts
            .into_iter()
            .map(|(key, total)| {
                let (method, route) = key.split_once(' ').unwrap_or(("", key.as_str()));
                let delta = |now: f64, before: Option<f64>| match before {
                    Some(b) if now >= b => now - b,
                    _ => now,
                };
                let windowed = prev_counts
                    .as_ref()
                    .map(|(p, _)| delta(total, p.get(&key).copied()));
                let rps = prev_counts.as_ref().map(|(p, dt)| {
                    delta(total, p.get(&key).copied()) / dt.as_secs_f64().max(f64::EPSILON)
                });
                let errors: f64 = statuses
                    .iter()
                    .filter(|(k, _)| {
                        k.rsplit_once(' ')
                            .is_some_and(|(route, status)| route == key && status.starts_with('5'))
                    })
                    .map(|(k, v)| match &prev_statuses {
                        Some(p) => delta(*v, p.get(k).copied()),
                        None => *v,
                    })
                    // `fold` dari 0.0: `sum()` kosong pada f64 menghasilkan -0.0.
                    .fold(0.0, |a, b| a + b);
                let base = windowed.filter(|n| *n > 0.0).unwrap_or(total);
                let buckets = hist.get(&key).map(|b| {
                    prev_hist
                        .as_ref()
                        .and_then(|p| p.get(&key))
                        .map(|p| b.since(p))
                        .filter(|d| d.count() > 0.0)
                        .unwrap_or_else(|| b.clone())
                });
                let q = |q: f64| {
                    buckets
                        .as_ref()
                        .and_then(|b| b.quantile(q))
                        .map(|s| s * 1000.0)
                };
                RouteStat {
                    method: method.to_owned(),
                    route: route.to_owned(),
                    requests: total,
                    rps,
                    error_pct: (base > 0.0).then(|| errors.min(base) * 100.0 / base),
                    p50_ms: q(0.5),
                    p95_ms: q(0.95),
                    p99_ms: q(0.99),
                    last_seen_s: None,
                }
            })
            .collect()
    }

    /// p95 semua rute digabung.
    fn overall_p95(&self, w: Window<'_>) -> Option<f64> {
        let name = &self.ops.file.http.duration;
        let none = BTreeMap::new();
        let now = metrics::histograms(w.now, name, &[], &none).remove("")?;
        let window = w
            .prev
            .and_then(|(p, _)| metrics::histograms(p, name, &[], &none).remove(""))
            .map(|p| now.since(&p))
            .filter(|d| d.count() > 0.0)
            .unwrap_or(now);
        window.quantile(0.95).map(|s| s * 1000.0)
    }
}

async fn db_snapshot(
    i: &Inspector,
    depth: DbDepth,
    slow_ms: f64,
) -> Result<DbSnapshot, crate::pg::PgError> {
    let overview = i.overview().await?;
    let cache = i.cache_and_connections().await?;
    let locks = i.locks().await?;
    let (activity, top) = if depth == DbDepth::Full {
        (
            i.activity().await?,
            i.top_queries(QueryOrder::Total, TOP_QUERIES, slow_ms)
                .await
                .map_err(|e| e.to_string()),
        )
    } else {
        (Vec::new(), Err("tidak diminta".into()))
    };
    Ok(DbSnapshot {
        overview,
        cache,
        activity,
        locks,
        top,
    })
}

async fn probe(client: &reqwest::Client, url: &str) -> Probe {
    let started = Instant::now();
    let res = client.get(url).timeout(PROBE_TIMEOUT).send().await;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    match res {
        Ok(r) => {
            let status = r.status();
            let body = r.json::<Value>().await.ok();
            Probe {
                ok: status.is_success(),
                status: Some(status.as_u16()),
                ms,
                body,
                error: None,
            }
        }
        Err(e) => Probe {
            ok: false,
            status: None,
            ms,
            body: None,
            error: Some(if e.is_connect() {
                "tidak bisa terhubung".into()
            } else if e.is_timeout() {
                "timeout".into()
            } else {
                e.to_string()
            }),
        },
    }
}

fn sum_opt(it: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    it.fold(None, |acc, v| match (acc, v) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    })
}

/// Mencatat rute yang counternya naik sejak scrape sebelumnya, mengisi `last_seen_s`, lalu
/// mengurutkan: yang terakhir diakses paling atas, yang belum pernah terlihat di bawah.
fn mark_seen(last_seen: &mut HashMap<String, Instant>, routes: &mut [RouteStat], now: Instant) {
    for r in routes.iter_mut() {
        let key = format!("{} {}", r.method, r.route);
        if r.rps.is_some_and(|v| v > 0.0) {
            last_seen.insert(key.clone(), now);
        }
        r.last_seen_s = last_seen
            .get(&key)
            .map(|at| now.duration_since(*at).as_secs_f64());
    }
    routes.sort_by(|a, b| {
        let seen = |r: &RouteStat| r.last_seen_s.unwrap_or(f64::INFINITY);
        seen(a)
            .total_cmp(&seen(b))
            .then(b.requests.total_cmp(&a.requests))
            .then_with(|| a.route.cmp(&b.route))
    });
}

fn error_pct(routes: &[RouteStat]) -> Option<f64> {
    let (errors, total) = routes.iter().fold((0.0, 0.0), |(e, t), r| {
        let n = r.requests;
        (e + r.error_pct.unwrap_or(0.0) * n / 100.0, t + n)
    });
    (total > 0.0).then(|| errors * 100.0 / total)
}
