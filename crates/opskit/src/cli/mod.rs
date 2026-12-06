//! Definisi perintah dan pembagiannya ke modul per area.

mod db;
mod deploy;
mod doctor;
mod logs;
mod metrics;
mod requests;
mod slow;
mod status;

pub(crate) use db::flag_text;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use opskit_core::config::Ops;
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::fmt::Style;

/// Selang bawaan TUI/web.
const DEFAULT_INTERVAL_SECS: u64 = 2;
const DEFAULT_WEB_ADDR: &str = "127.0.0.1:7070";

#[derive(Debug, Parser)]
#[command(
    name = "opskit",
    version,
    about = "Monitoring, debugging (query, antrean, cache, log), dan deploy dari ops.toml"
)]
pub struct Cli {
    /// File konfigurasi (default: ops.toml terdekat dari direktori kerja ke atas).
    #[arg(long, global = true, env = "OPSKIT_CONFIG")]
    config: Option<PathBuf>,
    /// Target dari ops.toml: alamat pemantauan dan tujuan deploy.
    #[arg(long, short, global = true, env = "OPSKIT_TARGET")]
    target: Option<String>,
    /// Keluaran JSON (untuk skrip).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Health, latensi, error, panel, dan database sekilas.
    Status,
    /// Nilai metrik sekarang (counter, gauge, kuantil histogram).
    Metrics {
        /// Saring nama metrik.
        #[arg(long)]
        grep: Option<String>,
    },
    /// Kualitas query dan keadaan PostgreSQL.
    #[command(subcommand)]
    Db(DbCommand),
    /// Log aplikasi (dari sumber di ops.toml).
    Logs(LogsArgs),
    /// Request terbaru per rute dengan query SQL-nya (butuh `opskit-axum` dengan catatan request).
    Requests {
        /// Rute, mis. "GET /api/v1/sessions/{id}" atau "/api/v1/sessions/{id}".
        #[arg(long)]
        route: Option<String>,
        #[arg(short = 'n', long, default_value_t = 10)]
        limit: usize,
        /// Tampilkan query dan peringatan tiap request.
        #[arg(long, short)]
        detail: bool,
    },
    /// Query paling lambat dari request terbaru, beserta rute dan halaman asalnya (butuh catatan
    /// request dari `opskit-axum` atau `opskit-laravel`).
    SlowQueries {
        /// Urutan: eksekusi terlama, rata-rata, total waktu, atau paling sering.
        #[arg(long, value_enum, default_value_t = SlowOrder::Max)]
        by: SlowOrder,
        #[arg(short = 'n', long, default_value_t = 10)]
        limit: usize,
        /// Hanya query yang pernah mencapai ambang `[database].slow_query_ms`.
        #[arg(long)]
        slow_only: bool,
        /// Batasi ke satu rute, mis. "GET /api/v1/sessions/{id}".
        #[arg(long)]
        route: Option<String>,
    },
    /// Semua log satu request (`request_id` dari respons error atau header x-request-id).
    Trace {
        request_id: String,
        /// Baris log yang dipindai.
        #[arg(short = 'n', long, default_value_t = 5000)]
        lines: u32,
    },
    /// Memeriksa konfigurasi dan kesiapan pemantauan.
    Doctor,
    /// Deploy, rollback, dan riwayat rilis (butuh --target).
    #[command(subcommand)]
    Deploy(DeployCommand),
    /// Dashboard live di terminal.
    Tui {
        #[arg(long, default_value_t = DEFAULT_INTERVAL_SECS)]
        interval: u64,
    },
    /// Dashboard web (hanya mendengarkan alamat lokal).
    Web {
        #[arg(long, default_value = DEFAULT_WEB_ADDR)]
        addr: SocketAddr,
        #[arg(long, default_value_t = DEFAULT_INTERVAL_SECS)]
        interval: u64,
    },
}

