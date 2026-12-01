//! `opskit doctor`: memeriksa apakah semua yang dibutuhkan pemantauan dan deploy tersedia.

use opskit_core::config::{LogSource, TargetKind};
use opskit_core::metrics;
use opskit_core::pg::Inspector;
use opskit_core::snapshot::{Collector, DbDepth};

use super::Ctx;
use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Ok,
    /// Bukan masalah, hanya keterangan (mis. panel yang menunggu data pertama).
    Info,
    Warn,
    Fail,
}

struct Report {
    style: crate::fmt::Style,
    failed: bool,
}

impl Report {
    fn line(&mut self, v: Verdict, what: &str, detail: &str) {
        let mark = match v {
            Verdict::Ok => self.style.good("✓"),
            Verdict::Info => self.style.dim("·"),
            Verdict::Warn => self.style.warn("!"),
            Verdict::Fail => {
                self.failed = true;
                self.style.bad("✗")
            }
        };
        println!("{mark} {what:<22} {detail}");
    }
}

pub(super) async fn run(ctx: &Ctx) -> AppResult {
    let mut r = Report {
        style: ctx.style,
        failed: false,
    };
    let ops = &ctx.ops;
    r.line(
        Verdict::Ok,
        "ops.toml",
        &format!("{} ({})", ops.file.project.name, ops.root.display()),
    );
    let monitor = ops.monitor(ctx.target.as_deref())?;

    let mut collector = Collector::new(ops.clone(), ctx.target.as_deref()).await?;
    let snap = collector.collect(DbDepth::None).await;
    let live = if snap.live.ok {
        Verdict::Ok
    } else {
        Verdict::Fail
    };
    r.line(
        live,
        "aplikasi hidup",
        &format!("{}{}", monitor.base_url, monitor.health),
    );
    if let Some(ready) = &snap.ready {
        let v = if ready.ok { Verdict::Ok } else { Verdict::Fail };
        r.line(
            v,
            "aplikasi siap",
            &ready
                .body
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
        );
    }

    match &monitor.metrics_url {
        None => r.line(
            Verdict::Warn,
            "metrik",
            "app.metrics_url kosong: panel & statistik HTTP mati",
        ),
        Some(url) => match metrics::scrape(&reqwest::Client::new(), url).await {
            Err(e) => r.line(
                Verdict::Fail,
                "metrik",
                &format!("{e} (backend dijalankan dengan METRICS_ADDR?)"),
            ),
            Ok(s) => {
                r.line(
                    Verdict::Ok,
                    "metrik",
                    &format!("{url} · {} family", s.families.len()),
                );
                if s.family(&ops.file.http.requests).is_none() {
                    r.line(
                        Verdict::Warn,
                        "metrik HTTP",
                        &format!(
                            "{} belum ada (belum ada request, atau nama di [http] salah)",
                            ops.file.http.requests
                        ),
                    );
                }
                // Counter/histogram baru muncul setelah kejadian pertama: itu normal, bukan masalah.
                let waiting: Vec<&str> = ops
                    .file
                    .panels
                    .iter()
                    .filter(|p| s.family(&p.metric).is_none())
                    .map(|p| p.title.as_str())
                    .collect();
                if !waiting.is_empty() {
                    r.line(
                        Verdict::Info,
                        "panel",
                        &format!(
                            "{} dari {} menunggu kejadian pertama: {}",
                            waiting.len(),
                            ops.file.panels.len(),
                            waiting.join(", ")
                        ),
                    );
                }
            }
        },
    }

    match &monitor.database_url_env {
        None => r.line(Verdict::Warn, "database", "[database] tidak dikonfigurasi"),
        Some(env) => match ops.database_url(env) {
            Err(e) => r.line(Verdict::Fail, "database", &e.to_string()),
            Ok(url) => match Inspector::connect(&url).await {
                Err(e) => r.line(Verdict::Fail, "database", &e.to_string()),
                Ok(db) => match db.overview().await {
                    Err(e) => r.line(Verdict::Fail, "database", &e.to_string()),
                    Ok(o) => {
                        r.line(
                            Verdict::Ok,
                            "database",
                            &format!("{} · PostgreSQL {}", o.database, o.version),
                        );
                        let (v, msg) = match (o.statements_preloaded, o.statements_installed) {
                            (true, true) => (Verdict::Ok, "aktif".to_owned()),
                            (true, false) => (Verdict::Warn, "dimuat tapi belum dibuat: jalankan `opskit db setup`".to_owned()),
                            (false, _) => (
                                Verdict::Warn,
                                "belum dimuat: set shared_preload_libraries=pg_stat_statements lalu restart PostgreSQL".to_owned(),
                            ),
                        };
                        r.line(v, "pg_stat_statements", &msg);
                    }
                },
            },
        },
    }

    match &monitor.logs {
        None => r.line(Verdict::Warn, "log", "[logs] tidak dikonfigurasi"),
        Some(source) => {
            let program = match source {
                LogSource::File { .. } => "tail",
                LogSource::Journald { .. } => "journalctl",
                LogSource::Docker { .. } => "docker",
                LogSource::Command { command } => command.first().map_or("", String::as_str),
            };
            let detail = format!("{source:?}");
            if monitor.ssh_host.is_some() || which(program) {
                r.line(Verdict::Ok, "log", &detail);
            } else {
                r.line(
                    Verdict::Fail,
                    "log",
                    &format!("{program} tidak ditemukan di PATH"),
                );
            }
        }
    }

    if ops.file.deploy.is_none() {
        r.line(Verdict::Warn, "deploy", "[deploy] tidak dikonfigurasi");
    }
    for (name, t) in &ops.file.targets {
        let kind = match t.kind {
            TargetKind::Local => "lokal".to_owned(),
            TargetKind::Ssh => format!("ssh {}", t.host.as_deref().unwrap_or("?")),
        };
        r.line(
            Verdict::Ok,
            &format!("target {name}"),
            &format!("{kind} · {}", t.root),
        );
    }
    for tool in ["git", "tar"] {
        if !which(tool) {
            r.line(
                Verdict::Fail,
                tool,
                "tidak ditemukan di PATH (dibutuhkan deploy)",
            );
        }
    }

    if r.failed {
        Err(AppError::Unhealthy)
    } else {
        Ok(())
    }
}

fn which(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}
