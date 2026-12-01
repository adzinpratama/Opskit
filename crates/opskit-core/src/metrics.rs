//! Metrik dari endpoint Prometheus/OpenMetrics: parser teks, kuantil histogram, dan evaluasi
//! panel `ops.toml`. Nilai "jendela" (laju, kuantil terbaru) dihitung dari selisih dua scrape,
//! sehingga tidak perlu server Prometheus.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use thiserror::Error;

use crate::config::{Panel, PanelKind, Unit};

/// Batas waktu satu scrape.
pub const SCRAPE_TIMEOUT: Duration = Duration::from_secs(5);
const SUFFIXES: [&str; 5] = ["_total", "_bucket", "_count", "_sum", "_created"];

#[derive(Debug, Error)]
pub enum MetricsError {
    #[error("metrik tidak bisa diambil dari {url}: {reason}")]
    Fetch { url: String, reason: String },
    #[error("baris metrik {line} tidak valid: {reason}")]
    Parse { line: usize, reason: &'static str },
}

pub type Labels = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sample {
    /// Nama lengkap baris (mis. `x_bucket`).
    pub name: String,
    pub labels: Labels,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricType {
    Counter,
    Gauge,
    Histogram,
    Summary,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Family {
    pub name: String,
    pub kind: MetricType,
    pub help: String,
    pub samples: Vec<Sample>,
}

/// Satu hasil scrape: family per nama dasar (tanpa `_total`/`_bucket`/…).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Scrape {
    pub families: BTreeMap<String, Family>,
}

impl Scrape {
    /// Family untuk nama dasar atau nama sampel (`x_total` → `x`).
    pub fn family(&self, name: &str) -> Option<&Family> {
        self.families.get(name).or_else(|| {
            SUFFIXES
                .iter()
                .find_map(|s| name.strip_suffix(s))
                .and_then(|base| self.families.get(base))
        })
    }

    /// Sampel bernama tepat `name` (mis. `x_total`), atau sampel nilai family `name`.
    pub fn samples<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sample> + 'a {
        let family = self.family(name);
        let wanted = family.map_or(name.to_owned(), |f| match f.kind {
            MetricType::Counter if !name.ends_with("_total") => format!("{}_total", f.name),
            _ => name.to_owned(),
        });
        family
            .into_iter()
            .flat_map(|f| f.samples.iter())
            .filter(move |s| s.name == wanted)
    }
}

/// Mengambil dan mem-parse satu endpoint metrik.
pub async fn scrape(client: &reqwest::Client, url: &str) -> Result<Scrape, MetricsError> {
    let fail = |reason: String| MetricsError::Fetch {
        url: url.to_owned(),
        reason,
    };
    let resp = client
        .get(url)
        .timeout(SCRAPE_TIMEOUT)
        .send()
        .await
        .map_err(|e| fail(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(fail(format!("status {}", resp.status())));
    }
    let text = resp.text().await.map_err(|e| fail(e.to_string()))?;
    parse(&text)
}

/// Parser format teks Prometheus 0.0.4 dan OpenMetrics 1.0 (tanpa exemplar).
pub fn parse(text: &str) -> Result<Scrape, MetricsError> {
    let mut scrape = Scrape::default();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let err = |reason| MetricsError::Parse {
            line: i + 1,
            reason,
        };
        if line.is_empty() || line == "# EOF" {
            continue;
        }
        if let Some(meta) = line.strip_prefix('#') {
            let mut parts = meta.trim_start().splitn(3, ' ');
            let (Some(keyword), Some(name)) = (parts.next(), parts.next()) else {
                continue;
            };
            let rest = parts.next().unwrap_or("").trim();
            let family = family_entry(&mut scrape, name);
            match keyword {
                "TYPE" => family.kind = metric_type(rest),
                "HELP" => rest.clone_into(&mut family.help),
                _ => {}
            }
            continue;
        }
        let sample = parse_sample(line).map_err(err)?;
        let base = base_name(&scrape, &sample.name);
        family_entry(&mut scrape, &base).samples.push(sample);
    }
    Ok(scrape)
}

fn family_entry<'a>(scrape: &'a mut Scrape, name: &str) -> &'a mut Family {
    scrape
        .families
        .entry(name.to_owned())
        .or_insert_with(|| Family {
            name: name.to_owned(),
            kind: MetricType::Unknown,
            help: String::new(),
            samples: Vec::new(),
        })
}

fn metric_type(s: &str) -> MetricType {
    match s {
        "counter" => MetricType::Counter,
        "gauge" => MetricType::Gauge,
        "histogram" => MetricType::Histogram,
        "summary" => MetricType::Summary,
        _ => MetricType::Unknown,
    }
}

