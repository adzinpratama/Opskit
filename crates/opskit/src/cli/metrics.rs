//! `opskit metrics`: nilai metrik sekarang, histogram diringkas jadi jumlah dan kuantil.

use std::collections::BTreeMap;

use opskit_core::metrics::{self, Buckets, MetricType};

use super::Ctx;
use crate::error::{AppError, AppResult};
use crate::fmt::{self, Align, Table};

pub(super) async fn run(ctx: &Ctx, grep: Option<&str>) -> AppResult {
    let monitor = ctx.ops.monitor(ctx.target.as_deref())?;
    let url = monitor
        .metrics_url
        .ok_or_else(|| AppError::Usage("app.metrics_url belum diisi di ops.toml".into()))?;
    let scrape = metrics::scrape(&reqwest::Client::new(), &url).await?;
    let families: Vec<_> = scrape
        .families
        .values()
        .filter(|f| grep.is_none_or(|g| f.name.contains(g)))
        .collect();
    if ctx.json {
        return ctx.print_json(&families);
    }
    let mut t = Table::new(&[
        ("nilai", Align::Right),
        ("p50", Align::Right),
        ("p95", Align::Right),
        ("p99", Align::Right),
        ("metrik", Align::Left),
    ]);
    for f in families {
        match f.kind {
            MetricType::Histogram => {
                let mut series: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
                for s in f.samples.iter().filter(|s| s.name.ends_with("_bucket")) {
                    let Some(le) = s.labels.get("le").and_then(|v| parse_le(v)) else {
                        continue;
                    };
                    let key = labels_text(&s.labels, &["le"]);
                    series.entry(key).or_default().push((le, s.value));
                }
                for (key, mut buckets) in series {
                    buckets.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let b = Buckets(buckets);
                    t.row(vec![
                        fmt::num(b.count()),
                        fmt::seconds(b.quantile(0.5)),
                        fmt::seconds(b.quantile(0.95)),
                        fmt::seconds(b.quantile(0.99)),
                        format!("{}{key}", f.name),
                    ]);
                }
            }
            _ => {
                for s in f.samples.iter().filter(|s| !s.name.ends_with("_created")) {
                    t.row(vec![
                        fmt::num(s.value),
                        String::new(),
                        String::new(),
                        String::new(),
                        format!("{}{}", s.name, labels_text(&s.labels, &[])),
                    ]);
                }
            }
        }
    }
    if t.is_empty() {
        println!("Tidak ada metrik yang cocok.");
    } else {
        print!("{}", t.render(ctx.style));
    }
    Ok(())
}

fn parse_le(v: &str) -> Option<f64> {
    if v == "+Inf" {
        Some(f64::INFINITY)
    } else {
        v.parse().ok()
    }
}

fn labels_text(labels: &metrics::Labels, skip: &[&str]) -> String {
    let parts: Vec<String> = labels
        .iter()
        .filter(|(k, _)| !skip.contains(&k.as_str()))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("{{{}}}", parts.join(","))
    }
}
