//! Inspektur PostgreSQL: kualitas query (`pg_stat_statements`), aktivitas, lock, tabel, indeks,
//! cache, dan `EXPLAIN`. Semua laporan read-only; yang mengubah sesuatu (`setup`, `reset`)
//! dipanggil terpisah dan eksplisit.
//!
//! Laporan yang butuh ekstensi/izin yang tidak ada mengembalikan [`PgError::Unavailable`] dengan
//! alasan dan cara memperbaikinya, bukan gagal samar.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use sqlx::{Connection, FromRow, Row};
use thiserror::Error;

use crate::config::DatabaseUrl;

/// Koneksi inspektur sedikit: alat ini tidak boleh ikut membebani database.
const MAX_CONNECTIONS: u32 = 2;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Batas waktu query laporan dan EXPLAIN ANALYZE.
const STATEMENT_TIMEOUT_MS: u32 = 15_000;
/// Panjang teks query yang ditampilkan.
const QUERY_PREVIEW: i32 = 400;
/// Nama aplikasi di `pg_stat_activity`, agar koneksi opskit bisa dikenali dan disaring.
const APPLICATION_NAME: &str = "opskit";
/// Tabel dengan baris lebih dari ini dan lebih banyak seq scan daripada index scan ditandai.
const BIG_TABLE_ROWS: i64 = 10_000;
/// Rasio hit cache di bawah ini ditandai.
const LOW_HIT_RATIO: f64 = 0.95;
/// Perkiraan baris planner yang meleset lebih dari faktor ini ditandai di EXPLAIN.
const MISESTIMATE_FACTOR: f64 = 10.0;

#[derive(Debug, Error)]
pub enum PgError {
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("{reason} — {fix}")]
    Unavailable { reason: String, fix: String },
    #[error("EXPLAIN hanya untuk satu pernyataan SELECT/WITH: {0}")]
    NotReadOnly(&'static str),
}

pub struct Inspector {
    pool: PgPool,
}

impl Inspector {
    pub async fn connect(url: &DatabaseUrl) -> Result<Self, PgError> {
        let options: PgConnectOptions = url
            .expose()
            .parse::<PgConnectOptions>()?
            .application_name(APPLICATION_NAME)
            .options([("statement_timeout", STATEMENT_TIMEOUT_MS.to_string())]);
        let pool = PgPoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .acquire_timeout(CONNECT_TIMEOUT)
            .connect_with(options)
            .await?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Keadaan umum: versi, ukuran, ekstensi statistik query.
    pub async fn overview(&self) -> Result<Overview, PgError> {
        let row = sqlx::query(
            "SELECT current_setting('server_version') AS version,
                    current_database() AS database,
                    pg_database_size(current_database()) AS size_bytes,
                    current_setting('max_connections')::int AS max_connections,
                    current_setting('shared_preload_libraries') AS preload,
                    EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_stat_statements') AS ext",
        )
        .fetch_one(&self.pool)
        .await?;
        let preload: String = row.try_get("preload")?;
        Ok(Overview {
            version: row.try_get("version")?,
            database: row.try_get("database")?,
            size_bytes: row.try_get("size_bytes")?,
            max_connections: row.try_get("max_connections")?,
            statements_preloaded: preload.split(',').any(|l| l.trim() == "pg_stat_statements"),
            statements_installed: row.try_get("ext")?,
        })
    }

    /// Query teratas dari `pg_stat_statements` untuk database ini.
    pub async fn top_queries(
        &self,
        order: QueryOrder,
        limit: i64,
        slow_ms: f64,
    ) -> Result<Vec<QueryStat>, PgError> {
        self.require_statements().await?;
        let sql = format!(
            "SELECT queryid, left(query, {QUERY_PREVIEW}) AS query, calls, rows,
                    total_exec_time AS total_ms, mean_exec_time AS mean_ms,
                    max_exec_time AS max_ms, stddev_exec_time AS stddev_ms,
                    shared_blks_hit AS blocks_hit, shared_blks_read AS blocks_read,
                    temp_blks_written AS temp_blocks
             FROM pg_stat_statements
             WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
               AND query NOT ILIKE '%pg_stat_statements%'
             ORDER BY {} DESC NULLS LAST
             LIMIT $1",
            order.column()
        );
        let rows: Vec<QueryRow> = sqlx::query_as(dynamic(sql))
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(|r| r.into_stat(slow_ms)).collect())
    }

