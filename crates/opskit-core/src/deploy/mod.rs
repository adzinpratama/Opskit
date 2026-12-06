//! Deploy berbasis rilis: `<root>/releases/<id>/` + symlink `current` + `<root>/shared/`.
//!
//! Alur: rencana → preflight → build → kemas → kirim → pindah symlink (atomik) → restart →
//! verifikasi health. Jika verifikasi gagal, symlink dikembalikan ke rilis sebelumnya dan
//! aplikasi di-restart lagi. Riwayat ditulis di `<root>/releases.jsonl` di target.
//!
//! Migrasi database **tidak** ikut di-rollback (aplikasi menjalankannya saat start); karena itu
//! migrasi baru di rilis diperingatkan di rencana.

mod target;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;

pub use self::target::{LocalTarget, SshTarget, Target, target_for};
use crate::config::{DeployConfig, Ops, TargetConfig};
use crate::shell::{Invocation, Output, Runner, quote};

/// Direktori kerja build lokal (relatif project).
const WORK_DIR: &str = "target/opskit";
const HISTORY_FILE: &str = "releases.jsonl";
const RELEASE_FILE: &str = "RELEASE";
/// Jeda antar-percobaan cek health.
pub const VERIFY_INTERVAL: Duration = Duration::from_secs(2);
const CURL_TIMEOUT_SECS: u32 = 5;

#[derive(Debug, Error)]
pub enum DeployError {
    #[error("{0} belum dikonfigurasi di ops.toml")]
    NotConfigured(&'static str),
    #[error("ada perubahan yang belum di-commit; commit dulu atau set deploy.allow_dirty")]
    Dirty,
    #[error("{what} gagal:\n{detail}")]
    Command { what: String, detail: String },
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("health check gagal setelah restart{}", if *.rolled_back { "; rilis sebelumnya dipulihkan" } else { "" })]
    Unhealthy { rolled_back: bool },
    #[error("tidak ada rilis untuk rollback")]
    NoPrevious,
    #[error("rilis `{0}` tidak ada di target")]
    UnknownRelease(String),
}

/// ID rilis: waktu UTC + commit, terurut menurut waktu (`20261201T101530Z-1a2b3c4d`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReleaseId(String);

impl ReleaseId {
    pub fn new(at: OffsetDateTime, sha: &str) -> Self {
        let stamp = at
            .format(format_description!(
                "[year][month][day]T[hour][minute][second]Z"
            ))
            .unwrap_or_default();
        let sha: String = sha
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(12)
            .collect();
        Self(format!("{stamp}-{sha}"))
    }

