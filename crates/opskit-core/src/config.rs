//! `ops.toml`: semua yang membuat opskit "khusus" satu project (alamat, nama metrik, panel,
//! target deploy). Kode opskit sendiri tidak tahu aplikasi apa yang dipantau.
//!
//! Aturan: field tak dikenal dan nilai enum tak dikenal ditolak (salah ketik ketahuan saat
//! dimuat, bukan diam-diam diabaikan). Secret tidak pernah ditulis di file ini; yang ditulis
//! hanya **nama** variabel env-nya.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Nama file konfigurasi yang dicari dari direktori kerja ke atas.
pub const FILE_NAME: &str = "ops.toml";
const DEFAULT_SLOW_QUERY_MS: f64 = 100.0;
const DEFAULT_KEEP_RELEASES: usize = 5;
const DEFAULT_VERIFY_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{FILE_NAME} tidak ditemukan dari {0} ke atas (atau beri --config)")]
    NotFound(PathBuf),
    #[error("tidak bisa membaca {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} tidak valid: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("{0}")]
    Invalid(String),
    #[error("target `{0}` tidak ada di {FILE_NAME}")]
    UnknownTarget(String),
    #[error("variabel env {0} kosong (juga tidak ada di env_file)")]
    MissingEnv(String),
}

/// Konfigurasi yang sudah dimuat dan divalidasi, beserta direktori project (lokasi `ops.toml`).
#[derive(Debug, Clone)]
pub struct Ops {
    pub root: PathBuf,
    pub file: OpsFile,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpsFile {
    pub project: Project,
    pub app: AppConfig,
    #[serde(default)]
    pub http: HttpMetricNames,
    pub database: Option<DatabaseConfig>,
    pub logs: Option<LogSource>,
    #[serde(default)]
    pub panels: Vec<Panel>,
    pub deploy: Option<DeployConfig>,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
}

/// Alamat aplikasi yang dipantau (lingkungan default; target bisa menimpanya lewat `monitor`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub base_url: String,
    /// Jalur liveness, mis. `/health`.
    pub health: String,
    /// Jalur kesiapan (cek DB); opsional.
    pub ready: Option<String>,
    /// URL lengkap endpoint metrik; tanpa ini panel dan statistik HTTP kosong.
    pub metrics_url: Option<String>,
    /// URL catatan request (`opskit-axum`, `GET /requests`). Default: `metrics_url` dengan
    /// `/metrics` diganti `/requests`.
    pub requests_url: Option<String>,
}

/// Nama metrik HTTP standar yang dibaca untuk statistik per rute.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HttpMetricNames {
    /// Counter dengan label rute dan status.
    pub requests: String,
    /// Histogram lama request (detik) dengan label yang sama.
    pub duration: String,
    pub route_label: String,
    pub status_label: String,
    pub method_label: String,
}

