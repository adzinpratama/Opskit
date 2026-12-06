//! Log aplikasi: membaca dari file/journald/docker/perintah (lokal atau lewat SSH), mengurai
//! baris `tracing` JSON, Monolog (Laravel) JSON atau teks, atau teks biasa, lalu menyaring per
//! level, modul, atau `request_id`.

use std::process::Stdio;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::config::LogSource;
use crate::deploy::SshTarget;
use crate::shell::Invocation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "trace" => Some(Self::Trace),
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            // `notice` dan tiga level teratas berasal dari Monolog/syslog.
            "notice" => Some(Self::Info),
            "warn" | "warning" => Some(Self::Warn),
            "error" | "critical" | "alert" | "emergency" => Some(Self::Error),
            _ => None,
        }
    }

    /// Level angka Monolog (`100` debug … `600` emergency).
    fn from_monolog(n: u64) -> Self {
        match n {
            0..=199 => Self::Debug,
            200..=299 => Self::Info,
            300..=399 => Self::Warn,
            _ => Self::Error,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "TRACE",
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    pub timestamp: Option<String>,
    pub level: Option<Level>,
    /// Modul asal (`target` tracing).
    pub target: Option<String>,
    pub message: String,
    pub request_id: Option<String>,
    /// Field lain sebagai `k=v`.
    pub fields: Vec<(String, String)>,
    pub raw: String,
}

/// Mengurai satu baris: JSON `tracing-subscriber` (`fields`, `span`, `spans`), JSON Monolog
/// (`level_name`, `channel`, `context`, `extra`), teks Monolog (`[waktu] kanal.LEVEL: pesan`),
/// selain itu teks dengan level yang dikenali dari kata pertama yang cocok.
pub fn parse_line(raw: &str) -> LogLine {
    let raw = strip_ansi(raw.trim_end());
    if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) {
        let fields = obj.get("fields").and_then(Value::as_object);
        let message = fields
            .and_then(|f| f.get("message"))
            .or_else(|| obj.get("message"))
            .map(display)
            .unwrap_or_default();
        let request_id = find_request_id(&Value::Object(obj.clone()));
        // tracing: `fields`; Monolog: `context` lalu `extra`.
        let extra = [
            fields,
            obj.get("context").and_then(Value::as_object),
            obj.get("extra").and_then(Value::as_object),
        ]
        .into_iter()
        .flatten()
        .flat_map(|f| f.iter())
        .filter(|(k, _)| k.as_str() != "message")
        .map(|(k, v)| (k.clone(), display(v)))
        .collect();
        let level = match obj.get("level") {
            Some(Value::String(s)) => Level::parse(s),
            Some(Value::Number(n)) => n.as_u64().map(Level::from_monolog),
            _ => None,
        }
        .or_else(|| {
            obj.get("level_name")
                .and_then(Value::as_str)
                .and_then(Level::parse)
        });
        let text = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| obj.get(*k).and_then(Value::as_str))
                .map(str::to_owned)
        };
        return LogLine {
            timestamp: text(&["timestamp", "datetime"]),
            level,
            target: text(&["target", "channel"]),
            message,
            request_id,
            fields: extra,
            raw,
        };
    }
    if let Some(line) = parse_monolog_text(&raw) {
        return line;
    }
    let level = raw.split_whitespace().take(4).find_map(Level::parse);
    let request_id = text_request_id(&raw);
    LogLine {
        timestamp: None,
        level,
        target: None,
        message: raw.clone(),
        request_id,
        fields: Vec::new(),
        raw,
    }
}

/// `request_id=abc` (tracing teks) atau `"request_id":"abc"` (konteks JSON di teks Monolog).
fn text_request_id(raw: &str) -> Option<String> {
    ["request_id=", "\"request_id\":\""]
        .iter()
        .find_map(|marker| raw.split(marker).nth(1))
        .map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
}

/// Format teks bawaan Laravel/Monolog: `[2026-12-06 10:00:00] local.ERROR: pesan {konteks} []`.
fn parse_monolog_text(raw: &str) -> Option<LogLine> {
    let rest = raw.strip_prefix('[')?;
    let (timestamp, rest) = rest.split_once("] ")?;
    let (head, message) = rest.split_once(": ")?;
    let (channel, level) = head.rsplit_once('.')?;
    if channel.is_empty() || channel.contains(' ') {
        return None;
    }
    let level = Level::parse(level)?;
    Some(LogLine {
        timestamp: Some(timestamp.to_owned()),
        level: Some(level),
        target: Some(channel.to_owned()),
        message: message
            .trim_end_matches(" [] []")
            .trim_end_matches(" []")
            .to_owned(),
        request_id: text_request_id(raw),
        fields: Vec::new(),
        raw: raw.to_owned(),
    })
}

