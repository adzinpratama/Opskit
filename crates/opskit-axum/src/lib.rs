//! Telemetri untuk aplikasi Axum, dalam format yang dibaca `opskit`.
//!
//! - [`Telemetry`]: registry metrik **eksplisit** (bukan global). Bagian aplikasi mendaftarkan
//!   metriknya sendiri; nilai yang hanya bisa dibaca saat itu diisi lewat [`Telemetry::on_scrape`].
//! - [`middleware`]: jumlah, status, lama, dan request berjalan per **pola rute** (`MatchedPath`),
//!   bukan path mentah, agar jumlah deret tetap kecil.
//! - [`RequestLog`] + [`CaptureLayer`] (opsional, [`Telemetry::with_request_log`]): request
//!   terbaru per rute beserta query SQL dan peringatannya, di `GET /requests` listener internal.
//! - [`router`] / [`serve`]: listener `GET /metrics` terpisah yang hanya untuk alamat internal,
//!   sehingga metrik tidak pernah ikut terbuka di port publik aplikasi.
//!
//! ```no_run
//! # async fn run() -> std::io::Result<()> {
//! use std::sync::Arc;
//! use axum::{Router, middleware, routing::get};
//! use opskit_axum::Telemetry;
//!
//! let telemetry = Arc::new(Telemetry::new("myapp"));
//! let app: Router = Router::new()
//!     .route("/items/{id}", get(|| async { "ok" }))
//!     .layer(middleware::from_fn_with_state(telemetry.http_meter(), opskit_axum::middleware));
//! opskit_axum::serve("127.0.0.1:9464".parse().unwrap(), Arc::clone(&telemetry), std::future::pending()).await?;
//! # Ok(()) }
//! ```

use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axum::Json;
use axum::Router;
use axum::extract::{MatchedPath, Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
pub use prometheus_client;
use prometheus_client::encoding::EncodeLabelSet;
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::Family;
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::metrics::histogram::Histogram;
use prometheus_client::registry::{Metric, Registry};
use serde::Deserialize;

mod requests;
use requests::Head;
pub use requests::{
    CaptureLayer, DEFAULT_PER_ROUTE, EventRecord, QueryRecord, RequestLog, RequestRecord,
};

/// Jalur metrik di listener internal.
pub const METRICS_PATH: &str = "/metrics";
/// Jalur catatan request di listener internal (bila [`Telemetry::with_request_log`]).
pub const REQUESTS_PATH: &str = "/requests";
/// Header ID request yang dicatat bila ada (di respons atau request).
const REQUEST_ID_HEADER: &str = "x-request-id";
/// Batas jumlah request per jawaban `GET /requests`.
const MAX_REQUESTS_LIMIT: usize = 200;
/// Label rute untuk request yang tidak cocok dengan rute mana pun (aset statis, SPA, 404).
pub const UNMATCHED_ROUTE: &str = "(other)";
/// Batas bucket latensi (detik): 5 ms sampai 60 detik, cukup untuk request cepat maupun
/// pekerjaan panjang (mis. jawaban AI).
pub const LATENCY_BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 20.0, 40.0, 60.0,
];
const OPENMETRICS_CONTENT_TYPE: &str = "application/openmetrics-text; version=1.0.0; charset=utf-8";

type Probe = Box<dyn Fn() + Send + Sync>;

/// Histogram latensi dengan [`LATENCY_BUCKETS`].
pub fn latency_histogram() -> Histogram {
    Histogram::new(LATENCY_BUCKETS)
}

/// Family histogram latensi (konstruktor berupa fungsi agar tipenya bisa disimpan di struct).
pub type LatencyFamily<L> = Family<L, Histogram, fn() -> Histogram>;

pub fn latency_family<L>() -> LatencyFamily<L>
where
    L: Clone + std::hash::Hash + Eq,
{
    Family::new_with_constructor(latency_histogram)
}

pub struct Telemetry {
    registry: Mutex<Registry>,
    probes: Mutex<Vec<Probe>>,
    http: HttpMeter,
}

impl std::fmt::Debug for Telemetry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Telemetry").finish_non_exhaustive()
    }
}