impl Default for HttpMetricNames {
    fn default() -> Self {
        Self {
            requests: "http_requests_total".into(),
            duration: "http_request_duration_seconds".into(),
            route_label: "route".into(),
            status_label: "status".into(),
            method_label: "method".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseConfig {
    /// Nama variabel env berisi URL PostgreSQL (bukan URL-nya).
    pub url_env: String,
    /// File dotenv tempat `url_env` dicari jika tidak ada di env proses (relatif ke project).
    pub env_file: Option<PathBuf>,
    /// Schema milik aplikasi; laporan tabel/indeks dibatasi ke sini. Kosong = semua non-sistem.
    #[serde(default)]
    pub schemas: Vec<String>,
    /// Query dengan rata-rata di atas ini ditandai lambat.
    #[serde(default = "default_slow_query_ms")]
    pub slow_query_ms: f64,
}

fn default_slow_query_ms() -> f64 {
    DEFAULT_SLOW_QUERY_MS
}

/// Asal log aplikasi. Pada target `ssh`, perintahnya dijalankan di server.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum LogSource {
    File { path: String },
    Journald { unit: String },
    Docker { container: String },
    Command { command: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelGroup {
    /// Tab ringkas.
    Overview,
    /// Tab antrean & cache.
    Queues,
    /// Tab kualitas (mis. keluaran AI ditolak/diperbaiki).
    Quality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    /// Nilai sekarang (jumlah semua deret yang cocok).
    Gauge,
    /// Counter: total, dan laju per menit saat dua scrape tersedia.
    Counter,
    /// Kuantil histogram (`q`), dari jendela antar-scrape bila ada.
    Quantile,
    /// Bagian deret yang cocok `where` dari semua deret metrik, dalam persen.
    Ratio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    None,
    Seconds,
    Percent,
    Bytes,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub title: String,
    pub group: PanelGroup,
    pub metric: String,
    pub kind: PanelKind,
    /// Kuantil untuk `quantile` (0 < q < 1).
    pub q: Option<f64>,
    /// Pecah per label ini (satu baris per nilai).
    pub by: Option<String>,
    /// Saring deret: semua label harus sama. Untuk `ratio`: pembilang.
    #[serde(default, rename = "where")]
    pub filter: BTreeMap<String, String>,
    #[serde(default = "default_unit")]
    pub unit: Unit,
    /// Ambang peringatan; di atas ini panel ditandai.
    pub warn_above: Option<f64>,
    /// Ambang peringatan bawah (mis. hit ratio).
    pub warn_below: Option<f64>,
}

fn default_unit() -> Unit {
    Unit::None
}

/// Satu perintah tanpa shell: program + argumen, opsional direktori kerja relatif project.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub run: Vec<String>,
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Relatif project.
    pub from: PathBuf,
    /// Relatif direktori rilis.
    pub to: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployConfig {
    /// Dijalankan sebelum build (mis. tes). Gagal = deploy batal.
    #[serde(default)]
    pub preflight: Vec<Step>,
    #[serde(default)]
    pub build: Vec<Step>,
    pub artifacts: Vec<Artifact>,
    /// Direktori (relatif project) yang dipindai untuk file migrasi `.sql`/`.php` di folder
    /// bernama `migrations`, atau folder `migrations` itu sendiri (Laravel:
    /// `database/migrations`). Migrasi baru diperingatkan karena rollback tidak membatalkannya.
    pub migrations: Option<PathBuf>,
    /// File/direktori di `<root>/shared/` yang ditautkan ke setiap rilis (mis. `.env`).
    #[serde(default)]
    pub shared: Vec<String>,
    #[serde(default = "default_keep_releases")]
    pub keep_releases: usize,
    /// Izinkan deploy dengan perubahan yang belum di-commit.
    #[serde(default)]
    pub allow_dirty: bool,
}

fn default_keep_releases() -> usize {
    DEFAULT_KEEP_RELEASES
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// Direktori di mesin ini (staging lokal, uji alur deploy).
    Local,
    /// Server lewat `ssh`/`scp` sistem (memakai `~/.ssh/config`).
    Ssh,
}

/// Penimpaan alamat pemantauan untuk satu target (mis. lewat SSH tunnel).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorOverride {
    pub base_url: Option<String>,
    pub metrics_url: Option<String>,
    pub requests_url: Option<String>,
    pub database_url_env: Option<String>,
    pub logs: Option<LogSource>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetConfig {
    pub kind: TargetKind,
    /// Host atau alias `~/.ssh/config` (wajib untuk `ssh`).
    pub host: Option<String>,
    /// Direktori absolut berisi `releases/`, `shared/`, dan symlink `current`.
    pub root: String,
    /// Perintah shell di target untuk memuat rilis baru (mis. `sudo systemctl restart app`
    /// atau `docker compose up -d`), dijalankan dari `<root>/current`.
    pub restart: String,
    /// URL yang harus 2xx setelah restart (dicek dari target itu sendiri dengan curl).
    pub health_url: String,
    #[serde(default = "default_verify_timeout")]
    pub verify_timeout_secs: u64,
    #[serde(default)]
    pub monitor: MonitorOverride,
}

fn default_verify_timeout() -> u64 {
    DEFAULT_VERIFY_TIMEOUT_SECS
}

/// URL database dari env. `Debug`/`Display` tidak pernah menampilkan isinya.
#[derive(Clone)]
pub struct DatabaseUrl(String);

impl DatabaseUrl {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DatabaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DatabaseUrl(***)")
    }
}

/// Alamat pemantauan yang berlaku setelah penimpaan target.
#[derive(Debug, Clone)]
pub struct Monitor {
    pub base_url: String,
    pub health: String,
    pub ready: Option<String>,
    pub metrics_url: Option<String>,
    pub requests_url: Option<String>,
    pub database_url_env: Option<String>,
    pub logs: Option<LogSource>,
    /// Target SSH tempat perintah log dijalankan.
    pub ssh_host: Option<String>,
}

impl Ops {
    /// Ambang query lambat (`[database].slow_query_ms`, bawaan 100 ms).
    pub fn slow_query_ms(&self) -> f64 {
        self.file
            .database
            .as_ref()
            .map_or(DEFAULT_SLOW_QUERY_MS, |d| d.slow_query_ms)
    }

    /// Memuat `path`, atau mencari `ops.toml` dari `start` ke atas.
    pub fn load(path: Option<&Path>, start: &Path) -> Result<Self, ConfigError> {
        let path = match path {
            Some(p) => p.to_path_buf(),
            None => find(start).ok_or_else(|| ConfigError::NotFound(start.to_path_buf()))?,
        };
        let text = std::fs::read_to_string(&path).map_err(|source| ConfigError::Read {
            path: path.clone(),
            source,
        })?;
        let root = path
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        Self::parse(&text, &path, root)
    }

    pub fn parse(text: &str, path: &Path, root: PathBuf) -> Result<Self, ConfigError> {
        let file: OpsFile = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source: Box::new(source),
        })?;
        file.validate()?;
        Ok(Self { root, file })
    }

    pub fn target(&self, name: &str) -> Result<&TargetConfig, ConfigError> {
        self.file
            .targets
            .get(name)
            .ok_or_else(|| ConfigError::UnknownTarget(name.to_owned()))
    }

    /// Alamat pemantauan: default `[app]`, ditimpa `targets.<name>.monitor` bila diberi.
    pub fn monitor(&self, target: Option<&str>) -> Result<Monitor, ConfigError> {
        let app = &self.file.app;
        let mut m = Monitor {
            base_url: app.base_url.clone(),
            health: app.health.clone(),
            ready: app.ready.clone(),
            metrics_url: app.metrics_url.clone(),
            requests_url: app.requests_url.clone(),
            database_url_env: self.file.database.as_ref().map(|d| d.url_env.clone()),
            logs: self.file.logs.clone(),
            ssh_host: None,
        };
        if let Some(name) = target {
            let t = self.target(name)?;
            let o = &t.monitor;
            if let Some(v) = &o.base_url {
                m.base_url.clone_from(v);
            }
            if o.metrics_url.is_some() {
                m.metrics_url.clone_from(&o.metrics_url);
            }
            if o.requests_url.is_some() {
                m.requests_url.clone_from(&o.requests_url);
            }
            if o.database_url_env.is_some() {
                m.database_url_env.clone_from(&o.database_url_env);
            }
            if o.logs.is_some() {
                m.logs.clone_from(&o.logs);
            }
            if t.kind == TargetKind::Ssh {
                m.ssh_host.clone_from(&t.host);
            }
        }
        if m.requests_url.is_none() {
            m.requests_url = m
                .metrics_url
                .as_deref()
                .and_then(|u| u.strip_suffix("/metrics"))
                .map(|base| format!("{base}/requests"));
        }
        Ok(m)
    }

    /// URL database dari env proses, atau dari `database.env_file`.
    pub fn database_url(&self, env_name: &str) -> Result<DatabaseUrl, ConfigError> {
        if let Some(v) = std::env::var(env_name)
            .ok()
            .filter(|v| !v.trim().is_empty())
        {
            return Ok(DatabaseUrl(v));
        }
        let file = self
            .file
            .database
            .as_ref()
            .and_then(|d| d.env_file.as_ref())
            .map(|f| self.root.join(f));
        file.and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| dotenv_value(&text, env_name))
            .map(DatabaseUrl)
            .ok_or_else(|| ConfigError::MissingEnv(env_name.to_owned()))
    }
}

