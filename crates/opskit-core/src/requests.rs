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

// ── Analisis query lambat ───────────────────────────────────────────────────

/// Urutan daftar query lambat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlowSort {
    /// Satu eksekusi terlama.
    Max,
    /// Rata-rata per eksekusi.
    Mean,
    /// Jumlah waktu semua eksekusi.
    Total,
    /// Paling sering dijalankan.
    Calls,
}

/// Asal eksekusi query: satu rute (`GET /x/{id}`) atau satu halaman (`/sesi/:id`).
#[derive(Debug, Clone, Serialize)]
pub struct Origin {
    pub name: String,
    pub calls: usize,
    pub max_ms: f64,
    pub total_ms: f64,
}

/// Request tempat query dijalankan paling lama.
#[derive(Debug, Clone, Serialize)]
pub struct SlowestCall {
    pub seq: u64,
    pub request_id: Option<String>,
    pub method: String,
    pub route: String,
    pub path: String,
    pub page: Option<String>,
    pub started_ms: u64,
    pub duration_ms: f64,
}

/// Satu teks SQL (spasi dirapikan) dengan statistik dari request yang tercatat.
#[derive(Debug, Clone, Serialize)]
pub struct SlowQuery {
    pub sql: String,
    pub calls: usize,
    pub max_ms: f64,
    pub mean_ms: f64,
    pub p95_ms: f64,
    pub total_ms: f64,
    /// Eksekusi pada atau di atas ambang lambat.
    pub slow_calls: usize,
    /// Rute asal, yang paling lama dulu.
    pub routes: Vec<Origin>,
    /// Halaman asal (path dari `Referer`, ID diganti `:id`), yang paling lama dulu. Request tanpa
    /// halaman tidak dihitung di sini.
    pub pages: Vec<Origin>,
    pub slowest: SlowestCall,
}

