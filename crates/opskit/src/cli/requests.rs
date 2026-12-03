//! `opskit requests`: request terbaru per rute, dengan query SQL dan peringatannya.

use opskit_core::requests::{self, REPEATED_QUERY_WARN, RequestRecord};

use super::Ctx;
use crate::error::{AppError, AppResult};
use crate::fmt::{self, Align, Style, Table};

pub(super) async fn run(ctx: &Ctx, route: Option<&str>, limit: usize, detail: bool) -> AppResult {
    let monitor = ctx.ops.monitor(ctx.target.as_deref())?;
    let url = monitor.requests_url.ok_or_else(|| {
        AppError::Usage(
            "requests_url tidak diketahui: isi app.metrics_url atau app.requests_url".into(),
        )
    })?;
    let list = requests::fetch(&reqwest::Client::new(), &url, route, limit).await?;
    if ctx.json {
        return ctx.print_json(&list);
    }
    if list.is_empty() {
        println!(
            "Belum ada request tercatat{}.",
            route.map(|r| format!(" untuk {r}")).unwrap_or_default()
        );
        return Ok(());
    }
    if detail {
        for r in &list {
            print_detail(r, ctx.style);
        }
        return Ok(());
    }
    let mut t = Table::new(&[
        ("#", Align::Right),
        ("status", Align::Right),
        ("lama", Align::Right),
        ("query", Align::Right),
        ("DB", Align::Right),
        ("tanda", Align::Left),
        ("request", Align::Left),
    ]);
    for r in &list {
        t.row(vec![
            r.seq.to_string(),
            r.status.to_string(),
            fmt::ms(Some(r.duration_ms)),
            (r.queries.len() + r.queries_dropped).to_string(),
            fmt::ms(Some(r.db_ms)),
            flags(r).join(","),
            format!("{} {}", r.method, r.path),
        ]);
    }
    print!("{}", t.render(ctx.style));
    println!(
        "{}",
        ctx.style.dim("Query tiap request: tambahkan --detail")
    );
    Ok(())
}

fn flags(r: &RequestRecord) -> Vec<&'static str> {
    let mut f = Vec::new();
    if r.repeated_queries() > 0 {
        f.push("query-berulang");
    }
    if !r.events.is_empty() {
        f.push("peringatan");
    }
    f
}

fn print_detail(r: &RequestRecord, style: Style) {
    let status = r.status.to_string();
    let status = match r.status {
        500.. => style.bad(&status),
        400..=499 => style.warn(&status),
        _ => style.good(&status),
    };
    println!(
        "{} {} {status} · {} · {} query, DB {}",
        style.bold(&format!("#{}", r.seq)),
        r.path,
        fmt::ms(Some(r.duration_ms)),
        r.queries.len() + r.queries_dropped,
        fmt::ms(Some(r.db_ms))
    );
    if let Some(page) = &r.page {
        println!("  {}", style.dim(&format!("dari halaman {page}")));
    }
    if let Some(id) = &r.request_id {
        println!("  {}", style.dim(&format!("opskit trace {id}")));
    }
    for e in &r.events {
        println!("  {} {}: {}", style.warn(&e.level), e.target, e.message);
    }
    for q in &r.queries {
        let repeated = if q.repeated > REPEATED_QUERY_WARN {
            style.warn(&format!(" ×{} di request ini", q.repeated))
        } else if q.repeated > 1 {
            format!(" ×{}", q.repeated)
        } else {
            String::new()
        };
        println!(
            "  {}{repeated}  {}",
            fmt::ms(Some(q.duration_ms)),
            fmt::clip(&q.sql.split_whitespace().collect::<Vec<_>>().join(" "), 160)
        );
    }
    println!();
}
