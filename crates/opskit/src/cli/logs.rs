//! `opskit logs` dan `opskit trace`: log aplikasi lokal atau dari server (lewat SSH).

use opskit_core::logs::{self, Filter, Level, LogLine, Trace};
use tokio::sync::mpsc;

use super::{Ctx, LogsArgs};
use crate::error::{AppError, AppResult};
use crate::fmt::Style;

/// Antrean baris dari pembaca log ke pencetak.
const LINE_BUFFER: usize = 1024;

fn reader(ctx: &Ctx, follow: bool, lines: u32) -> AppResult<opskit_core::shell::Invocation> {
    let monitor = ctx.ops.monitor(ctx.target.as_deref())?;
    let source = monitor
        .logs
        .ok_or_else(|| AppError::Usage("[logs] belum dikonfigurasi di ops.toml".into()))?;
    Ok(logs::command(
        &source,
        follow,
        lines,
        monitor.ssh_host.as_deref(),
    ))
}

pub(super) async fn run(ctx: &Ctx, args: &LogsArgs) -> AppResult {
    let min_level = match &args.level {
        Some(l) => Some(
            Level::parse(l).ok_or_else(|| AppError::Usage(format!("level tidak dikenal: {l}")))?,
        ),
        None => None,
    };
    let filter = Filter {
        min_level,
        request_id: args.request.clone(),
        contains: args.grep.clone(),
    };
    let inv = reader(ctx, args.follow, args.lines)?;
    let (tx, mut rx) = mpsc::channel(LINE_BUFFER);
    let task = tokio::spawn(async move { logs::stream(&inv, filter, tx).await });
    while let Some(line) = rx.recv().await {
        if ctx.json {
            ctx.print_json(&line)?;
        } else {
            println!("{}", render(&line, ctx.style));
        }
    }
    task.await
        .map_err(|e| AppError::Io(std::io::Error::other(e)))??;
    Ok(())
}

pub(super) async fn trace(ctx: &Ctx, request_id: &str, lines: u32) -> AppResult {
    let inv = reader(ctx, false, lines)?;
    let filter = Filter {
        request_id: Some(request_id.to_owned()),
        ..Filter::default()
    };
    let (tx, mut rx) = mpsc::channel(LINE_BUFFER);
    let task = tokio::spawn(async move { logs::stream(&inv, filter, tx).await });
    let mut found = Vec::new();
    while let Some(line) = rx.recv().await {
        found.push(line);
    }
    task.await
        .map_err(|e| AppError::Io(std::io::Error::other(e)))??;
    let trace = Trace::new(request_id, found);
    if ctx.json {
        return ctx.print_json(&trace);
    }
    if trace.lines.is_empty() {
        println!(
            "Tidak ada log untuk request {request_id} di {lines} baris terakhir (perbesar dengan -n)."
        );
        return Ok(());
    }
    let worst = trace.worst.map_or("—", Level::as_str);
    println!(
        "{} {} baris · level tertinggi {worst}",
        ctx.style.bold(&format!("Request {request_id}")),
        trace.lines.len()
    );
    for line in &trace.lines {
        println!("{}", render(line, ctx.style));
    }
    Ok(())
}

pub(super) fn render(line: &LogLine, style: Style) -> String {
    if line.level.is_none() && line.target.is_none() {
        return line.raw.clone();
    }
    let level = line.level.map_or("     ", Level::as_str);
    let level = match line.level {
        Some(Level::Error) => style.bad(level),
        Some(Level::Warn) => style.warn(level),
        _ => style.dim(level),
    };
    let time = line
        .timestamp
        .as_deref()
        .map(|t| t.get(11..23).unwrap_or(t))
        .unwrap_or_default();
    let target = line
        .target
        .as_deref()
        .map(|t| {
            t.rsplit("::")
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("::")
        })
        .unwrap_or_default();
    let fields: String = line
        .fields
        .iter()
        .map(|(k, v)| format!(" {k}={v}"))
        .collect();
    format!(
        "{} {level:<5} {} {}{}",
        style.dim(time),
        style.dim(&target),
        line.message,
        style.dim(&fields)
    )
}