impl Telemetry {
    /// `prefix` menjadi awalan semua nama metrik (`myapp_http_requests_total`).
    pub fn new(prefix: &str) -> Self {
        let telemetry = Self {
            registry: Mutex::new(Registry::with_prefix(prefix)),
            probes: Mutex::new(Vec::new()),
            http: HttpMeter::new(),
        };
        telemetry.http.register(&telemetry);
        telemetry
    }

    /// Mendaftarkan satu metrik. `name` tanpa awalan; counter otomatis diberi `_total`.
    pub fn register(&self, name: &str, help: &str, metric: impl Metric) {
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .register(name, help, metric);
    }

    /// Fungsi yang dijalankan tepat sebelum metrik dibaca, untuk mengisi gauge dari state yang
    /// tidak dilacak terus-menerus (mis. jumlah koneksi pool, isi cache).
    pub fn on_scrape(&self, probe: impl Fn() + Send + Sync + 'static) {
        self.probes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(probe));
    }

    /// Semua metrik dalam format teks OpenMetrics.
    pub fn render(&self) -> String {
        for probe in self
            .probes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            probe();
        }
        let mut out = String::new();
        let registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(e) = prometheus_client::encoding::text::encode(&mut out, &registry) {
            tracing::warn!(error = %e, "metrik gagal di-encode");
        }
        out
    }

    /// State untuk [`middleware`].
    pub fn http_meter(&self) -> HttpMeter {
        self.http.clone()
    }

    /// Menyimpan `per_route` request terbaru per rute, dengan query dan peringatannya, untuk
    /// `GET /requests`. Butuh [`CaptureLayer`] terpasang di subscriber `tracing` aplikasi.
    #[must_use]
    pub fn with_request_log(mut self, per_route: usize) -> Self {
        self.http.requests = Some(Arc::new(RequestLog::new(per_route)));
        self
    }

    /// Catatan request, bila diaktifkan.
    pub fn request_log(&self) -> Option<&Arc<RequestLog>> {
        self.http.requests.as_ref()
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RouteLabels {
    method: String,
    route: String,
    status: u16,
}

/// Metrik HTTP: `http_requests`, `http_request_duration_seconds`, `http_in_flight`.
#[derive(Clone, Debug)]
pub struct HttpMeter {
    counts: Family<RouteLabels, Counter>,
    in_flight: Gauge,
    latency: LatencyFamily<RouteLabels>,
    requests: Option<Arc<RequestLog>>,
}

impl HttpMeter {
    fn new() -> Self {
        Self {
            counts: Family::default(),
            in_flight: Gauge::default(),
            latency: latency_family(),
            requests: None,
        }
    }

    fn register(&self, t: &Telemetry) {
        t.register(
            "http_requests",
            "Request HTTP per rute dan status",
            self.counts.clone(),
        );
        t.register(
            "http_request_duration_seconds",
            "Lama request HTTP per rute sampai header respons terkirim",
            self.latency.clone(),
        );
        t.register(
            "http_in_flight",
            "Request HTTP yang sedang dilayani (stream dihitung sampai header terkirim)",
            self.in_flight.clone(),
        );
    }
}

/// Mengukur setiap request. Pasang dengan
/// `axum::middleware::from_fn_with_state(telemetry.http_meter(), opskit_axum::middleware)`.
pub async fn middleware(State(meter): State<HttpMeter>, req: Request, next: Next) -> Response {
    let method = req.method().as_str().to_owned();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| UNMATCHED_ROUTE.to_owned(), |p| p.as_str().to_owned());
    let path = req.uri().path().to_owned();
    let request_id = header_text(req.headers());
    // Detail request hanya disalin bila catatan request aktif.
    let detail = meter.requests.as_ref().map(|_| {
        let page = req
            .headers()
            .get(header::REFERER)
            .and_then(|v| v.to_str().ok())
            .and_then(requests::referer_path);
        let query = req.uri().query().map(requests::redact_query);
        (page, query, requests::header_list(req.headers()))
    });
    meter.in_flight.inc();
    let started = Instant::now();
    let started_ms = requests::now_ms();
    let (response, capture) = match &meter.requests {
        Some(_) => {
            let capture = RequestLog::begin();
            let response = RequestLog::scope(Arc::clone(&capture), next.run(req)).await;
            (response, Some(capture))
        }
        None => (next.run(req).await, None),
    };
    meter.in_flight.dec();
    let elapsed = started.elapsed().as_secs_f64();
    let status = response.status().as_u16();
    if let (Some(log), Some(capture), Some((page, query, request_headers))) =
        (&meter.requests, capture, detail)
    {
        log.finish(
            Head {
                request_id: header_text(response.headers()).or(request_id),
                method: method.clone(),
                route: route.clone(),
                path,
                query,
                page,
                status,
                request_headers,
                response_headers: requests::header_list(response.headers()),
                started_ms,
                duration_ms: elapsed * 1000.0,
            },
            &capture,
        );
    }
    let labels = RouteLabels {
        method,
        route,
        status,
    };
    meter.counts.get_or_create(&labels).inc();
    meter.latency.get_or_create(&labels).observe(elapsed);
    response
}

