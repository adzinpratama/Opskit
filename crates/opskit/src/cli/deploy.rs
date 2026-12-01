//! `opskit deploy …`: rencana, jalankan, rollback, riwayat.

use std::sync::Arc;

use opskit_core::deploy::{Deployer, Plan, Progress, ReleaseId, ReleaseStatus, target_for};
use opskit_core::shell::SystemRunner;

use super::{Ctx, DeployCommand, confirm};
use crate::error::{AppError, AppResult};
use crate::fmt::{Align, Style, Table};

pub(super) async fn run(ctx: &Ctx, cmd: DeployCommand) -> AppResult {
    let name = ctx.require_target()?;
    let target_cfg = ctx.ops.target(name)?;
    let runner = Arc::new(SystemRunner);
    let target = target_for(target_cfg, runner.clone());
    let deployer = Deployer::new(&ctx.ops, name, target.as_ref(), runner, None)?;
    let style = ctx.style;
    let mut report = |p: Progress| print_progress(&p, style);

    match cmd {
        DeployCommand::Plan => {
            let plan = deployer.plan().await?;
            if ctx.json {
                return ctx.print_json(&plan);
            }
            print_plan(&plan, style);
        }
        DeployCommand::Run { yes } => {
            let plan = deployer.plan().await?;
            if !ctx.json {
                print_plan(&plan, style);
            }
            if !yes && !confirm(&format!("Deploy {} ke {name}?", plan.release))? {
                println!("Batal.");
                return Ok(());
            }
            let record = deployer.deploy(&plan, &mut report).await?;
            if ctx.json {
                return ctx.print_json(&record);
            }
            println!("{} {} aktif di {name}.", style.good("✓"), record.id);
        }
        DeployCommand::Rollback { to, yes } => {
            let to = match to {
                Some(raw) => Some(
                    ReleaseId::parse(&raw)
                        .ok_or_else(|| AppError::Usage(format!("ID rilis tidak valid: {raw}")))?,
                ),
                None => None,
            };
            let current = deployer.current().await?;
            let what = to
                .as_ref()
                .map_or_else(|| "rilis sebelumnya".to_owned(), ToString::to_string);
            let from = current
                .as_ref()
                .map_or_else(|| "—".to_owned(), ToString::to_string);
            if !yes && !confirm(&format!("Rollback {name} dari {from} ke {what}?"))? {
                println!("Batal.");
                return Ok(());
            }
            let id = deployer.rollback(to.as_ref(), &mut report).await?;
            println!("{} {id} aktif lagi di {name}.", style.good("✓"));
            println!(
                "{}",
                style.dim("Ingat: migrasi database dari rilis yang dibatalkan tetap berlaku.")
            );
        }
        DeployCommand::History => {
            let history = deployer.history().await?;
            let current = deployer.current().await?;
            let releases = deployer.releases().await?;
            if ctx.json {
                return ctx.print_json(&serde_json::json!({
                    "current": current, "releases": releases, "history": history,
                }));
            }
            let mut t = Table::new(&[
                ("", Align::Left),
                ("status", Align::Left),
                ("waktu", Align::Left),
                ("sebelumnya", Align::Left),
                ("rilis", Align::Left),
            ]);
            for r in history.iter().rev() {
                let status = match r.status {
                    ReleaseStatus::Active => "aktif",
                    ReleaseStatus::Failed => "gagal",
                    ReleaseStatus::Restored => "dipulihkan",
                };
                let here = if current.as_ref() == Some(&r.id) && releases.contains(&r.id) {
                    "●"
                } else {
                    ""
                };
                t.row(vec![
                    here.to_owned(),
                    status.to_owned(),
                    r.at.clone(),
                    r.previous
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                    r.id.to_string(),
                ]);
            }
            if t.is_empty() {
                println!("Belum ada riwayat deploy di {name}.");
            } else {
                print!("{}", t.render(style));
            }
        }
    }
    Ok(())
}

fn print_plan(plan: &Plan, style: Style) {
    println!(
        "{} {} → {}",
        style.bold("Rencana"),
        plan.release,
        plan.target
    );
    println!(
        "  aktif sekarang: {}",
        plan.current
            .as_ref()
            .map_or_else(|| "— (deploy pertama)".to_owned(), ToString::to_string)
    );
    for (i, s) in plan.steps.iter().enumerate() {
        println!("  {}. {s}", i + 1);
    }
    if plan.dirty {
        println!("{}", style.warn("  ! ada perubahan yang belum di-commit"));
    }
    for m in &plan.new_migrations {
        println!(
            "{}",
            style.warn(&format!(
                "  ! migrasi baru {m}: rollback tidak membatalkannya"
            ))
        );
    }
}

fn print_progress(p: &Progress, style: Style) {
    match p {
        Progress::Step(phase, detail) => {
            println!("{} {:<10} {detail}", style.bold("→"), phase.label())
        }
        Progress::Note(n) => println!("  {}", style.dim(n)),
        Progress::Warn(w) => println!("  {}", style.warn(&format!("! {w}"))),
    }
}