    /// Koneksi aktif selain milik opskit, terlama dulu.
    pub async fn activity(&self) -> Result<Vec<Activity>, PgError> {
        let sql = format!(
            "SELECT pid, coalesce(usename, '') AS username,
                    coalesce(application_name, '') AS application,
                    coalesce(state, '') AS state,
                    wait_event_type, wait_event,
                    (extract(epoch FROM now() - query_start) * 1000)::float8 AS query_ms,
                    (extract(epoch FROM now() - xact_start) * 1000)::float8 AS xact_ms,
                    left(query, {QUERY_PREVIEW}) AS query
             FROM pg_stat_activity
             WHERE datname = current_database()
               AND pid <> pg_backend_pid()
               AND coalesce(application_name, '') <> '{APPLICATION_NAME}'
             ORDER BY query_start NULLS LAST"
        );
        let rows: Vec<Activity> = sqlx::query_as(dynamic(sql)).fetch_all(&self.pool).await?;
        Ok(rows)
    }

    /// Proses yang menunggu lock dan siapa yang menahannya.
    pub async fn locks(&self) -> Result<Vec<BlockedQuery>, PgError> {
        let sql = format!(
            "SELECT blocked.pid,
                    pg_blocking_pids(blocked.pid) AS blocked_by,
                    (extract(epoch FROM now() - blocked.query_start) * 1000)::float8 AS waiting_ms,
                    left(blocked.query, {QUERY_PREVIEW}) AS query,
                    coalesce(left(blocker.query, {QUERY_PREVIEW}), '') AS blocker_query,
                    coalesce(blocker.state, '') AS blocker_state
             FROM pg_stat_activity blocked
             LEFT JOIN pg_stat_activity blocker
               ON blocker.pid = (pg_blocking_pids(blocked.pid))[1]
             WHERE cardinality(pg_blocking_pids(blocked.pid)) > 0
             ORDER BY blocked.query_start"
        );
        let rows: Vec<BlockedQuery> = sqlx::query_as(dynamic(sql)).fetch_all(&self.pool).await?;
        Ok(rows)
    }

