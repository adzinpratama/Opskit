//! Telemetri untuk aplikasi Axum, dalam format yang dibaca `opskit`.
//!
//! - [`Telemetry`]: registry metrik **eksplisit** (bukan global). Bagian aplikasi mendaftarkan
//!   metriknya sendiri; nilai yang hanya bisa dibaca saat itu diisi lewat [`Telemetry::on_scrape`].
//! - [`middleware`]: jumlah, status, lama, dan request berjalan per **pola rute** (`MatchedPath`),
//!   bukan path mentah, agar jumlah deret tetap kecil.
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

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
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

/// Jalur metrik di listener internal.
pub const METRICS_PATH: &str = "/metrics";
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
    requests: Family<RouteLabels, Counter>,
    in_flight: Gauge,
    latency: LatencyFamily<RouteLabels>,
}

impl HttpMeter {
    fn new() -> Self {
        Self {
            requests: Family::default(),
            in_flight: Gauge::default(),
            latency: latency_family(),
        }
    }

    fn register(&self, t: &Telemetry) {
        t.register(
            "http_requests",
            "Request HTTP per rute dan status",
            self.requests.clone(),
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
    meter.in_flight.inc();
    let started = Instant::now();
    let response = next.run(req).await;
    meter.in_flight.dec();
    let labels = RouteLabels {
        method,
        route,
        status: response.status().as_u16(),
    };
    meter.requests.get_or_create(&labels).inc();
    meter
        .latency
        .get_or_create(&labels)
        .observe(started.elapsed().as_secs_f64());
    response
}

/// Router listener internal: `GET /metrics`.
pub fn router(telemetry: Arc<Telemetry>) -> Router {
    Router::new()
        .route(METRICS_PATH, get(serve_metrics))
        .with_state(telemetry)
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