/// Path halaman dengan segmen yang mirip ID diganti `:id`, agar `/sesi/3f2a…` dan `/sesi/91b0…`
/// menjadi satu halaman. Aturan sama dengan dashboard web.
pub fn page_key(page: &str) -> String {
    let joined = page
        .split('/')
        .map(|seg| if looks_like_id(seg) { ":id" } else { seg })
        .collect::<Vec<_>>()
        .join("/");
    let trimmed = joined.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn looks_like_id(seg: &str) -> bool {
    const LONG_TOKEN: usize = 24;
    const LONG_HEX: usize = 16;
    if seg.is_empty() {
        return false;
    }
    let digits = seg.bytes().all(|b| b.is_ascii_digit());
    let hex = seg.bytes().all(|b| b.is_ascii_hexdigit());
    let uuid = seg.len() == 36
        && seg.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    let token = seg.len() >= LONG_TOKEN
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    digits || uuid || (hex && seg.len() >= LONG_HEX) || token
}

/// Query dari `records` dikelompokkan per teks SQL lalu diurutkan dari yang paling lambat
/// menurut `sort`. `slow_ms` hanya dipakai untuk menghitung `slow_calls`.
pub fn slow_queries(records: &[RequestRecord], slow_ms: f64, sort: SlowSort) -> Vec<SlowQuery> {
    struct Acc {
        sql: String,
        times: Vec<f64>,
        routes: Vec<Origin>,
        pages: Vec<Origin>,
        slowest: (f64, usize),
    }
    fn add(list: &mut Vec<Origin>, name: String, ms: f64) {
        match list.iter_mut().find(|o| o.name == name) {
            Some(o) => {
                o.calls += 1;
                o.total_ms += ms;
                o.max_ms = o.max_ms.max(ms);
            }
            None => list.push(Origin {
                name,
                calls: 1,
                max_ms: ms,
                total_ms: ms,
            }),
        }
    }
    let mut groups: Vec<Acc> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (ri, r) in records.iter().enumerate() {
        for q in &r.queries {
            let sql = q.sql.split_whitespace().collect::<Vec<_>>().join(" ");
            let gi = *index.entry(sql.clone()).or_insert_with(|| {
                groups.push(Acc {
                    sql,
                    times: Vec::new(),
                    routes: Vec::new(),
                    pages: Vec::new(),
                    slowest: (f64::NEG_INFINITY, ri),
                });
                groups.len() - 1
            });
            let g = &mut groups[gi];
            let ms = q.duration_ms;
            g.times.push(ms);
            add(&mut g.routes, format!("{} {}", r.method, r.route), ms);
            if let Some(page) = &r.page {
                add(&mut g.pages, page_key(page), ms);
            }
            if ms > g.slowest.0 {
                g.slowest = (ms, ri);
            }
        }
    }
    let by_max = |a: &Origin, b: &Origin| b.max_ms.total_cmp(&a.max_ms);
    let mut out: Vec<SlowQuery> = groups
        .into_iter()
        .map(|mut g| {
            g.times.sort_by(f64::total_cmp);
            let calls = g.times.len();
            let total_ms: f64 = g.times.iter().sum();
            let p95_idx = ((calls as f64) * 0.95).ceil() as usize;
            g.routes.sort_by(by_max);
            g.pages.sort_by(by_max);
            let r = &records[g.slowest.1];
            SlowQuery {
                calls,
                max_ms: g.times.last().copied().unwrap_or(0.0),
                mean_ms: total_ms / calls.max(1) as f64,
                p95_ms: g.times[p95_idx.clamp(1, calls) - 1],
                total_ms,
                slow_calls: g.times.iter().filter(|t| **t >= slow_ms).count(),
                routes: g.routes,
                pages: g.pages,
                slowest: SlowestCall {
                    seq: r.seq,
                    request_id: r.request_id.clone(),
                    method: r.method.clone(),
                    route: r.route.clone(),
                    path: r.path.clone(),
                    page: r.page.clone(),
                    started_ms: r.started_ms,
                    duration_ms: r.duration_ms,
                },
                sql: g.sql,
            }
        })
        .collect();
    out.sort_by(|a, b| match sort {
        SlowSort::Max => b.max_ms.total_cmp(&a.max_ms),
        SlowSort::Mean => b.mean_ms.total_cmp(&a.mean_ms),
        SlowSort::Total => b.total_ms.total_cmp(&a.total_ms),
        SlowSort::Calls => b.calls.cmp(&a.calls).then(b.max_ms.total_cmp(&a.max_ms)),
    });
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn rec(seq: u64, route: &str, page: Option<&str>, queries: &[(&str, f64)]) -> RequestRecord {
        RequestRecord {
            seq,
            request_id: Some(format!("req-{seq}")),
            method: "GET".into(),
            route: route.into(),
            path: route.replace("{id}", "7"),
            query: None,
            page: page.map(str::to_owned),
            status: 200,
            request_headers: Vec::new(),
            response_headers: Vec::new(),
            started_ms: 1_000 + seq,
            duration_ms: 50.0,
            queries: queries
                .iter()
                .map(|(sql, ms)| QueryRecord {
                    sql: (*sql).to_owned(),
                    duration_ms: *ms,
                    rows_returned: None,
                    rows_affected: None,
                    repeated: 1,
                })
                .collect(),
            queries_dropped: 0,
            db_ms: 0.0,
            events: Vec::new(),
        }
    }

    #[test]
    fn groups_by_sql_and_ranks_slowest_first_with_origins() {
        let records = [
            rec(
                1,
                "/users",
                Some("/kelola/pengguna"),
                &[("select *\n from users", 4.0), ("select 1", 1.0)],
            ),
            rec(
                2,
                "/users/{id}",
                Some("/kelola/pengguna/41"),
                &[("select * from users", 180.0)],
            ),
            rec(
                3,
                "/users",
                None,
                &[("select * from users", 20.0), ("select 1", 2.0)],
            ),
        ];
        let list = slow_queries(&records, 100.0, SlowSort::Max);
        assert_eq!(list.len(), 2);
        let top = &list[0];
        assert_eq!(top.sql, "select * from users");
        assert_eq!(top.calls, 3);
        assert_eq!(top.max_ms, 180.0);
        assert_eq!(top.p95_ms, 180.0);
        assert_eq!(top.slow_calls, 1);
        assert!((top.total_ms - 204.0).abs() < 1e-9);
        assert_eq!(top.routes[0].name, "GET /users/{id}");
        assert_eq!(top.routes[1].calls, 2);
        // Halaman: ID digabung, request tanpa halaman tidak dihitung.
        let pages: Vec<_> = top
            .pages
            .iter()
            .map(|p| (p.name.as_str(), p.calls))
            .collect();
        assert_eq!(
            pages,
            [("/kelola/pengguna/:id", 1), ("/kelola/pengguna", 1)]
        );
        assert_eq!(top.slowest.seq, 2);
        assert_eq!(slow_queries(&records, 100.0, SlowSort::Calls)[0].calls, 3);
        assert_eq!(
            slow_queries(&records, 100.0, SlowSort::Mean)[0].sql,
            "select * from users"
        );
    }

    #[test]
    fn page_keys_merge_ids() {
        assert_eq!(
            page_key("/sesi/3f2a9c1e-7b44-4d1a-9a0e-9b493c6da5d7"),
            "/sesi/:id"
        );
        assert_eq!(page_key("/kelola/pengguna/41/"), "/kelola/pengguna/:id");
        assert_eq!(page_key("/kelola"), "/kelola");
        assert_eq!(page_key("/"), "/");
        assert_eq!(page_key("/cafe"), "/cafe");
    }
}
