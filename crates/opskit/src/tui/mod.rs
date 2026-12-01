//! `opskit tui`: dashboard live di terminal.
//!
//! Pengumpulan data, pembacaan log, dan EXPLAIN berjalan di tugas async; loop UI berjalan di
//! thread sendiri (membaca tombol secara blocking) dan hanya membaca hasilnya lewat channel.

mod app;
mod view;

use std::sync::Arc;
use std::time::Duration;

use opskit_core::config::Ops;
use opskit_core::logs::{self, Filter, LogLine};
use opskit_core::pg::{Explain, Inspector};
use opskit_core::snapshot::{Collector, DbDepth, Snapshot};
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use tokio::sync::{mpsc, watch};

use self::app::{Action, App, ExplainView};
use crate::error::{AppError, AppResult};

/// Seberapa sering loop UI memeriksa tombol dan data baru.
const FRAME: Duration = Duration::from_millis(150);
/// Baris log awal yang dimuat.
const LOG_BACKLOG: u32 = 200;
const CHANNEL: usize = 256;

pub async fn run(ops: Ops, target: Option<String>, interval: Duration) -> AppResult {
    let monitor = ops.monitor(target.as_deref())?;
    let mut collector = Collector::new(ops.clone(), target.as_deref()).await?;
    let (snap_tx, snap_rx) = watch::channel::<Option<Arc<Snapshot>>>(None);
    let (pause_tx, mut pause_rx) = watch::channel(false);
    tokio::spawn(async move {
        loop {
            if !*pause_rx.borrow_and_update() {
                let s = collector.collect(DbDepth::Full).await;
                if snap_tx.send(Some(Arc::new(s))).is_err() {
                    return;
                }
            }
            tokio::select! {
                () = tokio::time::sleep(interval) => {}
                r = pause_rx.changed() => if r.is_err() { return },
            }
        }
    });

    let (log_tx, log_rx) = mpsc::channel::<LogLine>(CHANNEL);
    let log_error = match &monitor.logs {
        Some(source) => {
            let inv = logs::command(source, true, LOG_BACKLOG, monitor.ssh_host.as_deref());
            tokio::spawn(async move {
                let ended = match logs::stream(&inv, Filter::default(), log_tx.clone()).await {
                    Ok(()) => "pembaca log berhenti".to_owned(),
                    Err(e) => format!("pembaca log gagal: {e}"),
                };
                let _ = log_tx
                    .send(logs::parse_line(&format!("ERROR {ended}")))
                    .await;
            });
            None
        }
        None => Some("[logs] tidak dikonfigurasi di ops.toml".to_owned()),
    };

    let explainer = match &monitor.database_url_env {
        Some(env) => match ops.database_url(env) {
            Ok(url) => Inspector::connect(&url).await.ok(),
            Err(_) => None,
        },
        None => None,
    };
    let (ex_tx, mut ex_rx) = mpsc::channel::<String>(4);
    let (ex_done_tx, ex_done_rx) = mpsc::channel::<(String, Result<Explain, String>)>(4);
    tokio::spawn(async move {
        while let Some(sql) = ex_rx.recv().await {
            let result = match &explainer {
                // Teks dari pg_stat_statements berparameter → GENERIC_PLAN; selain itu ANALYZE
                // dalam transaksi READ ONLY.
                Some(db) => db.explain(&sql, true).await.map_err(|e| e.to_string()),
                None => Err("database tidak tersedia".into()),
            };
            if ex_done_tx.send((sql, result)).await.is_err() {
                return;
            }
        }
    });

    let ui = tokio::task::spawn_blocking(move || {
        ui_loop(UiChannels {
            snapshots: snap_rx,
            pause: pause_tx,
            logs: log_rx,
            log_error,
            explain: ex_tx,
            explained: ex_done_rx,
        })
    });
    ui.await
        .map_err(|e| AppError::Io(std::io::Error::other(e)))?
}

struct UiChannels {
    snapshots: watch::Receiver<Option<Arc<Snapshot>>>,
    pause: watch::Sender<bool>,
    logs: mpsc::Receiver<LogLine>,
    log_error: Option<String>,
    explain: mpsc::Sender<String>,
    explained: mpsc::Receiver<(String, Result<Explain, String>)>,
}

fn ui_loop(mut ch: UiChannels) -> AppResult {
    let mut terminal = ratatui::init();
    let mut app = App::new();
    app.log_error = ch.log_error.take();
    let result = (|| -> AppResult {
        loop {
            if ch.snapshots.has_changed().unwrap_or(false) {
                app.snapshot = ch.snapshots.borrow_and_update().clone();
            }
            while let Ok(line) = ch.logs.try_recv() {
                app.push_log(line);
            }
            if let Ok((sql, result)) = ch.explained.try_recv() {
                app.explain = Some(match result {
                    Ok(e) => ExplainView::Ready(sql, Box::new(e)),
                    Err(e) => ExplainView::Failed(sql, e),
                });
            }
            terminal.draw(|f| view::draw(f, &app))?;
            if !event::poll(FRAME)? {
                continue;
            }
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            let was_paused = app.paused;
            match app.on_key(key) {
                Action::Quit => return Ok(()),
                Action::Explain(sql) => {
                    let _ = ch.explain.try_send(sql);
                }
                Action::None => {}
            }
            if app.paused != was_paused {
                let _ = ch.pause.send(app.paused);
            }
        }
    })();
    ratatui::restore();
    result
}
