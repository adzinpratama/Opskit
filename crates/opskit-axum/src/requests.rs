//! Catatan request terbaru per rute, dengan query SQL dan peringatan yang terjadi selama request.
//!
//! Penangkapan memakai task-local yang dibuka [`crate::middleware`] untuk setiap request, ditambah
//! [`CaptureLayer`] (layer `tracing`) yang menerima event `sqlx::query` serta event WARN/ERROR dan
//! memasukkannya ke request yang sedang berjalan di task itu. Kerja yang dipindah ke task lain
//! (`tokio::spawn`) atau dijalankan setelah header respons terkirim (isi stream SSE) tidak ikut
//! tercatat.

use std::collections::{HashMap, VecDeque};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Request yang disimpan per rute.
pub const DEFAULT_PER_ROUTE: usize = 25;
/// Query per request yang disimpan; sisanya hanya dihitung.
const MAX_QUERIES: usize = 200;
/// Peringatan/error per request yang disimpan.
const MAX_EVENTS: usize = 50;
/// Panjang teks SQL yang disimpan.
const MAX_SQL: usize = 4_000;
const MAX_MESSAGE: usize = 1_000;
/// Panjang nilai header dan query string yang disimpan.
const MAX_HEADER: usize = 500;
/// Header yang nilainya tidak pernah disimpan.
const REDACTED_HEADERS: [&str; 5] = [
    "authorization",
    "cookie",
    "set-cookie",
    "proxy-authorization",
    "x-api-key",
];
/// Bagian nama parameter query yang nilainya disensor (token OAuth, sandi, kunci).
const REDACTED_PARAMS: [&str; 7] = [
    "token",
    "code",
    "secret",
    "password",
    "key",
    "state",
    "signature",
];
const REDACTED: &str = "[disensor]";
/// Target event query sqlx.
const SQLX_TARGET: &str = "sqlx::query";

tokio::task_local! {
    static CURRENT: Arc<Mutex<Capture>>;
}

