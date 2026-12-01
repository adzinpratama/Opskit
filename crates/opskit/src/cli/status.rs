//! `opskit status`: satu layar ringkas, kode keluar 1 bila aplikasi tidak sehat.

use opskit_core::snapshot::{Collector, DbDepth, Probe, Snapshot};

use super::Ctx;
use crate::error::{AppError, AppResult};
use crate::fmt::{self, Align, Style, Table};

/// Rute yang ditampilkan (terlambat dulu).
const SLOWEST_ROUTES: usize = 8;

pub(super) async fn run(ctx: &Ctx) -> AppResult {
    let mut collector = Collector::new(ctx.ops.clone(), ctx.target.as_deref()).await?;
    let snap = collector.collect(DbDepth::Summary).await;
    let healthy = snap.live.ok && snap.ready.as_ref().is_none_or(|r| r.ok);
    if ctx.json {
        ctx.print_json(&snap)?;
    } else {
        print!("{}", render(&snap, ctx.style));
    }
    if healthy {
        Ok(())
    } else {
        Err(AppError::Unhealthy)
    }
}

fn probe_text(p: &Probe, style: Style, ok_word: &str, bad_word: &str) -> String {
    if p.ok {
        style.good(&format!("{ok_word} {}", fmt::ms(Some(p.ms))))
    } else {
        let why = p
            .error
            .clone()
            .or_else(|| p.status.map(|s| format!("status {s}")))
            .unwrap_or_default();
        style.bad(&format!("{bad_word} ({why})"))
    }
}

pub(super) fn render(snap: &Snapshot, style: Style) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{}  {}  {}\n",
        style.bold(&snap.project),
        snap.base_url,
        style.dim(&snap.at)
    ));

    let mut app = probe_text(&snap.live, style, "hidup", "mati");
    if let Some(ready) = &snap.ready {
        app.push_str(" · ");
        app.push_str(&probe_text(ready, style, "siap", "tidak siap"));
        if let Some(v) = ready
            .body
            .as_ref()
            .and_then(|b| b.get("version"))
            .and_then(|v| v.as_str())
        {
            app.push_str(&format!(" · v{v}"));
        }
    }
    out.push_str(&format!("  Aplikasi  {app}\n"));

    match &snap.metrics_error {
        Some(e) => out.push_str(&format!("  HTTP      {}\n", style.warn(e))),
        None => {
            let requests: f64 = snap.routes.iter().map(|r| r.requests).sum();
            out.push_str(&format!(
                "  HTTP      p95 {} · error 5xx {} · {} request {}\n",
                fmt::ms(snap.totals.p95_ms),
                fmt::pct(snap.totals.error_pct),
                fmt::num(requests),
                style.dim("(sejak server start)")
            ));
        }
    }

    match (&snap.db, &snap.db_error) {
        (Some(db), _) => {
            let conns: i64 = db.cache.connections.iter().map(|(_, n)| n).sum();
            let cache = fmt::ratio(db.cache.hit_ratio);
            let cache = if db.cache.low_hit_ratio {
                style.warn(&cache)
            } else {
                cache
            };
            let locks = if db.locks.is_empty() {
                "0".to_owned()
            } else {
                style.bad(&db.locks.len().to_string())
            };
            out.push_str(&format!(
                "  Database  PostgreSQL {} · {} · cache {cache} · koneksi {conns}/{} · menunggu lock {locks}{}\n",
                db.overview.version,
                fmt::bytes(db.overview.size_bytes),
                db.overview.max_connections,
                if db.overview.statements_installed {
                    String::new()
                } else {
                    style.dim(" · pg_stat_statements mati")
                }
            ));
        }
        (None, Some(e)) => out.push_str(&format!("  Database  {}\n", style.warn(e))),
        (None, None) => {}
    }

    let mut current_group = None;
    for (group, panel) in &snap.panels {
        if current_group != Some(*group) {
            out.push_str(&format!("\n{}\n", style.bold(fmt::group_title(*group))));
            current_group = Some(*group);
        }
        if panel.rows.is_empty() {
            out.push_str(&format!(
                "  {:<34} {}\n",
                panel.title,
                style.dim("belum ada data")
            ));
        }
        for row in &panel.rows {
            let label = if row.key.is_empty() {
                panel.title.clone()
            } else {
                format!("{} · {}", panel.title, row.key)
            };
            let mut value = fmt::unit_value(panel.unit, row.value);
            if let Some(rate) = row.per_minute {
                value.push_str(&format!("  ({rate:.1}/mnt)"));
            }
            let value = if row.warn { style.warn(&value) } else { value };
            out.push_str(&format!("  {:<34} {value}\n", fmt::clip(&label, 34)));
        }
    }

    let mut slow: Vec<_> = snap.routes.iter().filter(|r| r.p95_ms.is_some()).collect();
    slow.sort_by(|a, b| b.p95_ms.unwrap_or(0.0).total_cmp(&a.p95_ms.unwrap_or(0.0)));
    if !slow.is_empty() {
        out.push_str(&format!("\n{}\n", style.bold("Rute terlambat (p95)")));
        let mut t = Table::new(&[
            ("p50", Align::Right),
            ("p95", Align::Right),
            ("p99", Align::Right),
            ("5xx", Align::Right),
            ("request", Align::Right),
            ("rute", Align::Left),
        ]);
        for r in slow.into_iter().take(SLOWEST_ROUTES) {
            t.row(vec![
                fmt::ms(r.p50_ms),
                fmt::ms(r.p95_ms),
                fmt::ms(r.p99_ms),
                fmt::pct(r.error_pct),
                fmt::num(r.requests),
                format!("{} {}", r.method, r.route),
            ]);
        }
        out.push_str(&t.render(style));
    }
    out
}