impl OpsFile {
    fn validate(&self) -> Result<(), ConfigError> {
        let bad = |msg: String| Err(ConfigError::Invalid(msg));
        if self.project.name.trim().is_empty() {
            return bad("project.name kosong".into());
        }
        if !self.app.health.starts_with('/') {
            return bad("app.health harus diawali '/'".into());
        }
        for p in &self.panels {
            match (p.kind, p.q) {
                (PanelKind::Quantile, Some(q)) if q > 0.0 && q < 1.0 => {}
                (PanelKind::Quantile, _) => {
                    return bad(format!("panel `{}`: quantile butuh 0 < q < 1", p.title));
                }
                (_, Some(_)) => return bad(format!("panel `{}`: q hanya untuk quantile", p.title)),
                _ => {}
            }
            if p.kind == PanelKind::Ratio && p.filter.is_empty() {
                return bad(format!("panel `{}`: ratio butuh `where`", p.title));
            }
        }
        for (name, t) in &self.targets {
            if !t.root.starts_with('/') {
                return bad(format!("targets.{name}.root harus path absolut"));
            }
            // Root dipakai mentah di skrip shell target: batasi ke karakter aman.
            if !t
                .root
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
            {
                return bad(format!(
                    "targets.{name}.root hanya boleh huruf, angka, / _ . -"
                ));
            }
            if t.kind == TargetKind::Ssh && t.host.as_deref().is_none_or(str::is_empty) {
                return bad(format!("targets.{name}: kind = \"ssh\" butuh host"));
            }
            if t.restart.trim().is_empty() {
                return bad(format!("targets.{name}.restart kosong"));
            }
        }
        if let Some(d) = &self.deploy {
            if d.artifacts.is_empty() {
                return bad("deploy.artifacts kosong".into());
            }
            if d.keep_releases < 2 {
                return bad(
                    "deploy.keep_releases minimal 2 (rilis sebelumnya untuk rollback)".into(),
                );
            }
            for s in d.preflight.iter().chain(&d.build) {
                if s.run.is_empty() {
                    return bad("langkah deploy dengan `run` kosong".into());
                }
            }
            for a in &d.artifacts {
                if a.to.is_absolute() || a.to.components().any(|c| c.as_os_str() == "..") {
                    return bad(format!(
                        "artifact `{}`: `to` harus relatif di dalam rilis",
                        a.to.display()
                    ));
                }
            }
        }
        Ok(())
    }
}