/// Nama family untuk sampel: nama itu sendiri jika sudah dideklarasikan, atau tanpa akhiran.
fn base_name(scrape: &Scrape, sample: &str) -> String {
    if scrape.families.contains_key(sample) {
        return sample.to_owned();
    }
    SUFFIXES
        .iter()
        .find_map(|s| sample.strip_suffix(s))
        .filter(|b| scrape.families.contains_key(*b))
        .unwrap_or(sample)
        .to_owned()
}

fn parse_sample(line: &str) -> Result<Sample, &'static str> {
    let name_end = line
        .find(|c: char| c == '{' || c.is_whitespace())
        .ok_or("tanpa nilai")?;
    let name = &line[..name_end];
    if name.is_empty() {
        return Err("nama kosong");
    }
    let mut rest = &line[name_end..];
    let mut labels = Labels::new();
    if let Some(body) = rest.strip_prefix('{') {
        let (parsed, after) = parse_labels(body)?;
        labels = parsed;
        rest = after;
    }
    // Nilai, lalu timestamp/exemplar opsional yang diabaikan.
    let value = rest
        .split_whitespace()
        .next()
        .ok_or("tanpa nilai")
        .and_then(parse_value)?;
    Ok(Sample {
        name: name.to_owned(),
        labels,
        value,
    })
}

/// Label sampai `}`; mengembalikan sisa baris setelahnya.
fn parse_labels(body: &str) -> Result<(Labels, &str), &'static str> {
    let mut labels = Labels::new();
    let mut chars = body.char_indices().peekable();
    loop {
        while chars
            .next_if(|(_, c)| *c == ',' || c.is_whitespace())
            .is_some()
        {}
        match chars.peek() {
            Some((i, '}')) => return Ok((labels, &body[i + 1..])),
            None => return Err("label tidak ditutup"),
            _ => {}
        }
        let mut key = String::new();
        for (_, c) in chars.by_ref() {
            if c == '=' {
                break;
            }
            key.push(c);
        }
        if chars.next().map(|(_, c)| c) != Some('"') {
            return Err("nilai label tanpa kutip");
        }
        let mut value = String::new();
        loop {
            match chars.next() {
                Some((_, '\\')) => match chars.next() {
                    Some((_, 'n')) => value.push('\n'),
                    Some((_, c)) => value.push(c),
                    None => return Err("escape terpotong"),
                },
                Some((_, '"')) => break,
                Some((_, c)) => value.push(c),
                None => return Err("nilai label tidak ditutup"),
            }
        }
        labels.insert(key.trim().to_owned(), value);
    }
}

fn parse_value(s: &str) -> Result<f64, &'static str> {
    match s {
        "+Inf" | "Inf" => Ok(f64::INFINITY),
        "-Inf" => Ok(f64::NEG_INFINITY),
        "NaN" => Ok(f64::NAN),
        _ => s.parse().map_err(|_| "nilai bukan angka"),
    }
}

/// Bucket kumulatif satu histogram: `(batas atas, jumlah)`, urut naik, diakhiri `+Inf`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Buckets(pub Vec<(f64, f64)>);

impl Buckets {
    pub fn count(&self) -> f64 {
        self.0.last().map_or(0.0, |(_, c)| *c)
    }

    /// Selisih terhadap scrape sebelumnya (jendela). Counter yang ter-reset (proses restart)
    /// dianggap mulai dari nol.
    pub fn since(&self, prev: &Self) -> Self {
        if self.0.len() != prev.0.len() || self.count() < prev.count() {
            return self.clone();
        }
        Self(
            self.0
                .iter()
                .zip(&prev.0)
                .map(|((le, c), (_, p))| (*le, (c - p).max(0.0)))
                .collect(),
        )
    }

    /// Kuantil dengan interpolasi linear di dalam bucket (seperti `histogram_quantile`).
    /// `None` jika histogram kosong.
    pub fn quantile(&self, q: f64) -> Option<f64> {
        let total = self.count();
        if total <= 0.0 {
            return None;
        }
        let rank = q * total;
        let mut lower_bound = 0.0;
        let mut lower_count = 0.0;
        for (le, count) in &self.0 {
            if *count >= rank {
                if le.is_infinite() {
                    // Di atas bucket terbesar: batas bawah adalah perkiraan terbaik.
                    return Some(lower_bound);
                }
                let in_bucket = count - lower_count;
                if in_bucket <= 0.0 {
                    return Some(*le);
                }
                return Some(lower_bound + (le - lower_bound) * (rank - lower_count) / in_bucket);
            }
            lower_bound = *le;
            lower_count = *count;
        }
        Some(lower_bound)
    }
}

fn matches(labels: &Labels, filter: &BTreeMap<String, String>) -> bool {
    filter.iter().all(|(k, v)| labels.get(k) == Some(v))
}