#[derive(Debug, Default)]
pub(crate) struct Capture {
    queries: Vec<QueryRecord>,
    queries_dropped: usize,
    events: Vec<EventRecord>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryRecord {
    pub sql: String,
    pub duration_ms: f64,
    pub rows_returned: Option<u64>,
    pub rows_affected: Option<u64>,
    /// Berapa kali teks SQL yang sama dijalankan dalam request ini (>1: kemungkinan N+1).
    pub repeated: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventRecord {
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestRecord {
    /// Urutan naik di proses ini.
    pub seq: u64,
    pub request_id: Option<String>,
    pub method: String,
    pub route: String,
    pub path: String,
    /// Query string (tanpa `?`), nilai parameter sensitif disensor.
    pub query: Option<String>,
    /// Path halaman browser yang mengirim request (dari header `Referer`, tanpa query), untuk
    /// mengelompokkan request per halaman. Kosong untuk klien tanpa `Referer` (curl, probe).
    pub page: Option<String>,
    pub status: u16,
    /// Header request; nilai cookie dan kredensial disensor.
    pub request_headers: Vec<(String, String)>,
    /// Header respons; `set-cookie` disensor.
    pub response_headers: Vec<(String, String)>,
    /// Waktu mulai, milidetik sejak epoch Unix.
    pub started_ms: u64,
    pub duration_ms: f64,
    pub queries: Vec<QueryRecord>,
    /// Query yang tidak disimpan karena melewati batas per request.
    pub queries_dropped: usize,
    pub db_ms: f64,
    pub events: Vec<EventRecord>,
}

/// Penyimpan request terbaru per rute (bukan global: dibawa [`crate::Telemetry`]).
#[derive(Debug)]
pub struct RequestLog {
    per_route: usize,
    seq: AtomicU64,
    routes: Mutex<HashMap<String, VecDeque<Arc<RequestRecord>>>>,
}

impl RequestLog {
    pub fn new(per_route: usize) -> Self {
        Self {
            per_route: per_route.max(1),
            seq: AtomicU64::new(0),
            routes: Mutex::new(HashMap::new()),
        }
    }

    /// Request terbaru (paling baru dulu), opsional untuk satu rute (`"GET /items/{id}"` atau
    /// hanya pola rutenya).
    pub fn recent(&self, route: Option<&str>, limit: usize) -> Vec<Arc<RequestRecord>> {
        let routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out: Vec<Arc<RequestRecord>> = routes
            .iter()
            .filter(|(key, _)| {
                route.is_none_or(|r| {
                    key.as_str() == r || key.split_once(' ').is_some_and(|(_, p)| p == r)
                })
            })
            .flat_map(|(_, list)| list.iter().cloned())
            .collect();
        out.sort_by_key(|r| std::cmp::Reverse(r.seq));
        out.truncate(limit);
        out
    }

    pub fn get(&self, seq: u64) -> Option<Arc<RequestRecord>> {
        let routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        routes
            .values()
            .flat_map(|l| l.iter())
            .find(|r| r.seq == seq)
            .cloned()
    }

    pub(crate) fn begin() -> Arc<Mutex<Capture>> {
        Arc::new(Mutex::new(Capture::default()))
    }

    /// Menjalankan `fut` dengan penangkap aktif untuk task ini.
    pub(crate) async fn scope<F: Future>(capture: Arc<Mutex<Capture>>, fut: F) -> F::Output {
        CURRENT.scope(capture, fut).await
    }

    pub(crate) fn finish(&self, head: Head, capture: &Mutex<Capture>) {
        let capture = std::mem::take(&mut *capture.lock().unwrap_or_else(PoisonError::into_inner));
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for q in &capture.queries {
            *counts.entry(q.sql.as_str()).or_default() += 1;
        }
        let repeated: Vec<usize> = capture
            .queries
            .iter()
            .map(|q| counts[q.sql.as_str()])
            .collect();
        let mut queries = capture.queries.clone();
        for (q, n) in queries.iter_mut().zip(repeated) {
            q.repeated = n;
        }
        let record = RequestRecord {
            seq: self.seq.fetch_add(1, Ordering::Relaxed) + 1,
            db_ms: queries
                .iter()
                .map(|q| q.duration_ms)
                .fold(0.0, |a, b| a + b),
            request_id: head.request_id,
            method: head.method.clone(),
            route: head.route.clone(),
            path: head.path,
            query: head.query,
            page: head.page,
            status: head.status,
            request_headers: head.request_headers,
            response_headers: head.response_headers,
            started_ms: head.started_ms,
            duration_ms: head.duration_ms,
            queries,
            queries_dropped: capture.queries_dropped,
            events: capture.events,
        };
        let key = format!("{} {}", head.method, head.route);
        let mut routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        let list = routes.entry(key).or_default();
        if list.len() == self.per_route {
            list.pop_front();
        }
        list.push_back(Arc::new(record));
    }
}

/// Data request yang diketahui middleware.
pub(crate) struct Head {
    pub request_id: Option<String>,
    pub method: String,
    pub route: String,
    pub path: String,
    pub query: Option<String>,
    pub page: Option<String>,
    pub status: u16,
    pub request_headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub started_ms: u64,
    pub duration_ms: f64,
}

/// Header sebagai pasangan teks, kredensial disensor, nilai panjang dipotong.
pub(crate) fn header_list(headers: &axum::http::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            let name = name.as_str().to_owned();
            let value = if REDACTED_HEADERS.contains(&name.as_str()) {
                REDACTED.to_owned()
            } else {
                clip(&String::from_utf8_lossy(value.as_bytes()), MAX_HEADER)
            };
            (name, value)
        })
        .collect()
}

/// Query string dengan nilai parameter sensitif disensor.
pub(crate) fn redact_query(query: &str) -> String {
    let parts: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((k, _))
                if REDACTED_PARAMS
                    .iter()
                    .any(|p| k.to_ascii_lowercase().contains(p)) =>
            {
                format!("{k}={REDACTED}")
            }
            _ => pair.to_owned(),
        })
        .collect();
    clip(&parts.join("&"), MAX_HEADER)
}