    /// Hanya nama aman (dipakai di path dan skrip).
    pub fn parse(s: &str) -> Option<Self> {
        let ok = !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        ok.then(|| Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ReleaseId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseStatus {
    /// Dideploy dan sehat.
    Active,
    /// Gagal health check (lalu dipulihkan ke rilis sebelumnya bila ada).
    Failed,
    /// Dijadikan aktif lagi lewat rollback.
    Restored,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseRecord {
    pub id: ReleaseId,
    pub sha: String,
    pub at: String,
    pub status: ReleaseStatus,
    pub previous: Option<ReleaseId>,
    #[serde(default)]
    pub migrations: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preflight,
    Build,
    Pack,
    Ship,
    Switch,
    Restart,
    Verify,
    Rollback,
    Prune,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preflight => "preflight",
            Self::Build => "build",
            Self::Pack => "kemas",
            Self::Ship => "kirim",
            Self::Switch => "pindah",
            Self::Restart => "restart",
            Self::Verify => "verifikasi",
            Self::Rollback => "rollback",
            Self::Prune => "bersihkan",
        }
    }
}

/// Laporan kemajuan untuk CLI.
#[derive(Debug, Clone)]
pub enum Progress {
    Step(Phase, String),
    Note(String),
    Warn(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub target: String,
    pub release: ReleaseId,
    pub sha: String,
    pub dirty: bool,
    pub current: Option<ReleaseId>,
    pub new_migrations: Vec<String>,
    pub steps: Vec<String>,
}

/// Cara verifikasi health (tes memakai jeda nol).
#[derive(Debug, Clone, Copy)]
pub struct VerifyPolicy {
    pub interval: Duration,
    pub attempts: u32,
}

impl VerifyPolicy {
    pub fn for_target(t: &TargetConfig) -> Self {
        let interval = VERIFY_INTERVAL;
        let attempts = u32::try_from(t.verify_timeout_secs / interval.as_secs().max(1))
            .unwrap_or(u32::MAX)
            .max(1);
        Self { interval, attempts }
    }
}

pub struct Deployer<'a> {
    ops: &'a Ops,
    config: &'a DeployConfig,
    target_name: &'a str,
    target_cfg: &'a TargetConfig,
    target: &'a dyn Target,
    runner: Arc<dyn Runner>,
    verify: VerifyPolicy,
}

type Report<'r> = &'r mut (dyn FnMut(Progress) + Send);

impl<'a> Deployer<'a> {
    pub fn new(
        ops: &'a Ops,
        target_name: &'a str,
        target: &'a dyn Target,
        runner: Arc<dyn Runner>,
        verify: Option<VerifyPolicy>,
    ) -> Result<Self, DeployError> {
        let config = ops
            .file
            .deploy
            .as_ref()
            .ok_or(DeployError::NotConfigured("[deploy]"))?;
        let target_cfg = ops
            .target(target_name)
            .map_err(|_| DeployError::NotConfigured("target"))?;
        Ok(Self {
            ops,
            config,
            target_name,
            target_cfg,
            target,
            runner,
            verify: verify.unwrap_or_else(|| VerifyPolicy::for_target(target_cfg)),
        })
    }

    fn root(&self) -> &str {
        &self.target_cfg.root
    }

    /// Rencana deploy. Hanya membaca (git lokal, symlink dan riwayat di target).
    pub async fn plan(&self) -> Result<Plan, DeployError> {
        let sha = self
            .local(
                Invocation::new("git", ["rev-parse", "--short=12", "HEAD"]),
                "git rev-parse",
            )
            .await?
            .stdout
            .trim()
            .to_owned();
        let dirty = !self
            .local(
                Invocation::new("git", ["status", "--porcelain"]),
                "git status",
            )
            .await?
            .stdout
            .trim()
            .is_empty();
        let current = self.current().await?;
        let history = self.history().await?;
        let migrations = self.migrations();
        let known: BTreeSet<&str> = current
            .as_ref()
            .and_then(|c| history.iter().rev().find(|r| &r.id == c))
            .map(|r| r.migrations.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let new_migrations = if current.is_some() {
            migrations
                .iter()
                .filter(|m| !known.contains(m.as_str()))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let release = ReleaseId::new(OffsetDateTime::now_utc(), &sha);
        let mut steps = Vec::new();
        for s in &self.config.preflight {
            steps.push(format!("preflight: {}", s.run.join(" ")));
        }
        for s in &self.config.build {
            steps.push(format!("build: {}", s.run.join(" ")));
        }
        steps.push(format!(
            "kemas: {}",
            self.config
                .artifacts
                .iter()
                .map(|a| format!("{} → {}", a.from.display(), a.to.display()))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let root = self.root();
        steps.push(format!(
            "kirim ke {}:{root}/releases/{release}",
            self.target_name
        ));
        steps.push(format!("pindah {root}/current → releases/{release}"));
        steps.push(format!("restart: {}", self.target_cfg.restart));
        steps.push(format!("verifikasi: {}", self.target_cfg.health_url));
        Ok(Plan {
            target: self.target_name.to_owned(),
            release,
            sha,
            dirty,
            current,
            new_migrations,
            steps,
        })
    }

    /// Menjalankan rencana. Jika health gagal, rilis sebelumnya dipulihkan otomatis.
    pub async fn deploy(
        &self,
        plan: &Plan,
        report: Report<'_>,
    ) -> Result<ReleaseRecord, DeployError> {
        if plan.dirty && !self.config.allow_dirty {
            return Err(DeployError::Dirty);
        }
        for m in &plan.new_migrations {
            report(Progress::Warn(format!(
                "migrasi baru {m}: rollback tidak membatalkannya"
            )));
        }
        for step in &self.config.preflight {
            report(Progress::Step(Phase::Preflight, step.run.join(" ")));
            self.local(self.step(step), &step.run.join(" ")).await?;
        }
        for step in &self.config.build {
            report(Progress::Step(Phase::Build, step.run.join(" ")));
            self.local(self.step(step), &step.run.join(" ")).await?;
        }
        report(Progress::Step(Phase::Pack, plan.release.to_string()));
        let tarball = self.pack(plan).await?;

        let (root, id) = (self.root(), &plan.release);
        report(Progress::Step(Phase::Ship, format!("{root}/releases/{id}")));
        self.remote(
            &format!("mkdir -p {root}/releases/{id} {root}/shared"),
            "siapkan direktori",
        )
        .await?;
        let remote_tar = format!("{root}/releases/{id}.tar.gz");
        let up = self.target.upload(&tarball, &remote_tar).await?;
        check(up, "unggah rilis")?;
        let _ = tokio::fs::remove_file(&tarball).await;
        self.remote(
            &format!("tar -xzf {remote_tar} -C {root}/releases/{id} && rm -f {remote_tar}"),
            "buka rilis",
        )
        .await?;
        for shared in &self.config.shared {
            let name = quote(shared);
            let out = self
                .remote(
                    &format!(
                        "[ -e {root}/shared/{name} ] || echo missing; ln -sfn {root}/shared/{name} {root}/releases/{id}/{name}"
                    ),
                    "tautkan file bersama",
                )
                .await?;
            if out.stdout.contains("missing") {
                report(Progress::Warn(format!("{root}/shared/{shared} belum ada")));
            }
        }

        let previous = self.current().await?;
        report(Progress::Step(
            Phase::Switch,
            format!("current → releases/{id}"),
        ));
        self.switch(id).await?;
        let record = ReleaseRecord {
            id: id.clone(),
            sha: plan.sha.clone(),
            at: now_rfc3339(),
            status: ReleaseStatus::Active,
            previous: previous.clone(),
            migrations: self.migrations(),
        };

        if self.restart_and_verify(report).await? {
            self.append_history(&record).await?;
            self.prune(id, previous.as_ref(), report).await;
            return Ok(record);
        }

        let failed = ReleaseRecord {
            status: ReleaseStatus::Failed,
            ..record
        };
        self.append_history(&failed).await?;
        let Some(prev) = previous else {
            return Err(DeployError::Unhealthy { rolled_back: false });
        };
        report(Progress::Step(
            Phase::Rollback,
            format!("current → releases/{prev}"),
        ));
        self.switch(&prev).await?;
        let healthy = self.restart_and_verify(report).await?;
        if !healthy {
            report(Progress::Warn("rilis sebelumnya juga tidak sehat".into()));
        }
        Err(DeployError::Unhealthy { rolled_back: true })
    }

    /// Mengaktifkan rilis `to` (default: rilis sebelum yang aktif sekarang).
    pub async fn rollback(
        &self,
        to: Option<&ReleaseId>,
        report: Report<'_>,
    ) -> Result<ReleaseId, DeployError> {
        let current = self.current().await?;
        let releases = self.releases().await?;
        let target = match to {
            Some(id) if releases.contains(id) => id.clone(),
            Some(id) => return Err(DeployError::UnknownRelease(id.to_string())),
            None => {
                let history = self.history().await?;
                let from_record = current
                    .as_ref()
                    .and_then(|c| history.iter().rev().find(|r| &r.id == c))
                    .and_then(|r| r.previous.clone())
                    .filter(|p| releases.contains(p));
                // Tanpa catatan: rilis terbaru sebelum yang aktif.
                from_record
                    .or_else(|| {
                        releases
                            .iter()
                            .rev()
                            .find(|r| {
                                Some(*r) != current.as_ref()
                                    && current.as_ref().is_none_or(|c| *r < c)
                            })
                            .cloned()
                    })
                    .ok_or(DeployError::NoPrevious)?
            }
        };
        report(Progress::Step(
            Phase::Rollback,
            format!("current → releases/{target}"),
        ));
        self.switch(&target).await?;
        if !self.restart_and_verify(report).await? {
            return Err(DeployError::Unhealthy { rolled_back: false });
        }
        let sha = target
            .as_str()
            .rsplit('-')
            .next()
            .unwrap_or_default()
            .to_owned();
        self.append_history(&ReleaseRecord {
            id: target.clone(),
            sha,
            at: now_rfc3339(),
            status: ReleaseStatus::Restored,
            previous: current,
            migrations: Vec::new(),
        })
        .await?;
        Ok(target)
    }

    /// Riwayat dari `<root>/releases.jsonl` (baris rusak dilewati).
    pub async fn history(&self) -> Result<Vec<ReleaseRecord>, DeployError> {
        let out = self
            .target
            .sh(&format!(
                "cat {}/{HISTORY_FILE} 2>/dev/null || true",
                self.root()
            ))
            .await?;
        Ok(out
            .stdout
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect())
    }

    /// Rilis yang aktif sekarang (`current` → `releases/<id>`).
    pub async fn current(&self) -> Result<Option<ReleaseId>, DeployError> {
        let out = self
            .target
            .sh(&format!(
                "readlink {}/current 2>/dev/null || true",
                self.root()
            ))
            .await?;
        Ok(out
            .stdout
            .trim()
            .rsplit('/')
            .next()
            .and_then(ReleaseId::parse))
    }

    /// Rilis yang ada di target, terurut lama → baru.
    pub async fn releases(&self) -> Result<Vec<ReleaseId>, DeployError> {
        let out = self
            .target
            .sh(&format!(
                "ls -1 {}/releases 2>/dev/null || true",
                self.root()
            ))
            .await?;
        let mut ids: Vec<ReleaseId> = out
            .stdout
            .lines()
            .filter(|l| !l.ends_with(".tar.gz"))
            .filter_map(|l| ReleaseId::parse(l.trim()))
            .collect();
        ids.sort();
        Ok(ids)
    }

    async fn switch(&self, id: &ReleaseId) -> Result<(), DeployError> {
        let root = self.root();
        self.remote(
            &format!("ln -sfn releases/{id} {root}/current.next && mv -fT {root}/current.next {root}/current"),
            "pindah symlink",
        )
        .await
        .map(|_| ())
    }

    /// `true` jika sehat setelah restart.
    async fn restart_and_verify(&self, report: Report<'_>) -> Result<bool, DeployError> {
        let root = self.root();
        report(Progress::Step(
            Phase::Restart,
            self.target_cfg.restart.clone(),
        ));
        self.remote(
            &format!("cd {root}/current && {}", self.target_cfg.restart),
            "restart",
        )
        .await?;
        let url = quote(&self.target_cfg.health_url);
        report(Progress::Step(
            Phase::Verify,
            self.target_cfg.health_url.clone(),
        ));
        for attempt in 1..=self.verify.attempts {
            let out = self
                .target
                .sh(&format!("curl -fsS --max-time {CURL_TIMEOUT_SECS} {url}"))
                .await?;
            if out.ok() {
                report(Progress::Note(format!("sehat (percobaan {attempt})")));
                return Ok(true);
            }
            if attempt < self.verify.attempts {
                tokio::time::sleep(self.verify.interval).await;
            }
        }
        Ok(false)
    }

    async fn append_history(&self, record: &ReleaseRecord) -> Result<(), DeployError> {
        let line =
            serde_json::to_string(record).map_err(|e| DeployError::Io(std::io::Error::other(e)))?;
        self.remote(
            &format!(
                "printf '%s\\n' {} >> {}/{HISTORY_FILE}",
                quote(&line),
                self.root()
            ),
            "catat riwayat",
        )
        .await
        .map(|_| ())
    }

    /// Menyisakan `keep_releases` rilis terbaru; rilis aktif dan sebelumnya tidak pernah dihapus.
    async fn prune(&self, current: &ReleaseId, previous: Option<&ReleaseId>, report: Report<'_>) {
        let Ok(releases) = self.releases().await else {
            return;
        };
        let keep = self.config.keep_releases;
        let old: Vec<&ReleaseId> = releases
            .iter()
            .take(releases.len().saturating_sub(keep))
            .filter(|r| *r != current && Some(*r) != previous)
            .collect();
        if old.is_empty() {
            return;
        }
        let root = self.root();
        let paths: Vec<String> = old.iter().map(|r| format!("{root}/releases/{r}")).collect();
        report(Progress::Step(
            Phase::Prune,
            format!("{} rilis lama", old.len()),
        ));
        if let Err(e) = self
            .remote(&format!("rm -rf {}", paths.join(" ")), "hapus rilis lama")
            .await
        {
            report(Progress::Warn(e.to_string()));
        }
    }

    /// Menyalin artefak ke direktori rilis sementara lalu membuat tarball.
    async fn pack(&self, plan: &Plan) -> Result<PathBuf, DeployError> {
        let work = self.ops.root.join(WORK_DIR);
        let stage = work.join(plan.release.as_str());
        let tarball = work.join(format!("{}.tar.gz", plan.release));
        let root = self.ops.root.clone();
        let artifacts = self.config.artifacts.clone();
        let stamp = format!("{}\n{}\n", plan.release, plan.sha);
        let stage_dir = stage.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            if stage_dir.exists() {
                std::fs::remove_dir_all(&stage_dir)?;
            }
            std::fs::create_dir_all(&stage_dir)?;
            for a in &artifacts {
                let from = root.join(&a.from);
                if !from.exists() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("artefak {} tidak ada (build gagal?)", from.display()),
                    ));
                }
                copy_all(&from, &stage_dir.join(&a.to))?;
            }
            std::fs::write(stage_dir.join(RELEASE_FILE), stamp)
        })
        .await
        .map_err(std::io::Error::other)??;
        self.local(
            Invocation::new(
                "tar",
                [
                    "-czf".to_owned(),
                    tarball.to_string_lossy().into_owned(),
                    "-C".to_owned(),
                    stage.to_string_lossy().into_owned(),
                    ".".to_owned(),
                ],
            ),
            "tar",
        )
        .await?;
        let _ = tokio::fs::remove_dir_all(&stage).await;
        Ok(tarball)
    }

    /// Nama file migrasi (`*/migrations/*.sql`) di bawah `deploy.migrations`.
    fn migrations(&self) -> Vec<String> {
        let Some(dir) = &self.config.migrations else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let root = self.ops.root.join(dir);
        // `migrations = "database/migrations"` (Laravel) menunjuk foldernya langsung.
        let is_migrations = root.file_name().is_some_and(|n| n == "migrations");
        collect_migrations(&root, is_migrations, &mut out);
        out.sort();
        out
    }

    fn step(&self, step: &crate::config::Step) -> Invocation {
        let (program, args) = step
            .run
            .split_first()
            .map_or(("", &[][..]), |(p, a)| (p.as_str(), a));
        let mut inv = Invocation::new(program, args.iter().cloned()).in_dir(
            &step
                .dir
                .as_ref()
                .map_or_else(|| self.ops.root.clone(), |d| self.ops.root.join(d)),
        );
        inv.env.clone_from(&step.env);
        inv
    }

    async fn local(&self, inv: Invocation, what: &str) -> Result<Output, DeployError> {
        let out = self
            .runner
            .run(&inv)
            .await
            .map_err(|e| DeployError::Command {
                what: what.to_owned(),
                detail: e.to_string(),
            })?;
        check(out, what)
    }

    async fn remote(&self, script: &str, what: &str) -> Result<Output, DeployError> {
        let out = self.target.sh(script).await?;
        check(out, what)
    }
}

fn check(out: Output, what: &str) -> Result<Output, DeployError> {
    if out.ok() {
        Ok(out)
    } else {
        Err(DeployError::Command {
            what: what.to_owned(),
            detail: out.tail(),
        })
    }
}

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from, to).map(|_| ())
    }
}

/// File migrasi: SQL (sqlx, dbmate, …) dan PHP (Laravel `database/migrations/*.php`).
const MIGRATION_EXTENSIONS: [&str; 2] = [".sql", ".php"];

fn collect_migrations(dir: &Path, in_migrations: bool, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            collect_migrations(&path, name == "migrations", out);
        } else if in_migrations && MIGRATION_EXTENSIONS.iter().any(|ext| name.ends_with(ext)) {
            out.push(name);
        }
    }
}

#[cfg(test)]
mod tests;