/// Kunci kelompok: nilai label `by` digabung spasi (kosong = satu kelompok).
fn group_key(labels: &Labels, by: &[&str]) -> String {
    by.iter()
        .map(|b| labels.get(*b).map_or("", String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Histogram per kelompok label `by` (tanpa `by`: satu histogram gabungan dengan kunci kosong).
pub fn histograms(
    scrape: &Scrape,
    metric: &str,
    by: &[&str],
    filter: &BTreeMap<String, String>,
) -> BTreeMap<String, Buckets> {
    let mut acc: BTreeMap<String, BTreeMap<OrderedLe, f64>> = BTreeMap::new();
    let bucket_name = format!("{}_bucket", metric.trim_end_matches("_bucket"));
    for s in scrape
        .samples(&bucket_name)
        .filter(|s| matches(&s.labels, filter))
    {
        let Some(le) = s.labels.get("le").and_then(|v| parse_value(v).ok()) else {
            continue;
        };
        let key = group_key(&s.labels, by);
        *acc.entry(key)
            .or_default()
            .entry(OrderedLe(le))
            .or_default() += s.value;
    }
    acc.into_iter()
        .map(|(k, b)| (k, Buckets(b.into_iter().map(|(le, c)| (le.0, c)).collect())))
        .collect()
}

/// `f64` sebagai kunci urut (batas bucket tidak pernah NaN).
#[derive(Debug, Clone, Copy, PartialEq)]
struct OrderedLe(f64);
impl Eq for OrderedLe {}
impl PartialOrd for OrderedLe {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for OrderedLe {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Jumlah nilai sampel per kelompok label `by`.
pub fn sums(
    scrape: &Scrape,
    metric: &str,
    by: &[&str],
    filter: &BTreeMap<String, String>,
) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for s in scrape
        .samples(metric)
        .filter(|s| matches(&s.labels, filter))
    {
        *out.entry(group_key(&s.labels, by)).or_default() += s.value;
    }
    out
}

/// Dua scrape berurutan dan jarak waktunya; tanpa `prev` hanya nilai kumulatif.
#[derive(Debug, Clone, Copy)]
pub struct Window<'a> {
    pub now: &'a Scrape,
    pub prev: Option<(&'a Scrape, Duration)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PanelRow {
    /// Nilai label `by`, kosong untuk panel tanpa pemecahan.
    pub key: String,
    pub value: Option<f64>,
    /// Laju per menit (counter, saat ada scrape sebelumnya).
    pub per_minute: Option<f64>,
    pub warn: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PanelResult {
    pub title: String,
    pub unit: Unit,
    pub rows: Vec<PanelRow>,
}

/// Menghitung satu panel dari jendela scrape.
pub fn eval_panel(panel: &Panel, w: Window<'_>) -> PanelResult {
    let by: Vec<&str> = panel.by.as_deref().into_iter().collect();
    let by = by.as_slice();
    let rows = match panel.kind {
        PanelKind::Gauge => sums(w.now, &panel.metric, by, &panel.filter)
            .into_iter()
            .map(|(key, v)| row(panel, key, Some(v), None))
            .collect(),
        PanelKind::Counter => {
            let prev = w
                .prev
                .map(|(p, dt)| (sums(p, &panel.metric, by, &panel.filter), dt));
            sums(w.now, &panel.metric, by, &panel.filter)
                .into_iter()
                .map(|(key, total)| {
                    let rate = prev.as_ref().map(|(p, dt)| {
                        let before = p.get(&key).copied().unwrap_or(0.0);
                        let delta = if total >= before {
                            total - before
                        } else {
                            total
                        };
                        delta * 60.0 / dt.as_secs_f64().max(f64::EPSILON)
                    });
                    row(panel, key, Some(total), rate)
                })
                .collect()
        }
        PanelKind::Quantile => {
            let q = panel.q.unwrap_or(0.5);
            let prev = w
                .prev
                .map(|(p, _)| histograms(p, &panel.metric, by, &panel.filter));
            histograms(w.now, &panel.metric, by, &panel.filter)
                .into_iter()
                .map(|(key, b)| {
                    let window = prev
                        .as_ref()
                        .and_then(|p| p.get(&key))
                        .map(|p| b.since(p))
                        .filter(|d| d.count() > 0.0)
                        .unwrap_or(b);
                    row(panel, key, window.quantile(q), None)
                })
                .collect()
        }
        PanelKind::Ratio => {
            let none = BTreeMap::new();
            let part = sums(w.now, &panel.metric, by, &panel.filter);
            sums(w.now, &panel.metric, by, &none)
                .into_iter()
                .map(|(key, all)| {
                    let share = part.get(&key).copied().unwrap_or(0.0);
                    let pct = (all > 0.0).then(|| share * 100.0 / all);
                    row(panel, key, pct, None)
                })
                .collect()
        }
    };
    PanelResult {
        title: panel.title.clone(),
        unit: panel.unit,
        rows,
    }
}

fn row(panel: &Panel, key: String, value: Option<f64>, per_minute: Option<f64>) -> PanelRow {
    let warn = value.is_some_and(|v| {
        panel.warn_above.is_some_and(|t| v > t) || panel.warn_below.is_some_and(|t| v < t)
    });
    PanelRow {
        key,
        value,
        per_minute,
        warn,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const TEXT: &str = r#"# HELP app_http_requests Request HTTP.
# TYPE app_http_requests counter
app_http_requests_total{method="GET",route="/api/v1/health",status="200"} 3
app_http_requests_total{method="GET",route="/a,b \"q\"",status="500"} 1
# TYPE app_lat histogram
app_lat_sum{route="/x"} 1.5
app_lat_count{route="/x"} 10
app_lat_bucket{le="0.1",route="/x"} 5
app_lat_bucket{le="0.5",route="/x"} 9
app_lat_bucket{le="+Inf",route="/x"} 10
# TYPE app_active gauge
app_active 2
plain_metric 4 1700000000
# EOF
"#;

    #[test]
    fn parses_openmetrics_with_escapes_and_suffixes() {
        let s = parse(TEXT).unwrap();
        let req = s.family("app_http_requests_total").unwrap();
        assert_eq!(req.kind, MetricType::Counter);
        assert_eq!(req.samples.len(), 2);
        assert_eq!(req.samples[1].labels["route"], "/a,b \"q\"");
        assert_eq!(s.family("app_lat").unwrap().samples.len(), 5);
        assert_eq!(s.samples("app_active").next().unwrap().value, 2.0);
        assert_eq!(s.samples("plain_metric").next().unwrap().value, 4.0);
        assert_eq!(
            s.samples("app_http_requests").count(),
            2,
            "nama dasar counter"
        );
    }

    #[test]
    fn rejects_broken_lines() {
        assert!(parse("x{a=\"1\" 2").is_err());
        assert!(parse("x abc").is_err());
    }

    #[test]
    fn quantile_interpolates_within_bucket() {
        let s = parse(TEXT).unwrap();
        let h = histograms(&s, "app_lat", &[], &BTreeMap::new());
        let b = &h[""];
        assert_eq!(b.count(), 10.0);
        // p50: rank 5 jatuh tepat di batas 0.1.
        assert!((b.quantile(0.5).unwrap() - 0.1).abs() < 1e-9);
        // p70: rank 7 → 0.1 + 0.4 * (7-5)/4 = 0.3.
        assert!((b.quantile(0.7).unwrap() - 0.3).abs() < 1e-9);
        // p99 di bucket +Inf → batas bawah terbesar.
        assert!((b.quantile(0.99).unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(Buckets::default().quantile(0.5), None);
    }

    #[test]
    fn window_uses_difference_and_survives_reset() {
        let now = Buckets(vec![(0.1, 10.0), (f64::INFINITY, 12.0)]);
        let prev = Buckets(vec![(0.1, 9.0), (f64::INFINITY, 9.0)]);
        assert_eq!(now.since(&prev).0, vec![(0.1, 1.0), (f64::INFINITY, 3.0)]);
        let reset = Buckets(vec![(0.1, 1.0), (f64::INFINITY, 1.0)]);
        assert_eq!(reset.since(&prev), reset);
    }

    fn panel(kind: PanelKind, extra: &str) -> Panel {
        toml::from_str(&format!(
            "title=\"t\"\ngroup=\"overview\"\nmetric=\"app_http_requests\"\nkind=\"{}\"\n{extra}",
            match kind {
                PanelKind::Gauge => "gauge",
                PanelKind::Counter => "counter",
                PanelKind::Quantile => "quantile",
                PanelKind::Ratio => "ratio",
            }
        ))
        .unwrap()
    }

    #[test]
    fn panels_compute_ratio_rate_and_warnings() {
        let now = parse(TEXT).unwrap();
        let ratio = eval_panel(
            &panel(
                PanelKind::Ratio,
                "warn_above = 10.0\n[where]\nstatus=\"500\"",
            ),
            Window {
                now: &now,
                prev: None,
            },
        );
        assert_eq!(ratio.rows[0].value, Some(25.0));
        assert!(ratio.rows[0].warn);

        let before =
            parse("# TYPE app_http_requests counter\napp_http_requests_total{status=\"200\"} 1\n")
                .unwrap();
        let counter = eval_panel(
            &panel(PanelKind::Counter, "by = \"status\""),
            Window {
                now: &now,
                prev: Some((&before, Duration::from_secs(30))),
            },
        );
        let ok = counter.rows.iter().find(|r| r.key == "200").unwrap();
        assert_eq!(ok.value, Some(3.0));
        assert_eq!(ok.per_minute, Some(4.0));
    }
}
