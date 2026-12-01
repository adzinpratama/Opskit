//! `opskit db …`: kualitas query dan keadaan PostgreSQL.

use opskit_core::pg::{Inspector, QueryFlag, QueryOrder};

use super::{Ctx, DbCommand, Order, confirm};
use crate::error::{AppError, AppResult};
use crate::fmt::{self, Align, Style, Table};

pub(super) async fn connect(ctx: &Ctx) -> AppResult<Inspector> {
    let monitor = ctx.ops.monitor(ctx.target.as_deref())?;
    let env = monitor
        .database_url_env
        .ok_or_else(|| AppError::Usage("[database] belum dikonfigurasi di ops.toml".into()))?;
    let url = ctx.ops.database_url(&env)?;
    Ok(Inspector::connect(&url).await?)
}

fn schemas(ctx: &Ctx) -> Vec<String> {
    ctx.ops
        .file
        .database
        .as_ref()
        .map(|d| d.schemas.clone())
        .unwrap_or_default()
}

fn slow_ms(ctx: &Ctx) -> f64 {
    ctx.ops
        .file
        .database
        .as_ref()
        .map_or(100.0, |d| d.slow_query_ms)
}

pub(crate) fn flag_text(f: QueryFlag) -> &'static str {
    match f {
        QueryFlag::Slow => "lambat",
        QueryFlag::LowCacheHit => "baca-disk",
        QueryFlag::TempFiles => "file-temp",
        QueryFlag::Erratic => "tidak-stabil",
        QueryFlag::ManyRows => "banyak-baris",
    }
}

fn order(o: Order) -> QueryOrder {
    match o {
        Order::Total => QueryOrder::Total,
        Order::Mean => QueryOrder::Mean,
        Order::Calls => QueryOrder::Calls,
        Order::Rows => QueryOrder::Rows,
        Order::Io => QueryOrder::Io,
    }
}