#[derive(Debug, Subcommand)]
enum DbCommand {
    /// Query teratas dari pg_stat_statements, dengan tanda masalah.
    Top {
        #[arg(long, value_enum, default_value_t = Order::Total)]
        by: Order,
        #[arg(long, default_value_t = 20)]
        limit: i64,
    },
    /// Koneksi aktif, query berjalan lama, transaksi menganggur.
    Activity,
    /// Query yang menunggu lock dan penahannya.
    Locks,
    /// Tabel: ukuran, seq scan vs index scan, baris mati, vacuum.
    Tables,
    /// Indeks dan pemakaiannya (yang tak terpakai ditandai).
    Indexes,
    /// Rasio hit buffer cache, transaksi, dan koneksi.
    Cache,
    /// EXPLAIN satu query baca (ANALYZE dalam transaksi READ ONLY yang di-rollback).
    Explain {
        sql: String,
        /// Hanya rencana, tanpa menjalankan query.
        #[arg(long)]
        no_analyze: bool,
    },
    /// Mengaktifkan pg_stat_statements di database ini.
    Setup,
    /// Mengosongkan statistik query.
    Reset {
        /// Tanpa konfirmasi.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SlowOrder {
    Max,
    Mean,
    Total,
    Calls,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Order {
    Total,
    Mean,
    Calls,
    Rows,
    Io,
}

#[derive(Debug, clap::Args)]
pub struct LogsArgs {
    /// Ikuti log baru.
    #[arg(short, long)]
    follow: bool,
    /// Level minimum (trace, debug, info, warn, error).
    #[arg(long)]
    level: Option<String>,
    /// Hanya baris milik request ini.
    #[arg(long)]
    request: Option<String>,
    /// Saring teks/modul.
    #[arg(long)]
    grep: Option<String>,
    #[arg(short = 'n', long, default_value_t = 200)]
    lines: u32,
}

#[derive(Debug, Subcommand)]
enum DeployCommand {
    /// Rencana tanpa mengubah apa pun.
    Plan,
    /// Build, kirim, pindah, restart, verifikasi (rollback otomatis bila tidak sehat).
    Run {
        #[arg(long)]
        yes: bool,
    },
    /// Mengaktifkan rilis sebelumnya (atau `--to <id>`).
    Rollback {
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// Rilis di target dan riwayatnya.
    History,
}

/// Yang dibutuhkan setiap perintah.
pub struct Ctx {
    pub ops: Ops,
    pub target: Option<String>,
    pub json: bool,
    pub style: Style,
}

impl Ctx {
    /// Mencetak nilai sebagai JSON (mode `--json`).
    pub fn print_json<T: Serialize>(&self, value: &T) -> AppResult {
        let text = serde_json::to_string_pretty(value)
            .map_err(|e| AppError::Usage(format!("JSON: {e}")))?;
        println!("{text}");
        Ok(())
    }

    pub fn require_target(&self) -> AppResult<&str> {
        self.target.as_deref().ok_or_else(|| {
            AppError::Usage("perintah ini butuh --target <nama> dari ops.toml".into())
        })
    }
}

pub async fn run(cli: Cli) -> AppResult {
    let cwd = std::env::current_dir()?;
    let ops = Ops::load(cli.config.as_deref(), &cwd)?;
    if let Some(t) = &cli.target {
        ops.target(t)?;
    }
    let ctx = Ctx {
        ops,
        target: cli.target,
        json: cli.json,
        style: Style::detect(),
    };
    match cli.command {
        Command::Status => status::run(&ctx).await,
        Command::Metrics { grep } => metrics::run(&ctx, grep.as_deref()).await,
        Command::Db(cmd) => db::run(&ctx, cmd).await,
        Command::Logs(args) => logs::run(&ctx, &args).await,
        Command::Requests {
            route,
            limit,
            detail,
        } => requests::run(&ctx, route.as_deref(), limit, detail).await,
        Command::SlowQueries {
            by,
            limit,
            slow_only,
            route,
        } => slow::run(&ctx, by, limit, slow_only, route.as_deref()).await,
        Command::Trace { request_id, lines } => logs::trace(&ctx, &request_id, lines).await,
        Command::Doctor => doctor::run(&ctx).await,
        Command::Deploy(cmd) => deploy::run(&ctx, cmd).await,
        Command::Tui { interval } => {
            crate::tui::run(ctx.ops, ctx.target, Duration::from_secs(interval.max(1))).await
        }
        Command::Web { addr, interval } => {
            crate::web::serve(
                ctx.ops,
                ctx.target,
                addr,
                Duration::from_secs(interval.max(1)),
            )
            .await
        }
    }
}

/// Konfirmasi interaktif untuk aksi yang mengubah sesuatu.
pub fn confirm(question: &str) -> AppResult<bool> {
    use std::io::{BufRead, Write};
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "ya" | "yes"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::path::Path;

    use opskit_core::config::Ops;

    /// Contoh di README (`examples/ops.toml`) harus selalu valid.
    #[test]
    fn example_profile_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/ops.toml");
        let ops = Ops::load(Some(&path), Path::new(".")).unwrap();
        assert!(!ops.file.panels.is_empty());
        ops.target("prod").unwrap();
    }
}
