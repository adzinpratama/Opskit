//! Error binary: satu enum yang membungkus error inti, dicetak sekali di `main`.

use opskit_core::config::ConfigError;
use opskit_core::deploy::DeployError;
use opskit_core::metrics::MetricsError;
use opskit_core::pg::PgError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Pg(#[from] PgError),
    #[error(transparent)]
    Deploy(#[from] DeployError),
    #[error(transparent)]
    Metrics(#[from] MetricsError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Usage(String),
    /// Pemeriksaan selesai tetapi menemukan masalah (kode keluar 1, pesan sudah dicetak).
    #[error("ditemukan masalah")]
    Unhealthy,
}

pub type AppResult<T = ()> = Result<T, AppError>;