fn header_text(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get(REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

/// Router listener internal: `GET /metrics`, dan `GET /requests[?route=…&limit=…]` serta
/// `GET /requests/{seq}` bila catatan request aktif.
pub fn router(telemetry: Arc<Telemetry>) -> Router {
    Router::new()
        .route(METRICS_PATH, get(serve_metrics))
        .route(REQUESTS_PATH, get(list_requests))
        .route(&format!("{REQUESTS_PATH}/{{seq}}"), get(one_request))
        .with_state(telemetry)
}

#[derive(Deserialize)]
struct RequestsQuery {
    /// `"GET /items/{id}"` atau hanya pola rute.
    route: Option<String>,
    limit: Option<usize>,
}

fn requests_disabled() -> Response {
    (
        StatusCode::NOT_FOUND,
        "catatan request tidak aktif (Telemetry::with_request_log)",
    )
        .into_response()
}

async fn list_requests(
    State(telemetry): State<Arc<Telemetry>>,
    Query(q): Query<RequestsQuery>,
) -> Response {
    let Some(log) = telemetry.request_log() else {
        return requests_disabled();
    };
    let limit = q.limit.unwrap_or(DEFAULT_PER_ROUTE).min(MAX_REQUESTS_LIMIT);
    Json(log.recent(q.route.as_deref(), limit)).into_response()
}

async fn one_request(State(telemetry): State<Arc<Telemetry>>, Path(seq): Path<u64>) -> Response {
    let Some(log) = telemetry.request_log() else {
        return requests_disabled();
    };
    match log.get(seq) {
        Some(r) => Json(r).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve_metrics(State(telemetry): State<Arc<Telemetry>>) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, OPENMETRICS_CONTENT_TYPE)],
        telemetry.render(),
    )
        .into_response()
}

/// Mendengarkan `addr` (gunakan alamat internal, mis. `127.0.0.1:9464`) di task latar sampai
/// `shutdown` selesai. Gagal hanya jika alamatnya tidak bisa dipakai.
pub async fn serve(
    addr: SocketAddr,
    telemetry: Arc<Telemetry>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, path = METRICS_PATH, "metrik tersedia");
    tokio::spawn(async move {
        let server = axum::serve(listener, router(telemetry)).with_graceful_shutdown(shutdown);
        if let Err(e) = server.await {
            tracing::error!(error = %e, "listener metrik berhenti");
        }
    });
    Ok(())
}