fn find(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .map(|d| d.join(FILE_NAME))
        .find(|p| p.is_file())
}

/// Nilai `KEY` dari teks dotenv sederhana (`KEY=VALUE`, komentar `#`, kutip opsional).
fn dotenv_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (k, v) = line.split_once('=')?;
        if k.trim() != key {
            return None;
        }
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(v);
        (!v.is_empty()).then(|| v.to_owned())
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const MINIMAL: &str = r#"
[project]
name = "demo"
[app]
base_url = "http://127.0.0.1:3000"
health = "/health"
"#;

    fn parse(text: &str) -> Result<Ops, ConfigError> {
        Ops::parse(text, Path::new("ops.toml"), PathBuf::from("."))
    }

    #[test]
    fn minimal_config_loads_with_defaults() {
        let ops = parse(MINIMAL).unwrap();
        assert_eq!(ops.file.http.requests, "http_requests_total");
        assert!(ops.file.panels.is_empty());
    }

    #[test]
    fn unknown_fields_and_values_fail_loudly() {
        let typo = format!("{MINIMAL}metrics = \"x\"\n");
        assert!(matches!(parse(&typo), Err(ConfigError::Parse { .. })));
        let bad_kind = format!(
            "{MINIMAL}[[panels]]\ntitle=\"a\"\ngroup=\"overview\"\nmetric=\"m\"\nkind=\"avg\"\n"
        );
        assert!(matches!(parse(&bad_kind), Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn panels_and_targets_are_validated() {
        let no_q = format!(
            "{MINIMAL}[[panels]]\ntitle=\"p95\"\ngroup=\"overview\"\nmetric=\"m\"\nkind=\"quantile\"\n"
        );
        assert!(matches!(parse(&no_q), Err(ConfigError::Invalid(_))));
        let ssh_without_host = format!(
            "{MINIMAL}[targets.vps]\nkind=\"ssh\"\nroot=\"/opt/x\"\nrestart=\"true\"\nhealth_url=\"http://x\"\n"
        );
        assert!(matches!(
            parse(&ssh_without_host),
            Err(ConfigError::Invalid(_))
        ));
    }

    #[test]
    fn target_monitor_overrides_defaults() {
        let text = format!(
            "{MINIMAL}[database]\nurl_env=\"DATABASE_URL\"\n[targets.vps]\nkind=\"ssh\"\nhost=\"prod\"\nroot=\"/opt/x\"\nrestart=\"true\"\nhealth_url=\"http://x\"\n[targets.vps.monitor]\nmetrics_url=\"http://127.0.0.1:19464/metrics\"\ndatabase_url_env=\"PROD_DATABASE_URL\"\n"
        );
        let ops = parse(&text).unwrap();
        let local = ops.monitor(None).unwrap();
        assert_eq!(local.database_url_env.as_deref(), Some("DATABASE_URL"));
        let vps = ops.monitor(Some("vps")).unwrap();
        assert_eq!(vps.database_url_env.as_deref(), Some("PROD_DATABASE_URL"));
        assert_eq!(
            vps.requests_url.as_deref(),
            Some("http://127.0.0.1:19464/requests"),
            "diturunkan dari metrics_url"
        );
        assert_eq!(vps.ssh_host.as_deref(), Some("prod"));
        assert!(matches!(
            ops.monitor(Some("nope")),
            Err(ConfigError::UnknownTarget(_))
        ));
    }

    #[test]
    fn dotenv_values_and_secret_never_printed() {
        let text = "# c\nexport A=1\nDATABASE_URL=\"postgres://u:rahasia@h/db\"\n";
        assert_eq!(dotenv_value(text, "A").as_deref(), Some("1"));
        let url = DatabaseUrl(dotenv_value(text, "DATABASE_URL").unwrap());
        assert_eq!(url.expose(), "postgres://u:rahasia@h/db");
        assert!(!format!("{url:?}").contains("rahasia"));
    }
}
