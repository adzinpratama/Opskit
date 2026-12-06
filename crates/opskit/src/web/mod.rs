//! `opskit web`: dashboard di browser. Aset statis tertanam di binary; data lewat
//! `GET /api/snapshot` dan stream SSE `/api/live` (potret) serta `/api/logs` (log).
//!
//! Hanya mendengarkan alamat loopback: untuk server, buka lewat `ssh -L`. Aksi yang mengubah
//! sesuatu (deploy, reset statistik, EXPLAIN ANALYZE) tidak tersedia di sini, hanya di CLI.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::Stream;
use opskit_core::config::{Monitor, Ops};
use opskit_core::logs::{self, Filter, LogLine};
use opskit_core::pg::Inspector;
use opskit_core::snapshot::{Collector, DbDepth, Snapshot};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::error::{AppError, AppResult};

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_JS: &str = include_str!("assets/app.js");
const APP_CSS: &str = include_str!("assets/app.css");
/// Baris log awal per klien.
const LOG_BACKLOG: u32 = 200;
const LOG_BUFFER: usize = 256;
const SSE_KEEPALIVE: Duration = Duration::from_secs(15);

type Latest = watch::Receiver<Option<Arc<Snapshot>>>;

#[derive(Clone)]
pub struct WebState {
    latest: Latest,
    inspector: Option<Arc<Inspector>>,
    monitor: Arc<Monitor>,
    http: reqwest::Client,
    /// Ambang query lambat dari `[database].slow_query_ms`.
    slow_query_ms: f64,
}

pub async fn serve(
    ops: Ops,
    target: Option<String>,
    addr: SocketAddr,
    interval: Duration,
) -> AppResult {
    if !addr.ip().is_loopback() {
        return Err(AppError::Usage(format!(
            "dashboard web hanya boleh di alamat loopback (127.0.0.1/::1), bukan {addr}; untuk server pakai `ssh -L`"
        )));
    }
    let monitor = Arc::new(ops.monitor(target.as_deref())?);
    let inspector = match &monitor.database_url_env {
        Some(env) => match ops.database_url(env) {
            Ok(url) => Inspector::connect(&url).await.ok().map(Arc::new),
            Err(_) => None,
        },
        None => None,
    };
    let slow_query_ms = ops.slow_query_ms();
    let mut collector = Collector::new(ops, target.as_deref()).await?;
    let (tx, latest) = watch::channel(None);
    tokio::spawn(async move {
        loop {
            let s = collector.collect(DbDepth::Full).await;
            if tx.send(Some(Arc::new(s))).is_err() {
                return;
            }
            tokio::time::sleep(interval).await;
        }
    });
    let app = router(WebState {
        latest,
        inspector,
        monitor,
        http: reqwest::Client::new(),
        slow_query_ms,
    });
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Dashboard: http://{addr}  (Ctrl+C untuk berhenti)");
    // Tanpa graceful shutdown: stream SSE (`/api/live`, `/api/logs`) dari tab yang terbuka tidak
    // pernah selesai sendiri, jadi menunggunya membuat Ctrl+C tidak pernah berhenti. Dashboard
    // hanya membaca, jadi koneksi cukup diputus; pembaca log mati lewat `kill_on_drop`.
    tokio::select! {
        res = axum::serve(listener, app) => res?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}

pub fn router(state: WebState) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { asset("text/html; charset=utf-8", INDEX_HTML) }),
        )
        .route(
            "/app.js",
            get(|| async { asset("text/javascript; charset=utf-8", APP_JS) }),
        )
        .route(
            "/app.css",
            get(|| async { asset("text/css; charset=utf-8", APP_CSS) }),
        )
        .route("/api/snapshot", get(snapshot))
        .route("/api/live", get(live))
        .route("/api/logs", get(log_stream))
        .route("/api/explain", post(explain))
        .route("/api/requests", get(recent_requests))
        .route("/api/requests/{seq}", get(one_request))
        .route("/api/meta", get(meta))
        .with_state(state)
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn snapshot(State(st): State<WebState>) -> Response {
    let latest = st.latest.borrow().clone();
    match latest {
        Some(s) => Json(s.as_ref()).into_response(),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "data pertama belum ada" })),
        )
            .into_response(),
    }
}

fn snapshot_event(s: &Snapshot) -> Event {
    Event::default()
        .event("snapshot")
        .json_data(s)
        .unwrap_or_else(|e| Event::default().event("error").data(e.to_string()))
}

async fn live(State(st): State<WebState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = futures::stream::unfold((st.latest, true), |(mut rx, first)| async move {
        if !first && rx.changed().await.is_err() {
            return None;
        }
        let current = rx.borrow_and_update().clone();
        let event = current.map_or_else(
            || Event::default().comment("menunggu"),
            |s| snapshot_event(&s),
        );
        Some((Ok(event), (rx, false)))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(SSE_KEEPALIVE))
}

async fn log_stream(State(st): State<WebState>) -> Response {
    let Some(source) = st.monitor.logs.clone() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "[logs] tidak dikonfigurasi" })),
        )
            .into_response();
    };
    let inv = logs::command(&source, true, LOG_BACKLOG, st.monitor.ssh_host.as_deref());
    let (tx, rx) = mpsc::channel::<LogLine>(LOG_BUFFER);
    // Klien pergi → penerima dibuang → `stream` berhenti dan proses pembaca log dimatikan.
    tokio::spawn(async move {
        let _ = logs::stream(&inv, Filter::default(), tx).await;
    });
    let events = futures::stream::unfold(rx, |mut rx| async move {
        let line = rx.recv().await?;
        let event = Event::default()
            .event("log")
            .json_data(&line)
            .unwrap_or_else(|_| Event::default().comment("baris rusak"));
        Some((Ok::<_, Infallible>(event), rx))
    });
    Sse::new(events)
        .keep_alive(KeepAlive::new().interval(SSE_KEEPALIVE))
        .into_response()
}

