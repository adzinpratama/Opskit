#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::Mutex;

use async_trait::async_trait;

use super::*;
use crate::config::Ops;

/// Target palsu: mensimulasikan direktori rilis dari skrip yang dikirim pipeline.
#[derive(Default)]
struct FakeTarget {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    current: Option<String>,
    releases: Vec<String>,
    history: String,
    scripts: Vec<String>,
    /// Rilis yang lolos health check.
    healthy: Vec<String>,
}

/// Argumen JSON dari `printf '%s\n' '<json>' >> file`.
fn printed_line(script: &str) -> String {
    let arg = script
        .strip_prefix(r"printf '%s\n' ")
        .and_then(|s| s.split(" >> ").next())
        .unwrap()
        .trim();
    arg[1..arg.len() - 1].replace(r"'\''", "'")
}

#[async_trait]
impl Target for FakeTarget {
    async fn sh(&self, script: &str) -> std::io::Result<Output> {
        let mut st = self.state.lock().unwrap();
        st.scripts.push(script.to_owned());
        let out = if script.starts_with("readlink") {
            Output::success(
                st.current
                    .as_ref()
                    .map_or(String::new(), |c| format!("releases/{c}\n")),
            )
        } else if script.starts_with("cat ") {
            Output::success(st.history.clone())
        } else if script.starts_with("ls -1") {
            Output::success(st.releases.join("\n"))
        } else if let Some(rest) = script.strip_prefix("mkdir -p ") {
            let dir = rest.split_whitespace().next().unwrap();
            st.releases.push(dir.rsplit('/').next().unwrap().to_owned());
            Output::success("")
        } else if let Some(rest) = script.strip_prefix("ln -sfn releases/") {
            st.current = Some(rest.split_whitespace().next().unwrap().to_owned());
            Output::success("")
        } else if script.starts_with("curl") {
            let ok = st.current.as_ref().is_some_and(|c| st.healthy.contains(c));
            if ok {
                Output::success("{}")
            } else {
                Output::failure("503")
            }
        } else if script.starts_with("printf") {
            let line = printed_line(script);
            st.history.push_str(&line);
            st.history.push('\n');
            Output::success("")
        } else if let Some(rest) = script.strip_prefix("rm -rf ") {
            let gone: Vec<String> = rest
                .split_whitespace()
                .map(|p| p.rsplit('/').next().unwrap().to_owned())
                .collect();
            st.releases.retain(|r| !gone.contains(r));
            Output::success("")
        } else {
            Output::success("")
        };
        Ok(out)
    }

    async fn upload(&self, local: &Path, _remote: &str) -> std::io::Result<Output> {
        assert!(local.exists(), "tarball harus ada sebelum diunggah");
        Ok(Output::success(""))
    }
}

/// Program lokal palsu: git selalu bersih kecuali `dirty`; `tar` membuat file keluaran.
#[derive(Default)]
struct FakeRunner {
    dirty: bool,
    calls: Mutex<Vec<String>>,
}

#[async_trait]
impl Runner for FakeRunner {
    async fn run(&self, inv: &Invocation) -> std::io::Result<Output> {
        self.calls.lock().unwrap().push(inv.display());
        Ok(
            match (inv.program.as_str(), inv.args.first().map(String::as_str)) {
                ("git", Some("rev-parse")) => Output::success("1a2b3c4d5e6f\n"),
                ("git", Some("status")) => Output::success(if self.dirty { " M x\n" } else { "" }),
                ("tar", _) => {
                    std::fs::write(&inv.args[1], b"tar").unwrap();
                    Output::success("")
                }
                _ => Output::success(""),
            },
        )
    }
}

const CONFIG: &str = r#"
[project]
name = "demo"
[app]
base_url = "http://127.0.0.1:3000"
health = "/health"
[deploy]
preflight = [{ run = ["cargo", "test"] }]
build = [{ run = ["cargo", "build", "--release"] }]
artifacts = [{ from = "bin/app", to = "bin/app" }, { from = "web", to = "public" }]
migrations = "src"
shared = [".env"]
keep_releases = 2
[targets.stage]
kind = "local"
root = "/srv/demo"
restart = "systemctl restart demo"
health_url = "http://127.0.0.1:3000/health"
"#;

fn project() -> (tempfile::TempDir, Ops) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("bin")).unwrap();
    std::fs::write(dir.path().join("bin/app"), b"elf").unwrap();
    std::fs::create_dir_all(dir.path().join("web/assets")).unwrap();
    std::fs::write(dir.path().join("web/assets/a.js"), b"js").unwrap();
    std::fs::create_dir_all(dir.path().join("src/mod_a/migrations")).unwrap();
    std::fs::write(dir.path().join("src/mod_a/migrations/001_init.sql"), b"").unwrap();
    let ops = Ops::parse(CONFIG, Path::new("ops.toml"), dir.path().to_path_buf()).unwrap();
    (dir, ops)
}

const FAST: VerifyPolicy = VerifyPolicy {
    interval: Duration::ZERO,
    attempts: 2,
};

fn deployer<'a>(ops: &'a Ops, target: &'a FakeTarget, runner: Arc<FakeRunner>) -> Deployer<'a> {
    Deployer::new(ops, "stage", target, runner, Some(FAST)).unwrap()
}

async fn ship(
    d: &Deployer<'_>,
    target: &FakeTarget,
    healthy: bool,
) -> Result<ReleaseRecord, DeployError> {
    let plan = d.plan().await.unwrap();
    if healthy {
        target
            .state
            .lock()
            .unwrap()
            .healthy
            .push(plan.release.to_string());
    }
    d.deploy(&plan, &mut |_| {}).await
}