/// Membuang kode warna ANSI (`ESC[…m`), mis. dari log development yang disalin `tee`.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // Lewati sampai huruf penutup urutan CSI.
            for n in chars.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `request_id` dari span mana pun (`span`, `spans[]`) atau field.
fn find_request_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(map) => map
            .get("request_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| map.values().find_map(find_request_id)),
        Value::Array(items) => items.iter().find_map(find_request_id),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub min_level: Option<Level>,
    pub request_id: Option<String>,
    /// Potongan nama modul (`target`) atau teks.
    pub contains: Option<String>,
}

impl Filter {
    pub fn matches(&self, line: &LogLine) -> bool {
        if let Some(min) = self.min_level
            && line.level.is_some_and(|l| l < min)
        {
            return false;
        }
        if let Some(id) = &self.request_id
            && line.request_id.as_deref() != Some(id.as_str())
            && !line.raw.contains(id.as_str())
        {
            return false;
        }
        if let Some(text) = &self.contains {
            let t = text.to_lowercase();
            let hay = line.raw.to_lowercase();
            if !hay.contains(&t) {
                return false;
            }
        }
        true
    }
}

/// Perintah pembaca log untuk satu sumber; lewat SSH bila `ssh_host` diberi.
pub fn command(source: &LogSource, follow: bool, lines: u32, ssh_host: Option<&str>) -> Invocation {
    let n = lines.to_string();
    let local = match source {
        LogSource::File { path } => {
            let mut args = vec!["-n".to_owned(), n];
            if follow {
                args.push("-F".into());
            }
            args.push(path.clone());
            Invocation::new("tail", args)
        }
        LogSource::Journald { unit } => {
            let mut args = vec![
                "-u".to_owned(),
                unit.clone(),
                "-o".into(),
                "cat".into(),
                "--no-pager".into(),
                "-n".into(),
                n,
            ];
            if follow {
                args.push("-f".into());
            }
            Invocation::new("journalctl", args)
        }
        LogSource::Docker { container } => {
            let mut args = vec!["logs".to_owned(), "--tail".into(), n];
            if follow {
                args.push("-f".into());
            }
            args.push(container.clone());
            Invocation::new("docker", args)
        }
        LogSource::Command { command } => {
            let (program, args) = command
                .split_first()
                .map_or(("true", &[][..]), |(p, a)| (p.as_str(), a));
            Invocation::new(program, args.iter().cloned())
        }
    };
    match ssh_host {
        Some(host) => SshTarget::invocation(host, &local.display()),
        None => local,
    }
}