    /// Statistik tabel di schema aplikasi (atau semua schema non-sistem).
    pub async fn tables(&self, schemas: &[String]) -> Result<Vec<TableStat>, PgError> {
        let rows: Vec<TableRow> = sqlx::query_as(
            "SELECT t.schemaname AS schema, t.relname AS name,
                    t.seq_scan, t.seq_tup_read, coalesce(t.idx_scan, 0) AS idx_scan,
                    t.n_live_tup AS live_rows, t.n_dead_tup AS dead_rows,
                    extract(epoch FROM now() - greatest(t.last_vacuum, t.last_autovacuum))::float8 AS vacuum_age_s,
                    extract(epoch FROM now() - greatest(t.last_analyze, t.last_autoanalyze))::float8 AS analyze_age_s,
                    pg_total_relation_size(t.relid) AS total_bytes,
                    io.heap_blks_hit, io.heap_blks_read
             FROM pg_stat_user_tables t
             JOIN pg_statio_user_tables io USING (relid)
             WHERE cardinality($1::text[]) = 0 OR t.schemaname = ANY($1)
             ORDER BY pg_total_relation_size(t.relid) DESC",
        )
        .bind(schemas)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(TableRow::into_stat).collect())
    }

    /// Indeks dan pemakaiannya; indeks tak terpakai (bukan unik/PK) ditandai.
    pub async fn indexes(&self, schemas: &[String]) -> Result<Vec<IndexStat>, PgError> {
        let rows: Vec<IndexStat> = sqlx::query_as(
            "SELECT s.schemaname AS schema, s.relname AS table_name, s.indexrelname AS name,
                    s.idx_scan AS scans, pg_relation_size(s.indexrelid) AS bytes,
                    i.indisunique AS is_unique, i.indisprimary AS is_primary,
                    (s.idx_scan = 0 AND NOT i.indisunique AND NOT i.indisprimary) AS unused
             FROM pg_stat_user_indexes s
             JOIN pg_index i ON i.indexrelid = s.indexrelid
             WHERE cardinality($1::text[]) = 0 OR s.schemaname = ANY($1)
             ORDER BY unused DESC, pg_relation_size(s.indexrelid) DESC",
        )
        .bind(schemas)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Rasio hit buffer cache database dan koneksi per keadaan.
    pub async fn cache_and_connections(&self) -> Result<CacheStat, PgError> {
        let row = sqlx::query(
            "SELECT blks_hit, blks_read, xact_commit, xact_rollback, deadlocks, temp_bytes
             FROM pg_stat_database WHERE datname = current_database()",
        )
        .fetch_one(&self.pool)
        .await?;
        let hit: i64 = row.try_get("blks_hit")?;
        let read: i64 = row.try_get("blks_read")?;
        let states: Vec<(String, i64)> = sqlx::query_as(
            "SELECT coalesce(state, 'background') AS state, count(*) AS n
             FROM pg_stat_activity WHERE datname = current_database()
             GROUP BY 1 ORDER BY 2 DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(CacheStat {
            hit_ratio: ratio(hit, read),
            low_hit_ratio: ratio(hit, read).is_some_and(|r| r < LOW_HIT_RATIO),
            commits: row.try_get("xact_commit")?,
            rollbacks: row.try_get("xact_rollback")?,
            deadlocks: row.try_get("deadlocks")?,
            temp_bytes: row.try_get("temp_bytes")?,
            connections: states,
        })
    }

    /// `EXPLAIN` satu query baca. Dengan `analyze`, query benar-benar dijalankan di dalam
    /// transaksi `READ ONLY` yang selalu di-rollback. Query berparameter (`$1`, dari
    /// pg_stat_statements) memakai `GENERIC_PLAN` tanpa analyze (PostgreSQL 16+).
    pub async fn explain(&self, sql: &str, analyze: bool) -> Result<Explain, PgError> {
        let sql = read_only_statement(sql)?;
        let generic = has_parameters(sql);
        let options = if generic {
            "FORMAT JSON, GENERIC_PLAN"
        } else if analyze {
            "FORMAT JSON, ANALYZE, BUFFERS"
        } else {
            "FORMAT JSON"
        };
        let mut conn = self.pool.acquire().await?;
        let mut tx = conn.begin().await?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *tx)
            .await?;
        // Protokol sederhana: query berparameter (`$1`) tidak butuh nilai bind, dan teks dari
        // pengguna tidak masuk cache prepared statement.
        let row = sqlx::raw_sql(dynamic(format!("EXPLAIN ({options}) {sql}")))
            .fetch_one(&mut *tx)
            .await?;
        let plan: Value = row.try_get(0)?;
        tx.rollback().await?;
        Ok(Explain::from_json(&plan, analyze && !generic))
    }

    /// Mengaktifkan `pg_stat_statements` (butuh hak membuat ekstensi).
    pub async fn setup(&self) -> Result<Overview, PgError> {
        let o = self.overview().await?;
        if !o.statements_preloaded {
            return Err(PgError::Unavailable {
                reason: "pg_stat_statements belum dimuat server".into(),
                fix: "tambahkan shared_preload_libraries=pg_stat_statements di postgresql.conf (atau `command` docker), lalu restart PostgreSQL".into(),
            });
        }
        sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
            .execute(&self.pool)
            .await?;
        self.overview().await
    }

    /// Mengosongkan statistik query (mis. sebelum mengukur perubahan).
    pub async fn reset_statements(&self) -> Result<(), PgError> {
        self.require_statements().await?;
        sqlx::query("SELECT pg_stat_statements_reset()")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn require_statements(&self) -> Result<(), PgError> {
        let o = self.overview().await?;
        if !o.statements_preloaded {
            return Err(PgError::Unavailable {
                reason: "pg_stat_statements belum dimuat server".into(),
                fix: "set shared_preload_libraries=pg_stat_statements, restart PostgreSQL, lalu `opskit db setup`".into(),
            });
        }
        if !o.statements_installed {
            return Err(PgError::Unavailable {
                reason: "ekstensi pg_stat_statements belum dibuat di database ini".into(),
                fix: "jalankan `opskit db setup`".into(),
            });
        }
        Ok(())
    }
}

/// SQL yang disusun di sini dari konstanta (kolom urut, panjang potongan), atau query EXPLAIN
/// dari pengguna yang dijalankan di transaksi `READ ONLY` yang di-rollback.
fn dynamic(sql: String) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(sql)
}

fn ratio(hit: i64, read: i64) -> Option<f64> {
    let total = hit.saturating_add(read);
    #[allow(clippy::cast_precision_loss)]
    (total > 0).then(|| hit as f64 / total as f64)
}

