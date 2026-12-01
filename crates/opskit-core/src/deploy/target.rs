//! Tempat rilis dijalankan. Semua operasi di target hanyalah skrip `sh` dan unggah file, jadi
//! pipeline yang sama berlaku untuk direktori lokal dan server SSH.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;

use crate::config::{TargetConfig, TargetKind};
use crate::shell::{Invocation, Output, Runner, quote};

#[async_trait]
pub trait Target: Send + Sync {
    /// Menjalankan skrip `sh` di target.
    async fn sh(&self, script: &str) -> std::io::Result<Output>;
    /// Menyalin file lokal ke path di target.
    async fn upload(&self, local: &Path, remote: &str) -> std::io::Result<Output>;
}

/// Direktori di mesin ini.
pub struct LocalTarget {
    runner: Arc<dyn Runner>,
}

#[async_trait]
impl Target for LocalTarget {
    async fn sh(&self, script: &str) -> std::io::Result<Output> {
        self.runner
            .run(&Invocation::new("sh", ["-c", script]))
            .await
    }

    async fn upload(&self, local: &Path, remote: &str) -> std::io::Result<Output> {
        self.runner
            .run(&Invocation::new(
                "cp",
                [local.to_string_lossy().as_ref(), remote],
            ))
            .await
    }
}

/// Server lewat `ssh`/`scp` sistem: memakai `~/.ssh/config`, agent, dan known_hosts pengguna.
/// `BatchMode` agar tidak pernah menunggu input kata sandi di tengah deploy.
pub struct SshTarget {
    host: String,
    runner: Arc<dyn Runner>,
}

impl SshTarget {
    /// Perintah `ssh` untuk satu skrip (juga dipakai untuk mengikuti log di server).
    pub fn invocation(host: &str, script: &str) -> Invocation {
        Invocation::new(
            "ssh",
            [
                "-o".to_owned(),
                "BatchMode=yes".to_owned(),
                host.to_owned(),
                "--".to_owned(),
                format!("sh -c {}", quote(script)),
            ],
        )
    }
}

#[async_trait]
impl Target for SshTarget {
    async fn sh(&self, script: &str) -> std::io::Result<Output> {
        self.runner.run(&Self::invocation(&self.host, script)).await
    }

    async fn upload(&self, local: &Path, remote: &str) -> std::io::Result<Output> {
        self.runner
            .run(&Invocation::new(
                "scp",
                [
                    "-q".to_owned(),
                    "-o".to_owned(),
                    "BatchMode=yes".to_owned(),
                    local.to_string_lossy().into_owned(),
                    format!("{}:{remote}", self.host),
                ],
            ))
            .await
    }
}

pub fn target_for(cfg: &TargetConfig, runner: Arc<dyn Runner>) -> Box<dyn Target> {
    match (cfg.kind, &cfg.host) {
        (TargetKind::Ssh, Some(host)) => Box::new(SshTarget {
            host: host.clone(),
            runner,
        }),
        // Validasi config menjamin `ssh` selalu punya host.
        _ => Box::new(LocalTarget { runner }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_script_is_one_quoted_remote_argument() {
        let inv = SshTarget::invocation("prod", "cd /opt/x && echo 'hi'");
        assert_eq!(inv.program, "ssh");
        assert_eq!(
            inv.args.last().map(String::as_str),
            Some(r"sh -c 'cd /opt/x && echo '\''hi'\'''")
        );
    }
}