pub(super) async fn run(ctx: &Ctx, cmd: DbCommand) -> AppResult {
    let db = connect(ctx).await?;
    let style = ctx.style;
    match cmd {
        DbCommand::Top { by, limit } => {
            let rows = db.top_queries(order(by), limit, slow_ms(ctx)).await?;
            if ctx.json {
                return ctx.print_json(&rows);
            }
            let mut t = Table::new(&[
                ("total", Align::Right),
                ("rata2", Align::Right),
                ("maks", Align::Right),
                ("panggil", Align::Right),
                ("baris", Align::Right),
                ("cache", Align::Right),
                ("tanda", Align::Left),
                ("query", Align::Left),
            ]);
            for q in &rows {
                t.row(vec![
                    fmt::ms(Some(q.total_ms)),
                    fmt::ms(Some(q.mean_ms)),
                    fmt::ms(Some(q.max_ms)),
                    fmt::int(q.calls),
                    fmt::int(q.rows),
                    fmt::ratio(q.hit_ratio),
                    q.flags
                        .iter()
                        .map(|f| flag_text(*f))
                        .collect::<Vec<_>>()
                        .join(","),
                    q.query.clone(),
                ]);
            }
            print!("{}", t.render(style));
            println!(
                "{}",
                style.dim("Lihat rencananya: opskit db explain \"<query>\" (query berparameter memakai GENERIC_PLAN)")
            );
        }
        DbCommand::Activity => {
            let rows = db.activity().await?;
            if ctx.json {
                return ctx.print_json(&rows);
            }
            let mut t = Table::new(&[
                ("pid", Align::Right),
                ("query", Align::Right),
                ("transaksi", Align::Right),
                ("keadaan", Align::Left),
                ("tunggu", Align::Left),
                ("aplikasi", Align::Left),
                ("sql", Align::Left),
            ]);
            for a in &rows {
                t.row(vec![
                    a.pid.to_string(),
                    fmt::ms(a.query_ms),
                    fmt::ms(a.xact_ms),
                    a.state.clone(),
                    a.wait_event.clone().unwrap_or_default(),
                    a.application.clone(),
                    a.query.clone(),
                ]);
            }
            print!("{}", t.render(style));
            let idle = rows.iter().filter(|a| a.idle_in_transaction()).count();
            if idle > 0 {
                println!(
                    "{}",
                    style.warn(&format!(
                        "{idle} koneksi 'idle in transaction': menahan lock dan menghambat vacuum"
                    ))
                );
            }
        }
        DbCommand::Locks => {
            let rows = db.locks().await?;
            if ctx.json {
                return ctx.print_json(&rows);
            }
            if rows.is_empty() {
                println!("{}", style.good("Tidak ada query yang menunggu lock."));
            }
            for b in &rows {
                println!(
                    "{} pid {} menunggu {} — ditahan pid {:?} ({})",
                    style.bad("●"),
                    b.pid,
                    fmt::ms(b.waiting_ms),
                    b.blocked_by,
                    b.blocker_state
                );
                println!("    menunggu: {}", fmt::clip(&b.query, 200));
                println!("    penahan:  {}", fmt::clip(&b.blocker_query, 200));
            }
        }
        DbCommand::Tables => {
            let rows = db.tables(&schemas(ctx)).await?;
            if ctx.json {
                return ctx.print_json(&rows);
            }
            let mut t = Table::new(&[
                ("ukuran", Align::Right),
                ("baris", Align::Right),
                ("mati", Align::Right),
                ("seq", Align::Right),
                ("indeks", Align::Right),
                ("cache", Align::Right),
                ("vacuum", Align::Right),
                ("tanda", Align::Left),
                ("tabel", Align::Left),
            ]);
            for r in &rows {
                let mut flags = Vec::new();
                if r.seq_scan_heavy {
                    flags.push("seq-scan");
                }
                if r.bloated {
                    flags.push("perlu-vacuum");
                }
                t.row(vec![
                    fmt::bytes(r.total_bytes),
                    fmt::int(r.live_rows),
                    fmt::int(r.dead_rows),
                    fmt::int(r.seq_scan),
                    fmt::int(r.idx_scan),
                    fmt::ratio(r.hit_ratio),
                    fmt::age(r.vacuum_age_s),
                    flags.join(","),
                    format!("{}.{}", r.schema, r.name),
                ]);
            }
            print!("{}", t.render(style));
        }
        DbCommand::Indexes => {
            let rows = db.indexes(&schemas(ctx)).await?;
            if ctx.json {
                return ctx.print_json(&rows);
            }
            let mut t = Table::new(&[
                ("ukuran", Align::Right),
                ("dipakai", Align::Right),
                ("jenis", Align::Left),
                ("tanda", Align::Left),
                ("indeks", Align::Left),
            ]);
            for i in &rows {
                let kind = if i.is_primary {
                    "pk"
                } else if i.is_unique {
                    "unik"
                } else {
                    ""
                };
                t.row(vec![
                    fmt::bytes(i.bytes),
                    fmt::int(i.scans),
                    kind.to_owned(),
                    if i.unused {
                        "tak-terpakai".into()
                    } else {
                        String::new()
                    },
                    format!("{}.{} ({})", i.schema, i.name, i.table_name),
                ]);
            }
            print!("{}", t.render(style));
            println!(
                "{}",
                style
                    .dim("Statistik pemakaian dihitung sejak reset statistik terakhir PostgreSQL.")
            );
        }
        DbCommand::Cache => {
            let c = db.cache_and_connections().await?;
            if ctx.json {
                return ctx.print_json(&c);
            }
            let hit = fmt::ratio(c.hit_ratio);
            println!(
                "Hit buffer cache  {}",
                if c.low_hit_ratio {
                    style.warn(&hit)
                } else {
                    style.good(&hit)
                }
            );
            println!(
                "Commit/rollback   {} / {}",
                fmt::int(c.commits),
                fmt::int(c.rollbacks)
            );
            println!("Deadlock          {}", fmt::int(c.deadlocks));
            println!("File sementara    {}", fmt::bytes(c.temp_bytes));
            println!("Koneksi");
            for (state, n) in &c.connections {
                println!("  {state:<28} {n}");
            }
        }
        DbCommand::Explain { sql, no_analyze } => {
            let e = db.explain(&sql, !no_analyze).await?;
            if ctx.json {
                return ctx.print_json(&e);
            }
            print_explain(&e, style);
        }
        DbCommand::Setup => {
            let o = db.setup().await?;
            println!(
                "{} pg_stat_statements aktif di {} (PostgreSQL {}).",
                style.good("✓"),
                o.database,
                o.version
            );
        }
        DbCommand::Reset { yes } => {
            if !yes && !confirm("Kosongkan statistik query (pg_stat_statements)?")? {
                println!("Batal.");
                return Ok(());
            }
            db.reset_statements().await?;
            println!("{} Statistik query dikosongkan.", style.good("✓"));
        }
    }
    Ok(())
}

pub(super) fn print_explain(e: &opskit_core::pg::Explain, style: Style) {
    if !e.analyzed {
        println!(
            "{}",
            style.dim("Rencana saja (tanpa ANALYZE): waktu nyata tidak diukur.")
        );
    }
    for n in &e.nodes {
        let indent = "  ".repeat(n.depth);
        let target = n
            .relation
            .as_deref()
            .map(|r| format!(" on {r}"))
            .unwrap_or_default();
        let index = n
            .index
            .as_deref()
            .map(|i| format!(" using {i}"))
            .unwrap_or_default();
        let timing = match (n.self_ms, n.actual_rows) {
            (Some(ms), Some(rows)) => format!(
                "  sendiri {} · {} baris (perkiraan {})",
                fmt::ms(Some(ms)),
                fmt::num(rows),
                fmt::num(n.plan_rows)
            ),
            _ => format!(
                "  perkiraan {} baris · biaya {:.0}",
                fmt::num(n.plan_rows),
                n.cost
            ),
        };
        let line = format!("{indent}{}{target}{index}", n.node_type);
        let line = if n.misestimated {
            style.warn(&line)
        } else {
            line
        };
        println!("{line}{}", style.dim(&timing));
    }
    if let (Some(p), Some(x)) = (e.planning_ms, e.execution_ms) {
        println!(
            "\nPerencanaan {} · eksekusi {}",
            fmt::ms(Some(p)),
            fmt::ms(Some(x))
        );
    }
    for note in &e.notes {
        println!("{} {note}", style.warn("•"));
    }
}