/// Memastikan teks adalah satu pernyataan baca (SELECT/WITH/VALUES/TABLE). Transaksi
/// `READ ONLY` tetap menjadi pengaman utama; ini menolak kesalahan lebih awal dan jelas.
fn read_only_statement(sql: &str) -> Result<&str, PgError> {
    let sql = sql.trim().trim_end_matches(';').trim();
    if sql.contains(';') {
        return Err(PgError::NotReadOnly("lebih dari satu pernyataan"));
    }
    let first = sql
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(first.as_str(), "select" | "with" | "values" | "table") {
        return Err(PgError::NotReadOnly("bukan SELECT"));
    }
    Ok(sql)
}

fn has_parameters(sql: &str) -> bool {
    sql.as_bytes()
        .windows(2)
        .any(|w| w[0] == b'$' && w[1].is_ascii_digit())
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub version: String,
    pub database: String,
    pub size_bytes: i64,
    pub max_connections: i32,
    pub statements_preloaded: bool,
    pub statements_installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryOrder {
    Total,
    Mean,
    Calls,
    Rows,
    Io,
}

impl QueryOrder {
    fn column(self) -> &'static str {
        match self {
            Self::Total => "total_exec_time",
            Self::Mean => "mean_exec_time",
            Self::Calls => "calls",
            Self::Rows => "rows",
            Self::Io => "shared_blks_read",
        }
    }
}

#[derive(FromRow)]
struct QueryRow {
    queryid: Option<i64>,
    query: String,
    calls: i64,
    rows: i64,
    total_ms: f64,
    mean_ms: f64,
    max_ms: f64,
    stddev_ms: f64,
    blocks_hit: i64,
    blocks_read: i64,
    temp_blocks: i64,
}

/// Masalah yang terlihat dari statistik satu query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryFlag {
    /// Rata-rata di atas ambang `slow_query_ms`.
    Slow,
    /// Banyak blok dibaca dari disk, bukan cache.
    LowCacheHit,
    /// Memakai file sementara (sort/hash tidak muat di `work_mem`).
    TempFiles,
    /// Waktu sangat bervariasi (stddev > mean): kadang cepat, kadang lambat.
    Erratic,
    /// Banyak baris per panggilan: mungkin tanpa LIMIT/paginasi.
    ManyRows,
}

const MANY_ROWS_PER_CALL: f64 = 1_000.0;

#[derive(Debug, Clone, Serialize)]
pub struct QueryStat {
    pub query_id: Option<i64>,
    pub query: String,
    pub calls: i64,
    pub rows: i64,
    pub total_ms: f64,
    pub mean_ms: f64,
    pub max_ms: f64,
    pub hit_ratio: Option<f64>,
    pub flags: Vec<QueryFlag>,
}

impl QueryRow {
    #[allow(clippy::cast_precision_loss)]
    fn into_stat(self, slow_ms: f64) -> QueryStat {
        let hit_ratio = ratio(self.blocks_hit, self.blocks_read);
        let mut flags = Vec::new();
        if self.mean_ms > slow_ms {
            flags.push(QueryFlag::Slow);
        }
        if hit_ratio.is_some_and(|r| r < LOW_HIT_RATIO) && self.blocks_read > 100 {
            flags.push(QueryFlag::LowCacheHit);
        }
        if self.temp_blocks > 0 {
            flags.push(QueryFlag::TempFiles);
        }
        if self.calls > 10 && self.stddev_ms > self.mean_ms {
            flags.push(QueryFlag::Erratic);
        }
        if self.calls > 0 && self.rows as f64 / self.calls as f64 > MANY_ROWS_PER_CALL {
            flags.push(QueryFlag::ManyRows);
        }
        QueryStat {
            query_id: self.queryid,
            query: normalize_whitespace(&self.query),
            calls: self.calls,
            rows: self.rows,
            total_ms: self.total_ms,
            mean_ms: self.mean_ms,
            max_ms: self.max_ms,
            hit_ratio,
            flags,
        }
    }
}

fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Activity {
    pub pid: i32,
    pub username: String,
    pub application: String,
    pub state: String,
    pub wait_event_type: Option<String>,
    pub wait_event: Option<String>,
    pub query_ms: Option<f64>,
    pub xact_ms: Option<f64>,
    pub query: String,
}