/// Ukuran pool koneksi sqlx PostgreSQL sebagai metrik `db_pool_*` (dibaca saat scrape).
#[cfg(feature = "sqlx-postgres")]
pub fn observe_pg_pool(telemetry: &Telemetry, pool: &sqlx::PgPool) {
    let size = Gauge::<i64>::default();
    let idle = Gauge::<i64>::default();
    let max = Gauge::<i64>::default();
    telemetry.register(
        "db_pool_connections",
        "Koneksi terbuka di pool",
        size.clone(),
    );
    telemetry.register("db_pool_idle", "Koneksi pool yang menganggur", idle.clone());
    telemetry.register("db_pool_max", "Batas koneksi pool", max.clone());
    max.set(i64::from(pool.options().get_max_connections()));
    let pool = pool.clone();
    telemetry.on_scrape(move || {
        size.set(i64::from(pool.size()));
        idle.set(i64::try_from(pool.num_idle()).unwrap_or(i64::MAX));
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use axum::body::{Body, to_bytes};
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn renders_registered_metrics_and_runs_probes() {
        let t = Telemetry::new("demo");
        let gauge = Gauge::<i64>::default();
        t.register("things", "Jumlah benda", gauge.clone());
        let g = gauge.clone();
        t.on_scrape(move || {
            g.set(7);
        });
        let out = t.render();
        assert!(out.contains("demo_things 7"), "{out}");
        assert!(out.contains("demo_http_in_flight"), "{out}");
        assert!(out.ends_with("# EOF\n"));
    }

    /// Handler yang menjalankan dua query identik (format event sama dengan sqlx) dan satu
    /// peringatan.
    async fn handler_with_queries() -> &'static str {
        for _ in 0..2 {
            tracing::debug!(
                target: "sqlx::query",
                summary = "select * from items …",
                db.statement = "\n\nselect * from items where id = $1\n",
                rows_affected = 0u64,
                rows_returned = 1u64,
                elapsed_secs = 0.003,
            );
        }
        tracing::warn!(code = "x", "hati-hati");
        "ok"
    }

    #[tokio::test]
    async fn request_log_captures_queries_and_warnings_per_route() {
        use tracing_subscriber::layer::SubscriberExt;
        let subscriber = tracing_subscriber::registry().with(
            tracing_subscriber::Layer::with_filter(CaptureLayer, CaptureLayer::filter()),
        );
        let _guard = tracing::subscriber::set_default(subscriber);

        let t = Arc::new(Telemetry::new("demo").with_request_log(2));
        let app = Router::new()
            .route("/items/{id}", get(handler_with_queries))
            .layer(axum::middleware::from_fn_with_state(
                t.http_meter(),
                middleware,
            ));
        for i in 0..3 {
            app.clone()
                .oneshot(
                    HttpRequest::get(format!("/items/{i}"))
                        .header("x-request-id", format!("req-{i}"))
                        .header("referer", "http://localhost:5173/sesi/9?tab=1")
                        .header("cookie", "sid=rahasia")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
        }
        let res = router(Arc::clone(&t))
            .oneshot(
                HttpRequest::get("/requests?route=/items/{id}")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let list = list.as_array().unwrap();
        assert_eq!(list.len(), 2, "hanya 2 terakhir per rute disimpan");
        let newest = &list[0];
        assert_eq!(newest["request_id"], "req-2");
        assert_eq!(newest["path"], "/items/2");
        assert_eq!(newest["page"], "/sesi/9");
        assert!(
            !newest.to_string().contains("rahasia"),
            "cookie tidak boleh tersimpan"
        );
        assert_eq!(newest["queries"].as_array().unwrap().len(), 2);
        assert_eq!(
            newest["queries"][0]["sql"],
            "select * from items where id = $1"
        );
        assert_eq!(newest["queries"][0]["repeated"], 2);
        assert!((newest["db_ms"].as_f64().unwrap() - 6.0).abs() < 1e-6);
        assert_eq!(newest["events"][0]["level"], "WARN");
        assert!(
            newest["events"][0]["message"]
                .as_str()
                .unwrap()
                .contains("hati-hati code=x")
        );

        let seq = newest["seq"].as_u64().unwrap();
        let one = router(Arc::clone(&t))
            .oneshot(
                HttpRequest::get(format!("/requests/{seq}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(one.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn requests_endpoint_is_off_without_request_log() {
        let t = Arc::new(Telemetry::new("demo"));
        let res = router(t)
            .oneshot(HttpRequest::get("/requests").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn requests_are_labelled_by_route_pattern() {
        let t = Arc::new(Telemetry::new("demo"));
        let app = Router::new()
            .route("/items/{id}", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn_with_state(
                t.http_meter(),
                middleware,
            ));
        for path in ["/items/1", "/items/2", "/nope"] {
            app.clone()
                .oneshot(HttpRequest::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
        }
        let res = router(Arc::clone(&t))
            .oneshot(HttpRequest::get(METRICS_PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let body = String::from_utf8(
            to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            body.contains(
                r#"demo_http_requests_total{method="GET",route="/items/{id}",status="200"} 2"#
            ),
            "{body}"
        );
        assert!(body.contains(r#"route="(other)",status="404""#), "{body}");
        assert!(!body.contains("/items/1"));
    }
}
