//! opskit-core: inti alat ops yang tidak tahu aplikasi apa yang dipantau. Semua kekhususan
//! project ada di `ops.toml` ([`config`]). Dipakai binary `opskit` (CLI, TUI, web).

pub mod config;
pub mod deploy;
pub mod logs;
pub mod metrics;
pub mod pg;
pub mod requests;
pub mod shell;
pub mod snapshot;