impl Activity {
    /// Transaksi terbuka yang menganggur: menahan lock dan menghambat vacuum.
    pub fn idle_in_transaction(&self) -> bool {
        self.state.starts_with("idle in transaction")
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BlockedQuery {
    pub pid: i32,
    pub blocked_by: Vec<i32>,
    pub waiting_ms: Option<f64>,
    pub query: String,
    pub blocker_query: String,
    pub blocker_state: String,
}

#[derive(FromRow)]
struct TableRow {
    schema: String,
    name: String,
    seq_scan: i64,
    seq_tup_read: i64,
    idx_scan: i64,
    live_rows: i64,
    dead_rows: i64,
    vacuum_age_s: Option<f64>,
    analyze_age_s: Option<f64>,
    total_bytes: i64,
    heap_blks_hit: Option<i64>,
    heap_blks_read: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableStat {
    pub schema: String,
    pub name: String,
    pub seq_scan: i64,
    pub seq_tup_read: i64,
    pub idx_scan: i64,
    pub live_rows: i64,
    pub dead_rows: i64,
    pub vacuum_age_s: Option<f64>,
    pub analyze_age_s: Option<f64>,
    pub total_bytes: i64,
    pub hit_ratio: Option<f64>,
    /// Tabel besar yang lebih sering dibaca penuh daripada lewat indeks.
    pub seq_scan_heavy: bool,
    /// Lebih dari 20% baris mati: vacuum tertinggal.
    pub bloated: bool,
}

impl TableRow {
    fn into_stat(self) -> TableStat {
        TableStat {
            seq_scan_heavy: self.live_rows > BIG_TABLE_ROWS && self.seq_scan > self.idx_scan,
            bloated: self.dead_rows > 0 && self.dead_rows * 5 > self.live_rows,
            hit_ratio: ratio(
                self.heap_blks_hit.unwrap_or(0),
                self.heap_blks_read.unwrap_or(0),
            ),
            schema: self.schema,
            name: self.name,
            seq_scan: self.seq_scan,
            seq_tup_read: self.seq_tup_read,
            idx_scan: self.idx_scan,
            live_rows: self.live_rows,
            dead_rows: self.dead_rows,
            vacuum_age_s: self.vacuum_age_s,
            analyze_age_s: self.analyze_age_s,
            total_bytes: self.total_bytes,
        }
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct IndexStat {
    pub schema: String,
    pub table_name: String,
    pub name: String,
    pub scans: i64,
    pub bytes: i64,
    pub is_unique: bool,
    pub is_primary: bool,
    pub unused: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CacheStat {
    pub hit_ratio: Option<f64>,
    pub low_hit_ratio: bool,
    pub commits: i64,
    pub rollbacks: i64,
    pub deadlocks: i64,
    pub temp_bytes: i64,
    pub connections: Vec<(String, i64)>,
}

/// Satu node rencana, dengan waktu "sendiri" (tanpa anak) agar node mahal terlihat.
#[derive(Debug, Clone, Serialize)]
pub struct PlanNode {
    pub depth: usize,
    pub node_type: String,
    pub relation: Option<String>,
    pub index: Option<String>,
    pub plan_rows: f64,
    pub actual_rows: Option<f64>,
    pub loops: Option<f64>,
    pub total_ms: Option<f64>,
    pub self_ms: Option<f64>,
    pub cost: f64,
    pub misestimated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Explain {
    pub analyzed: bool,
    pub planning_ms: Option<f64>,
    pub execution_ms: Option<f64>,
    pub nodes: Vec<PlanNode>,
    /// Catatan yang perlu dilihat: seq scan, salah perkiraan, node termahal.
    pub notes: Vec<String>,
    pub raw: Value,
}

impl Explain {
    fn from_json(raw: &Value, analyzed: bool) -> Self {
        let root = raw.get(0).unwrap_or(raw);
        let mut nodes = Vec::new();
        if let Some(plan) = root.get("Plan") {
            walk(plan, 0, &mut nodes);
        }
        let mut notes = Vec::new();
        for n in &nodes {
            if n.node_type == "Seq Scan" && n.actual_rows.unwrap_or(n.plan_rows) > 1_000.0 {
                notes.push(format!(
                    "Seq Scan pada {} ({} baris): pertimbangkan indeks untuk filternya",
                    n.relation.as_deref().unwrap_or("?"),
                    n.actual_rows.unwrap_or(n.plan_rows)
                ));
            }
            if n.misestimated {
                notes.push(format!(
                    "{} {}: perkiraan {} baris, nyata {} — statistik usang? jalankan ANALYZE",
                    n.node_type,
                    n.relation.as_deref().unwrap_or(""),
                    n.plan_rows,
                    n.actual_rows.unwrap_or(0.0)
                ));
            }
        }
        if let Some(slowest) = nodes.iter().filter(|n| n.self_ms.is_some()).max_by(|a, b| {
            a.self_ms
                .unwrap_or(0.0)
                .total_cmp(&b.self_ms.unwrap_or(0.0))
        }) {
            notes.push(format!(
                "Node termahal: {} {} ({:.2} ms sendiri)",
                slowest.node_type,
                slowest.relation.as_deref().unwrap_or(""),
                slowest.self_ms.unwrap_or(0.0)
            ));
        }
        Self {
            analyzed,
            planning_ms: root.get("Planning Time").and_then(Value::as_f64),
            execution_ms: root.get("Execution Time").and_then(Value::as_f64),
            nodes,
            notes,
            raw: raw.clone(),
        }
    }
}

fn walk(plan: &Value, depth: usize, out: &mut Vec<PlanNode>) {
    let num = |k: &str| plan.get(k).and_then(Value::as_f64);
    let text = |k: &str| plan.get(k).and_then(Value::as_str).map(str::to_owned);
    let loops = num("Actual Loops");
    let total_ms = num("Actual Total Time").map(|t| t * loops.unwrap_or(1.0));
    let children: Vec<&Value> = plan
        .get("Plans")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let child_ms: f64 = children
        .iter()
        .filter_map(|c| {
            let l = c.get("Actual Loops").and_then(Value::as_f64).unwrap_or(1.0);
            c.get("Actual Total Time")
                .and_then(Value::as_f64)
                .map(|t| t * l)
        })
        .sum();
    let plan_rows = num("Plan Rows").unwrap_or(0.0);
    let actual_rows = num("Actual Rows");
    let misestimated = actual_rows.is_some_and(|a| {
        let (hi, lo) = if a > plan_rows {
            (a, plan_rows)
        } else {
            (plan_rows, a)
        };
        hi > 100.0 && hi > lo.max(1.0) * MISESTIMATE_FACTOR
    });
    out.push(PlanNode {
        depth,
        node_type: text("Node Type").unwrap_or_default(),
        relation: text("Relation Name"),
        index: text("Index Name"),
        plan_rows,
        actual_rows,
        loops,
        total_ms,
        self_ms: total_ms.map(|t| (t - child_ms).max(0.0)),
        cost: num("Total Cost").unwrap_or(0.0),
        misestimated,
    });
    for c in children {
        walk(c, depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::json;

    use super::*;

    #[test]
    fn only_single_read_statements_are_explained() {
        assert!(read_only_statement("select 1;").is_ok());
        assert!(read_only_statement("  WITH x AS (SELECT 1) SELECT * FROM x").is_ok());
        assert!(read_only_statement("delete from t").is_err());
        assert!(read_only_statement("select 1; drop table t").is_err());
        assert!(has_parameters("select * from t where id = $1"));
        assert!(!has_parameters("select '$' from t"));
    }

    #[test]
    fn plan_self_time_and_notes() {
        let raw = json!([{
            "Planning Time": 0.1, "Execution Time": 12.0,
            "Plan": {
                "Node Type": "Hash Join", "Total Cost": 100.0, "Plan Rows": 10.0,
                "Actual Rows": 5000.0, "Actual Loops": 1.0, "Actual Total Time": 12.0,
                "Plans": [
                    {"Node Type": "Seq Scan", "Relation Name": "turns", "Total Cost": 50.0,
                     "Plan Rows": 4000.0, "Actual Rows": 4000.0, "Actual Loops": 1.0,
                     "Actual Total Time": 9.0}
                ]
            }
        }]);
        let e = Explain::from_json(&raw, true);
        assert_eq!(e.nodes.len(), 2);
        assert_eq!(e.nodes[0].self_ms, Some(3.0));
        assert!(e.nodes[0].misestimated);
        assert!(e.notes.iter().any(|n| n.contains("Seq Scan pada turns")));
        assert!(
            e.notes
                .iter()
                .any(|n| n.contains("Node termahal: Seq Scan"))
        );
    }
}