/// Path halaman dari nilai `Referer`: `https://host/sesi/1?x#y` → `/sesi/1`.
pub(crate) fn referer_path(referer: &str) -> Option<String> {
    let rest = match referer.split_once("://") {
        Some((_, after)) => &after[after.find('/')?..],
        None if referer.starts_with('/') => referer,
        None => return None,
    };
    let path = rest.split(['?', '#']).next().unwrap_or("/");
    Some(clip(if path.is_empty() { "/" } else { path }, MAX_HEADER))
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Layer `tracing` yang mengisi catatan request: query sqlx dan event WARN/ERROR.
///
/// Pasang di subscriber aplikasi, dengan filternya sendiri agar query sqlx (DEBUG) tertangkap
/// tanpa ikut tercetak di log: lihat [`CaptureLayer::filter`]. sqlx harus mengirim event query
/// minimal di level DEBUG (`ConnectOptions::log_statements(LevelFilter::Debug)`).
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureLayer;

impl CaptureLayer {
    /// Filter yang cocok: query sqlx dari DEBUG ke atas, event lain dari WARN ke atas.
    pub fn filter() -> tracing_subscriber::filter::Targets {
        tracing_subscriber::filter::Targets::new()
            .with_default(Level::WARN)
            .with_target(SQLX_TARGET, Level::DEBUG)
    }
}

impl<S: Subscriber> Layer<S> for CaptureLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let _ = CURRENT.try_with(|capture| {
            let meta = event.metadata();
            let mut fields = Fields::default();
            event.record(&mut fields);
            let mut c = capture.lock().unwrap_or_else(PoisonError::into_inner);
            if meta.target() == SQLX_TARGET {
                if c.queries.len() >= MAX_QUERIES {
                    c.queries_dropped += 1;
                    return;
                }
                let sql = fields
                    .statement
                    .filter(|s| !s.trim().is_empty())
                    .or(fields.summary)
                    .unwrap_or_default();
                c.queries.push(QueryRecord {
                    sql: clip(sql.trim(), MAX_SQL),
                    duration_ms: fields.elapsed_secs.unwrap_or(0.0) * 1000.0,
                    rows_returned: fields.rows_returned,
                    rows_affected: fields.rows_affected,
                    repeated: 1,
                });
            } else if *meta.level() <= Level::WARN && c.events.len() < MAX_EVENTS {
                c.events.push(EventRecord {
                    level: meta.level().to_string(),
                    target: meta.target().to_owned(),
                    message: clip(&fields.text(), MAX_MESSAGE),
                });
            }
        });
    }
}

#[derive(Default)]
struct Fields {
    summary: Option<String>,
    statement: Option<String>,
    elapsed_secs: Option<f64>,
    rows_returned: Option<u64>,
    rows_affected: Option<u64>,
    message: Option<String>,
    other: Vec<(String, String)>,
}

impl Fields {
    /// Pesan event ditambah field lain sebagai `k=v`.
    fn text(&self) -> String {
        let mut out = self.message.clone().unwrap_or_default();
        for (k, v) in &self.other {
            out.push_str(&format!(" {k}={v}"));
        }
        out
    }
}

impl Visit for Fields {
    fn record_f64(&mut self, field: &Field, value: f64) {
        match field.name() {
            "elapsed_secs" => self.elapsed_secs = Some(value),
            name => self.other.push((name.to_owned(), value.to_string())),
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "rows_returned" => self.rows_returned = Some(value),
            "rows_affected" => self.rows_affected = Some(value),
            name => self.other.push((name.to_owned(), value.to_string())),
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "summary" => self.summary = Some(value.to_owned()),
            "db.statement" => self.statement = Some(value.to_owned()),
            "message" => self.message = Some(value.to_owned()),
            name => self.other.push((name.to_owned(), value.to_owned())),
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        match field.name() {
            "message" => self.message = Some(format!("{value:?}")),
            // `elapsed` versi teks; `elapsed_secs` sudah dicatat.
            "elapsed" | "slow_threshold" => {}
            name => self.other.push((name.to_owned(), format!("{value:?}"))),
        }
    }
}

fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn referer_becomes_page_path() {
        assert_eq!(
            referer_path("http://localhost:5173/sesi/abc?x=1#top").as_deref(),
            Some("/sesi/abc")
        );
        assert_eq!(referer_path("https://a.b").as_deref(), None);
        assert_eq!(referer_path("https://a.b/").as_deref(), Some("/"));
        assert_eq!(referer_path("/kelola").as_deref(), Some("/kelola"));
        assert_eq!(referer_path("garbage"), None);
    }

    #[test]
    fn sensitive_query_values_are_redacted() {
        assert_eq!(
            redact_query("page=2&code=abc&access_token=x&q=hi"),
            "page=2&code=[disensor]&access_token=[disensor]&q=hi"
        );
    }

    #[test]
    fn credential_headers_are_redacted() {
        let mut h = axum::http::HeaderMap::new();
        h.insert("cookie", "sid=secret".parse().unwrap());
        h.insert("accept", "text/html".parse().unwrap());
        let list = header_list(&h);
        assert!(list.contains(&("cookie".into(), REDACTED.into())));
        assert!(list.contains(&("accept".into(), "text/html".into())));
    }
}