/// Menjalankan pembaca log dan mengirim tiap baris (stdout dan stderr) yang lolos filter.
/// Selesai saat proses berakhir atau penerima ditutup.
pub async fn stream(
    inv: &Invocation,
    filter: Filter,
    tx: mpsc::Sender<LogLine>,
) -> std::io::Result<()> {
    let mut child = tokio::process::Command::new(&inv.program)
        .args(&inv.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().map(|s| BufReader::new(s).lines());
    let stderr = child.stderr.take().map(|s| BufReader::new(s).lines());
    let (Some(mut out), Some(mut err)) = (stdout, stderr) else {
        return Err(std::io::Error::other("pipe log tidak tersedia"));
    };
    let (mut out_open, mut err_open) = (true, true);
    while out_open || err_open {
        let next = tokio::select! {
            l = out.next_line(), if out_open => l.map(|o| o.ok_or(true)),
            l = err.next_line(), if err_open => l.map(|o| o.ok_or(false)),
        };
        match next? {
            Ok(raw) => {
                let line = parse_line(&raw);
                if filter.matches(&line) && tx.send(line).await.is_err() {
                    break;
                }
            }
            Err(true) => out_open = false,
            Err(false) => err_open = false,
        }
    }
    let _ = child.kill().await;
    Ok(())
}

/// Ringkasan satu request: baris-barisnya dan level tertinggi.
#[derive(Debug, Clone, Serialize)]
pub struct Trace {
    pub request_id: String,
    pub lines: Vec<LogLine>,
    pub worst: Option<Level>,
}

impl Trace {
    pub fn new(request_id: &str, lines: Vec<LogLine>) -> Self {
        Self {
            worst: lines.iter().filter_map(|l| l.level).max(),
            request_id: request_id.to_owned(),
            lines,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const JSON: &str = r#"{"timestamp":"2026-12-01T10:00:00Z","level":"WARN","fields":{"message":"perintah papan ditolak","code":"Invalid"},"target":"app::modules::learning::ask::run","span":{"request_id":"0193-abc","name":"request"},"spans":[{"request_id":"0193-abc","name":"request"}]}"#;

    #[test]
    fn parses_tracing_json() {
        let l = parse_line(JSON);
        assert_eq!(l.level, Some(Level::Warn));
        assert_eq!(l.message, "perintah papan ditolak");
        assert_eq!(l.request_id.as_deref(), Some("0193-abc"));
        assert_eq!(l.fields, vec![("code".to_owned(), "Invalid".to_owned())]);
    }

    #[test]
    fn strips_terminal_colors() {
        let l = parse_line(
            "\u{1b}[2m2026-12-01T10:00:00Z\u{1b}[0m \u{1b}[33m WARN\u{1b}[0m app: hati-hati",
        );
        assert_eq!(l.level, Some(Level::Warn));
        assert!(!l.raw.contains('\u{1b}'));
    }

    #[test]
    fn parses_compact_text_and_filters() {
        let l = parse_line("2026-12-01T10:00:00Z  INFO request{request_id=0193-def}: app: halo");
        assert_eq!(l.level, Some(Level::Info));
        assert_eq!(l.request_id.as_deref(), Some("0193-def"));
        let warn_only = Filter {
            min_level: Some(Level::Warn),
            ..Filter::default()
        };
        assert!(!warn_only.matches(&l));
        assert!(warn_only.matches(&parse_line(JSON)));
        let by_id = Filter {
            request_id: Some("0193-abc".into()),
            ..Filter::default()
        };
        assert!(by_id.matches(&parse_line(JSON)));
        assert!(!by_id.matches(&l));
    }

    #[test]
    fn parses_monolog_json() {
        let l = parse_line(
            r#"{"message":"kuota hampir habis","context":{"request_id":"9b1c-77","user_id":41},"level":300,"level_name":"WARNING","channel":"local","datetime":"2026-12-06T10:00:00.123456+07:00","extra":{}}"#,
        );
        assert_eq!(l.level, Some(Level::Warn));
        assert_eq!(l.message, "kuota hampir habis");
        assert_eq!(l.target.as_deref(), Some("local"));
        assert_eq!(
            l.timestamp.as_deref(),
            Some("2026-12-06T10:00:00.123456+07:00")
        );
        assert_eq!(l.request_id.as_deref(), Some("9b1c-77"));
        assert!(l.fields.contains(&("user_id".to_owned(), "41".to_owned())));
        let critical = parse_line(r#"{"message":"x","level_name":"CRITICAL","channel":"app"}"#);
        assert_eq!(critical.level, Some(Level::Error));
    }

    #[test]
    fn parses_monolog_text() {
        let l = parse_line(
            r#"[2026-12-06 10:00:00] production.ERROR: SQLSTATE[08006] koneksi gagal {"request_id":"a1b2-c3","exception":"[object] (PDOException(code: 7))"} []"#,
        );
        assert_eq!(l.level, Some(Level::Error));
        assert_eq!(l.target.as_deref(), Some("production"));
        assert_eq!(l.timestamp.as_deref(), Some("2026-12-06 10:00:00"));
        assert_eq!(l.request_id.as_deref(), Some("a1b2-c3"));
        assert!(l.message.starts_with("SQLSTATE[08006] koneksi gagal"));
        let notice = parse_line("[2026-12-06 10:00:01] local.NOTICE: jadwal dilewati");
        assert_eq!(notice.level, Some(Level::Info));
        assert_eq!(notice.message, "jadwal dilewati");
        // Bukan Monolog: tetap jatuh ke pengurai teks biasa.
        assert_eq!(parse_line("[worker 3] mulai").level, None);
    }

    #[test]
    fn commands_per_source_and_over_ssh() {
        let j = command(&LogSource::Journald { unit: "app".into() }, true, 50, None);
        assert_eq!(j.display(), "journalctl -u app -o cat --no-pager -n 50 -f");
        let remote = command(
            &LogSource::File {
                path: "/var/log/a b.log".into(),
            },
            false,
            10,
            Some("prod"),
        );
        assert_eq!(remote.program, "ssh");
        assert!(remote.args.last().unwrap().contains("tail -n 10"));
    }
}
