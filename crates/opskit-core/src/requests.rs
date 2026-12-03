//! Catatan request dari aplikasi (`opskit-axum`, `GET /requests`): request terbaru per rute
//! beserta query SQL dan peringatannya. Struct di sini hanya bentuk data di kabel.

use serde::{Deserialize, Serialize};

use crate::metrics::{MetricsError, SCRAPE_TIMEOUT};

/// Query yang dijalankan sama persis lebih dari ini dalam satu request ditandai (N+1).
pub const REPEATED_QUERY_WARN: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryRecord {
    pub sql: String,
    pub duration_ms: f64,
    pub rows_returned: Option<u64>,
    pub rows_affected: Option<u64>,
    pub repeated: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecord {
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestRecord {
    pub seq: u64,
    pub request_id: Option<String>,
    pub method: String,
    pub route: String,
    pub path: String,
    /// Field di bawah ini ditambahkan belakangan: kosong untuk aplikasi dengan opskit-axum lama.
    #[serde(default)]
    pub query: Option<String>,
    /// Path halaman browser asal request (header `Referer`).
    #[serde(default)]
    pub page: Option<String>,
    pub status: u16,
    #[serde(default)]
    pub request_headers: Vec<(String, String)>,
    #[serde(default)]
    pub response_headers: Vec<(String, String)>,
    pub started_ms: u64,
    pub duration_ms: f64,
    pub queries: Vec<QueryRecord>,
    pub queries_dropped: usize,
    pub db_ms: f64,
    pub events: Vec<EventRecord>,
}

impl RequestRecord {
    /// Query yang diulang berkali-kali dalam request ini (kemungkinan N+1).
    pub fn repeated_queries(&self) -> usize {
        self.queries
            .iter()
            .filter(|q| q.repeated > REPEATED_QUERY_WARN)
            .count()
    }
}

/// Satu request menurut nomor urutnya (`None` bila sudah tergeser dari penyimpanan).
pub async fn fetch_one(
    client: &reqwest::Client,
    url: &str,
    seq: u64,
) -> Result<Option<RequestRecord>, MetricsError> {
    let one = format!("{}/{seq}", url.trim_end_matches('/'));
    let fail = |reason: String| MetricsError::Fetch {
        url: one.clone(),
        reason,
    };
    let resp = client
        .get(&one)
        .timeout(SCRAPE_TIMEOUT)
        .send()
        .await
        .map_err(|e| fail(e.to_string()))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(fail(format!("status {}", resp.status())));
    }
    resp.json().await.map(Some).map_err(|e| fail(e.to_string()))
}

/// Request terbaru, opsional untuk satu rute (`"GET /items/{id}"` atau pola rutenya saja).
pub async fn fetch(
    client: &reqwest::Client,
    url: &str,
    route: Option<&str>,
    limit: usize,
) -> Result<Vec<RequestRecord>, MetricsError> {
    let fail = |reason: String| MetricsError::Fetch {
        url: url.to_owned(),
        reason,
    };
    let mut query = vec![("limit", limit.to_string())];
    if let Some(r) = route {
        query.push(("route", r.to_owned()));
    }
    let resp = client
        .get(url)
        .query(&query)
        .timeout(SCRAPE_TIMEOUT)
        .send()
        .await
        .map_err(|e| fail(e.to_string()))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(fail(format!("status {status}: {body}")));
    }
    resp.json().await.map_err(|e| fail(e.to_string()))
}
