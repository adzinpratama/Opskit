//! Format angka dan tabel teks untuk CLI dan TUI.

use std::io::IsTerminal;

/// Lebar terminal (env `COLUMNS`), atau 120.
pub fn width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120)
}

pub fn ms(v: Option<f64>) -> String {
    match v {
        None => "—".into(),
        Some(v) if v >= 1000.0 => format!("{:.1}s", v / 1000.0),
        Some(v) if v >= 100.0 => format!("{v:.0}ms"),
        Some(v) if v >= 1.0 => format!("{v:.1}ms"),
        Some(v) => format!("{v:.2}ms"),
    }
}

pub fn seconds(v: Option<f64>) -> String {
    ms(v.map(|s| s * 1000.0))
}

pub fn pct(v: Option<f64>) -> String {
    // `+ 0.0` menormalkan -0.0.
    v.map_or_else(|| "—".into(), |v| format!("{:.1}%", v + 0.0))
}

pub fn ratio(v: Option<f64>) -> String {
    pct(v.map(|r| r * 100.0))
}

pub fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        group(format!("{v:.0}"))
    } else {
        format!("{v:.2}")
    }
}

pub fn int(v: i64) -> String {
    group(v.to_string())
}

fn group(digits: String) -> String {
    let (sign, body) = digits
        .strip_prefix('-')
        .map_or(("", digits.as_str()), |b| ("-", b));
    let mut out = String::new();
    for (i, c) in body.chars().enumerate() {
        if i > 0 && (body.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    format!("{sign}{out}")
}

#[allow(clippy::cast_precision_loss)]
pub fn bytes(v: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = v as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{v} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn age(seconds: Option<f64>) -> String {
    match seconds {
        None => "belum".into(),
        Some(s) if s < 3600.0 => format!("{:.0} mnt", s / 60.0),
        Some(s) if s < 86_400.0 => format!("{:.0} jam", s / 3600.0),
        Some(s) => format!("{:.0} hari", s / 86_400.0),
    }
}

/// Nilai panel menurut satuannya.
pub fn unit_value(unit: opskit_core::config::Unit, v: Option<f64>) -> String {
    use opskit_core::config::Unit;
    match (unit, v) {
        (_, None) => "—".into(),
        (Unit::Seconds, v) => seconds(v),
        (Unit::Percent, v) => pct(v),
        #[allow(clippy::cast_possible_truncation)]
        (Unit::Bytes, Some(v)) => bytes(v as i64),
        (Unit::None, Some(v)) => num(v),
    }
}

/// Judul grup panel.
pub fn group_title(g: opskit_core::config::PanelGroup) -> &'static str {
    use opskit_core::config::PanelGroup;
    match g {
        PanelGroup::Overview => "Ringkas",
        PanelGroup::Queues => "Antrean & cache",
        PanelGroup::Quality => "Kualitas",
    }
}

/// Memotong teks ke `max` karakter dengan "…".
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Gaya ANSI, hanya bila stdout adalah terminal.
#[derive(Clone, Copy)]
pub struct Style {
    on: bool,
}

impl Style {
    pub fn detect() -> Self {
        Self {
            on: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        }
    }

    fn wrap(self, code: &str, s: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_owned()
        }
    }

    pub fn bold(self, s: &str) -> String {
        self.wrap("1", s)
    }
    pub fn dim(self, s: &str) -> String {
        self.wrap("2", s)
    }
    pub fn good(self, s: &str) -> String {
        self.wrap("32", s)
    }
    pub fn warn(self, s: &str) -> String {
        self.wrap("33", s)
    }
    pub fn bad(self, s: &str) -> String {
        self.wrap("31", s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// Tabel teks sederhana: kolom terakhir kiri dipotong agar muat lebar terminal. Sel berisi
/// teks polos (tanpa kode warna) agar lebar kolom tepat.
pub struct Table {
    headers: Vec<(&'static str, Align)>,
    rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new(headers: &[(&'static str, Align)]) -> Self {
        Self {
            headers: headers.to_vec(),
            rows: Vec::new(),
        }
    }

    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn render(&self, style: Style) -> String {
        let n = self.headers.len();
        let mut widths: Vec<usize> = self
            .headers
            .iter()
            .map(|(h, _)| h.chars().count())
            .collect();
        for r in &self.rows {
            for (i, c) in r.iter().enumerate().take(n) {
                widths[i] = widths[i].max(c.chars().count());
            }
        }
        // Kolom teks terakhir menyerap kekurangan lebar.
        let total: usize = widths.iter().sum::<usize>() + 2 * n.saturating_sub(1);
        if let Some(last_left) = self.headers.iter().rposition(|(_, a)| *a == Align::Left)
            && total > width()
        {
            let over = total - width();
            widths[last_left] = widths[last_left].saturating_sub(over).max(12);
        }
        let line = |cells: Vec<String>| {
            cells
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let c = clip(c, widths[i]);
                    let pad = widths[i].saturating_sub(c.chars().count());
                    match self.headers[i].1 {
                        Align::Left if i + 1 == n => c,
                        Align::Left => format!("{c}{}", " ".repeat(pad)),
                        Align::Right => format!("{}{c}", " ".repeat(pad)),
                    }
                })
                .collect::<Vec<_>>()
                .join("  ")
        };
        let mut out = style.dim(&line(
            self.headers.iter().map(|(h, _)| (*h).to_owned()).collect(),
        ));
        out.push('\n');
        for r in &self.rows {
            out.push_str(&line(r.clone()));
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers_for_people() {
        assert_eq!(ms(Some(0.42)), "0.42ms");
        assert_eq!(ms(Some(253.0)), "253ms");
        assert_eq!(ms(Some(12_500.0)), "12.5s");
        assert_eq!(int(1_234_567), "1.234.567");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(clip("abcdef", 4), "abc…");
    }
}
