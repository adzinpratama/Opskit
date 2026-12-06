//! `opskit slow-queries`: query paling lambat dari request terbaru, dengan rute dan halaman asal.

use opskit_core::requests::{self, SlowQuery, SlowSort};

use super::{Ctx, SlowOrder};
use crate::error::{AppError, AppResult};
use crate::fmt::{self, Align, Style, Table};

/// Request yang diminta dari aplikasi (batas atas `GET /requests`).
const FETCH_LIMIT: usize = 200;
/// Asal (rute/halaman) yang ditampilkan per query.
const ORIGINS_SHOWN: usize = 3;
const SQL_WIDTH: usize = 160;

pub(super) async fn run(
    ctx: &Ctx,
    by: SlowOrder,
    limit: usize,
    slow_only: bool,
    route: Option<&str>,
) -> AppResult {
    let monitor = ctx.ops.monitor(ctx.target.as_deref())?;
    let url = monitor.requests_url.ok_or_else(|| {
        AppError::Usage(
            "requests_url tidak diketahui: isi app.metrics_url atau app.requests_url".into(),
        )
    })?;
    let records = requests::fetch(&reqwest::Client::new(), &url, route, FETCH_LIMIT).await?;
    let threshold = ctx.ops.slow_query_ms();
    let sort = match by {
        SlowOrder::Max => SlowSort::Max,
        SlowOrder::Mean => SlowSort::Mean,
        SlowOrder::Total => SlowSort::Total,
        SlowOrder::Calls => SlowSort::Calls,
    };
    let mut list = requests::slow_queries(&records, threshold, sort);
    if slow_only {
        list.retain(|q| q.slow_calls > 0);
    }
    list.truncate(limit);
    if ctx.json {
        return ctx.print_json(&list);
    }
    if list.is_empty() {
        println!(
            "Belum ada query{} di {} request terakhir.",
            if slow_only {
                format!(" yang mencapai {}", fmt::ms(Some(threshold)))
            } else {
                String::new()
            },
            records.len()
        );
        return Ok(());
    }
    let mut t = Table::new(&[
        ("#", Align::Right),
        ("terlama", Align::Right),
        ("rata2", Align::Right),
        ("p95", Align::Right),
        ("panggil", Align::Right),
        ("total", Align::Right),
        ("query", Align::Left),
    ]);
    for (i, q) in list.iter().enumerate() {
        let max = fmt::ms(Some(q.max_ms));
        t.row(vec![
            (i + 1).to_string(),
            if q.max_ms >= threshold {
                ctx.style.warn(&max)
            } else {
                max
            },
            fmt::ms(Some(q.mean_ms)),
            fmt::ms(Some(q.p95_ms)),
            q.calls.to_string(),
            fmt::ms(Some(q.total_ms)),
            fmt::clip(&q.sql, 80),
        ]);
    }
    print!("{}", t.render(ctx.style));
    println!();
    for (i, q) in list.iter().enumerate() {
        print_origins(i + 1, q, ctx.style);
    }
    println!(
        "{}",
        ctx.style.dim(&format!(
            "Dari {} request terakhir · ambang lambat {} · rencana: opskit db explain \"<sql>\"",
            records.len(),
            fmt::ms(Some(threshold))
        ))
    );
    Ok(())
}

fn print_origins(rank: usize, q: &SlowQuery, style: Style) {
    println!(
        "{} {}",
        style.bold(&format!("#{rank}")),
        fmt::clip(&q.sql, SQL_WIDTH)
    );
    let origins = |label: &str, list: &[requests::Origin]| {
        if list.is_empty() {
            return;
        }
        let shown: Vec<String> = list
            .iter()
            .take(ORIGINS_SHOWN)
            .map(|o| {
                format!(
                    "{} ({}×, maks {})",
                    o.name,
                    o.calls,
                    fmt::ms(Some(o.max_ms))
                )
            })
            .collect();
        let more = list.len().saturating_sub(ORIGINS_SHOWN);
        let more = if more > 0 {
            format!(" +{more} lainnya")
        } else {
            String::new()
        };
        println!("   {label:<8} {}{more}", shown.join(", "));
    };
    origins("rute", &q.routes);
    origins("halaman", &q.pages);
    let s = &q.slowest;
    println!(
        "   {}",
        style.dim(&format!(
            "terlama di {} {}{}{}",
            s.method,
            s.path,
            s.page
                .as_deref()
                .map(|p| format!(" dari {p}"))
                .unwrap_or_default(),
            s.request_id
                .as_deref()
                .map(|id| format!(" · opskit trace {id}"))
                .unwrap_or_default()
        ))
    );
}