#[tokio::test]
async fn deploy_runs_steps_in_order_and_records_the_release() {
    let (_dir, ops) = project();
    let target = FakeTarget::default();
    let runner = Arc::new(FakeRunner::default());
    let d = deployer(&ops, &target, Arc::clone(&runner));
    let plan = d.plan().await.unwrap();
    assert!(plan.current.is_none());
    assert!(plan.release.as_str().ends_with("-1a2b3c4d5e6f"));
    target
        .state
        .lock()
        .unwrap()
        .healthy
        .push(plan.release.to_string());

    let mut log = Vec::new();
    let rec = d
        .deploy(&plan, &mut |p| {
            if let Progress::Step(phase, _) = p {
                log.push(phase);
            }
        })
        .await
        .unwrap();
    assert_eq!(
        log,
        [
            Phase::Preflight,
            Phase::Build,
            Phase::Pack,
            Phase::Ship,
            Phase::Switch,
            Phase::Restart,
            Phase::Verify
        ]
    );
    assert_eq!(rec.status, ReleaseStatus::Active);
    assert_eq!(rec.migrations, ["001_init.sql"]);
    assert_eq!(d.history().await.unwrap().len(), 1);
    let st = target.state.lock().unwrap();
    assert_eq!(st.current.as_deref(), Some(plan.release.as_str()));
    assert!(
        st.scripts
            .iter()
            .any(|s| s.contains("ln -sfn /srv/demo/shared/.env"))
    );
    assert!(
        st.scripts
            .iter()
            .any(|s| s == "cd /srv/demo/current && systemctl restart demo")
    );
    let calls = runner.calls.lock().unwrap();
    assert!(calls.iter().any(|c| c == "cargo test"));
    assert!(calls.iter().any(|c| c.starts_with("tar -czf")));
}

#[tokio::test]
async fn unhealthy_release_is_rolled_back_automatically() {
    let (_dir, ops) = project();
    let target = FakeTarget::default();
    let runner = Arc::new(FakeRunner::default());
    let d = deployer(&ops, &target, runner);
    let first = ship(&d, &target, true).await.unwrap();

    // Rilis kedua harus ber-ID lain (detik berbeda).
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let err = ship(&d, &target, false).await.unwrap_err();
    assert!(
        matches!(err, DeployError::Unhealthy { rolled_back: true }),
        "{err}"
    );
    assert_eq!(d.current().await.unwrap(), Some(first.id.clone()));
    let history = d.history().await.unwrap();
    assert_eq!(history.last().unwrap().status, ReleaseStatus::Failed);
}

#[tokio::test]
async fn dirty_tree_is_refused_before_anything_changes() {
    let (_dir, ops) = project();
    let target = FakeTarget::default();
    let runner = Arc::new(FakeRunner {
        dirty: true,
        ..FakeRunner::default()
    });
    let d = deployer(&ops, &target, runner);
    let plan = d.plan().await.unwrap();
    assert!(plan.dirty);
    let before = target.state.lock().unwrap().scripts.len();
    assert!(matches!(
        d.deploy(&plan, &mut |_| {}).await,
        Err(DeployError::Dirty)
    ));
    assert_eq!(
        target.state.lock().unwrap().scripts.len(),
        before,
        "tidak ada perintah di target"
    );
}

#[tokio::test]
async fn rollback_returns_to_the_previous_release_and_old_ones_are_pruned() {
    let (dir, ops) = project();
    let target = FakeTarget::default();
    let d = deployer(&ops, &target, Arc::new(FakeRunner::default()));
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(ship(&d, &target, true).await.unwrap().id);
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    // keep_releases = 2: yang pertama dihapus.
    assert_eq!(d.releases().await.unwrap(), ids[1..]);

    // Migrasi baru dibandingkan dengan rilis aktif.
    std::fs::write(dir.path().join("src/mod_a/migrations/002_more.sql"), b"").unwrap();
    assert_eq!(d.plan().await.unwrap().new_migrations, ["002_more.sql"]);

    let back = d.rollback(None, &mut |_| {}).await.unwrap();
    assert_eq!(back, ids[1]);
    assert_eq!(d.current().await.unwrap(), Some(ids[1].clone()));
    assert_eq!(
        d.history().await.unwrap().last().unwrap().status,
        ReleaseStatus::Restored
    );
    let missing = ReleaseId::parse("20200101T000000Z-x").unwrap();
    assert!(matches!(
        d.rollback(Some(&missing), &mut |_| {}).await,
        Err(DeployError::UnknownRelease(_))
    ));
}

#[test]
fn finds_laravel_php_migrations_in_the_migrations_folder_itself() {
    let dir = tempfile::tempdir().unwrap();
    let migrations = dir.path().join("database/migrations");
    std::fs::create_dir_all(&migrations).unwrap();
    std::fs::write(
        migrations.join("2026_12_01_000000_create_users_table.php"),
        b"<?php",
    )
    .unwrap();
    std::fs::write(migrations.join("README.md"), b"").unwrap();
    let config = CONFIG.replace(
        r#"migrations = "src""#,
        r#"migrations = "database/migrations""#,
    );
    let ops = Ops::parse(&config, Path::new("ops.toml"), dir.path().to_path_buf()).unwrap();
    let target = FakeTarget::default();
    let d = deployer(&ops, &target, Arc::new(FakeRunner::default()));
    assert_eq!(d.migrations(), ["2026_12_01_000000_create_users_table.php"]);
}