/// Request per panggilan dari browser: bawaan dan batas atas (batas opskit-axum juga 200).
const REQUESTS_LIMIT: usize = 50;
const REQUESTS_MAX: usize = 200;

#[derive(Deserialize)]
struct RequestsQuery {
    route: Option<String>,
    limit: Option<usize>,
}

/// Jalur probe yang dipanggil opskit sendiri, agar dashboard bisa menyembunyikannya dari daftar
/// request.
async fn meta(State(st): State<WebState>) -> Json<serde_json::Value> {
    let probes: Vec<&str> = [
        Some(st.monitor.health.as_str()),
        st.monitor.ready.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect();
    Json(json!({
        "probes": probes,
        "requests": st.monitor.requests_url.is_some(),
        "logs": st.monitor.logs.is_some(),
        "slow_query_ms": st.slow_query_ms,
    }))
}

fn requests_unknown() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "requests_url tidak diketahui (isi app.metrics_url atau app.requests_url)" })),
    )
        .into_response()
}

/// Satu request menurut nomor urutnya.
async fn one_request(State(st): State<WebState>, Path(seq): Path<u64>) -> Response {
    let Some(url) = &st.monitor.requests_url else {
        return requests_unknown();
    };
    match opskit_core::requests::fetch_one(&st.http, url, seq).await {
        Ok(Some(r)) => Json(r).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "request ini sudah tergeser dari penyimpanan aplikasi" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Request terbaru (opsional satu rute), diteruskan dari listener internal aplikasi
/// (`opskit-axum`).
async fn recent_requests(State(st): State<WebState>, Query(q): Query<RequestsQuery>) -> Response {
    let Some(url) = &st.monitor.requests_url else {
        return requests_unknown();
    };
    let limit = q.limit.unwrap_or(REQUESTS_LIMIT).min(REQUESTS_MAX);
    match opskit_core::requests::fetch(&st.http, url, q.route.as_deref(), limit).await {
        Ok(list) => Json(list).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ExplainRequest {
    sql: String,
}

/// Hanya rencana (tanpa ANALYZE): query tidak dijalankan dari browser.
async fn explain(State(st): State<WebState>, Json(req): Json<ExplainRequest>) -> Response {
    let Some(db) = &st.inspector else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "database tidak tersedia" })),
        )
            .into_response();
    };
    match db.explain(&req.sql, false).await {
        Ok(e) => Json(e).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use opskit_core::snapshot::{Probe, TrendPoint};
    use tower::ServiceExt;

    use super::*;

    fn state(snap: Option<Snapshot>) -> WebState {
        let (_tx, latest) = watch::channel(snap.map(Arc::new));
        WebState {
            latest,
            inspector: None,
            http: reqwest::Client::new(),
            slow_query_ms: 100.0,
            monitor: Arc::new(Monitor {
                base_url: "http://127.0.0.1:3000".into(),
                health: "/health".into(),
                ready: None,
                metrics_url: None,
                requests_url: None,
                database_url_env: None,
                logs: None,
                ssh_host: None,
            }),
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            project: "app".into(),
            at: "2026-12-01T10:00:00Z".into(),
            base_url: "http://127.0.0.1:3000".into(),
            live: Probe {
                ok: true,
                status: Some(200),
                ms: 1.0,
                body: None,
                error: None,
            },
            ready: None,
            metrics_error: None,
            totals: TrendPoint {
                t: 0.0,
                rps: None,
                p95_ms: None,
                error_pct: None,
                db_connections: None,
            },
            routes: Vec::new(),
            panels: Vec::new(),
            db: None,
            db_error: None,
            trend: Vec::new(),
        }
    }

    async fn call(app: Router, req: Request<Body>) -> (StatusCode, String) {
        let res = app.oneshot(req).await.unwrap();
        let status = res.status();
        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn serves_page_and_snapshot() {
        let (status, body) = call(
            router(state(None)),
            Request::get("/").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("<title>"));
        let (status, _) = call(
            router(state(None)),
            Request::get("/api/snapshot").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        let (status, body) = call(
            router(state(Some(snapshot()))),
            Request::get("/api/snapshot").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"project\":\"app\""));
    }

    #[tokio::test]
    async fn explain_and_logs_report_missing_configuration() {
        let req = Request::post("/api/explain")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"sql":"select 1"}"#))
            .unwrap();
        let (status, _) = call(router(state(None)), req).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        let (status, _) = call(
            router(state(None)),
            Request::get("/api/logs").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, body) = call(
            router(state(None)),
            Request::get("/api/requests?route=/x")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(body.contains("requests_url"));
    }

    #[tokio::test]
    async fn refuses_public_addresses() {
        let ops = opskit_core::config::Ops::parse(
            "[project]\nname=\"x\"\n[app]\nbase_url=\"http://127.0.0.1:1\"\nhealth=\"/h\"\n",
            std::path::Path::new("ops.toml"),
            std::path::PathBuf::from("."),
        )
        .unwrap();
        let err = serve(
            ops,
            None,
            "0.0.0.0:7070".parse().unwrap(),
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("loopback"));
    }
}
