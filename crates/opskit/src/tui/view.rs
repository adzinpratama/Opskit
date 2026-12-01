//! Tampilan TUI: fungsi murni dari [`App`] ke frame.

use opskit_core::config::PanelGroup;
use opskit_core::logs::Level;
use opskit_core::snapshot::{Snapshot, TrendPoint};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, Paragraph, Row, Sparkline, Table, TableState, Tabs, Wrap,
};

use super::app::{App, ExplainView, Tab};
use crate::cli::flag_text;
use crate::fmt;

const DIM: Style = Style::new().fg(Color::DarkGray);
const GOOD: Style = Style::new().fg(Color::Green);
const WARN: Style = Style::new().fg(Color::Yellow);
const BAD: Style = Style::new().fg(Color::Red);
const HEAD: Style = Style::new().add_modifier(Modifier::BOLD);

pub fn draw(frame: &mut Frame<'_>, app: &App) {
    let [header, tabs, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(header_line(app), header);
    let titles: Vec<String> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(i, t)| format!("{} {}", i + 1, t.title()))
        .collect();
    let selected = Tab::ALL.iter().position(|t| *t == app.tab).unwrap_or(0);
    frame.render_widget(
        Tabs::new(titles)
            .select(selected)
            .highlight_style(HEAD.fg(Color::Cyan))
            .divider("│"),
        tabs,
    );
    match (&app.snapshot, app.tab) {
        (_, Tab::Logs) => logs(frame, app, body),
        (None, _) => {
            frame.render_widget(Paragraph::new("Mengambil data pertama…").style(DIM), body)
        }
        (Some(s), Tab::Overview) => overview(frame, s, body),
        (Some(s), Tab::Http) => http(frame, s, body),
        (Some(s), Tab::Queries) => queries(frame, s, app.selected, body),
        (Some(s), Tab::Activity) => activity(frame, s, body),
        (Some(s), Tab::Queues) => panels_and_cache(frame, s, body),
    }
    let help = match app.tab {
        Tab::Queries => "↑↓ pilih · Enter EXPLAIN · Tab/1-6 pindah · p jeda · q keluar",
        _ => "Tab/1-6 pindah · p jeda · q keluar",
    };
    frame.render_widget(Paragraph::new(help).style(DIM), footer);
    if let Some(ex) = &app.explain {
        explain_popup(frame, ex);
    }
}

fn header_line(app: &App) -> Paragraph<'static> {
    let Some(s) = &app.snapshot else {
        return Paragraph::new("opskit");
    };
    let mut spans = vec![Span::styled(s.project.clone(), HEAD), Span::raw("  ")];
    let (text, style) = if s.live.ok && s.ready.as_ref().is_none_or(|r| r.ok) {
        ("● sehat", GOOD)
    } else if s.live.ok {
        ("● tidak siap", WARN)
    } else {
        ("● mati", BAD)
    };
    spans.push(Span::styled(text, style));
    spans.push(Span::styled(format!("  {}  {}", s.base_url, s.at), DIM));
    if app.paused {
        spans.push(Span::styled("  [dijeda]", WARN));
    }
    Paragraph::new(Line::from(spans))
}

fn block(title: &str) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(DIM)
        .title(Span::styled(format!(" {title} "), HEAD))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn series(trend: &[TrendPoint], f: impl Fn(&TrendPoint) -> Option<f64>, scale: f64) -> Vec<u64> {
    trend
        .iter()
        .map(|p| f(p).map_or(0, |v| (v * scale).max(0.0) as u64))
        .collect()
}

fn overview(frame: &mut Frame<'_>, s: &Snapshot, area: Rect) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(area);
    let [a, b, c, d] = Layout::vertical([Constraint::Ratio(1, 4); 4]).areas(left);
    let t = &s.totals;
    let charts = [
        (
            a,
            format!(
                "Request/detik  {}",
                t.rps.map_or("—".into(), |v| format!("{v:.2}"))
            ),
            series(&s.trend, |p| p.rps, 100.0),
            Color::Cyan,
        ),
        (
            b,
            format!("Latensi p95  {}", fmt::ms(t.p95_ms)),
            series(&s.trend, |p| p.p95_ms, 1.0),
            Color::Blue,
        ),
        (
            c,
            format!("Error 5xx  {}", fmt::pct(t.error_pct)),
            series(&s.trend, |p| p.error_pct, 100.0),
            Color::Red,
        ),
        (
            d,
            format!(
                "Koneksi DB  {}",
                t.db_connections.map_or("—".into(), fmt::num)
            ),
            series(&s.trend, |p| p.db_connections, 1.0),
            Color::Magenta,
        ),
    ];
    for (area, title, data, color) in charts {
        frame.render_widget(
            Sparkline::default()
                .block(block(&title))
                .data(&data)
                .style(Style::new().fg(color)),
            area,
        );
    }
    let mut lines = status_lines(s);
    lines.push(Line::raw(""));
    lines.extend(panel_lines(s, &[PanelGroup::Overview]));
    frame.render_widget(
        Paragraph::new(lines)
            .block(block("Keadaan"))
            .wrap(Wrap { trim: true }),
        right,
    );
}

fn status_lines(s: &Snapshot) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let probe = |label: &str, ok: bool, ms: f64, err: Option<&String>| {
        Line::from(vec![
            Span::raw(format!("{label:<10}")),
            if ok {
                Span::styled(format!("ok {}", fmt::ms(Some(ms))), GOOD)
            } else {
                Span::styled(err.cloned().unwrap_or_else(|| "gagal".into()), BAD)
            },
        ])
    };
    lines.push(probe("hidup", s.live.ok, s.live.ms, s.live.error.as_ref()));
    if let Some(r) = &s.ready {
        lines.push(probe("siap", r.ok, r.ms, r.error.as_ref()));
    }
    if let Some(e) = &s.metrics_error {
        lines.push(Line::styled(format!("metrik: {e}"), WARN));
    }
    match (&s.db, &s.db_error) {
        (Some(db), _) => {
            let hit = fmt::ratio(db.cache.hit_ratio);
            lines.push(Line::from(vec![
                Span::raw(format!("{:<10}", "database")),
                Span::raw(format!("{} · cache ", fmt::bytes(db.overview.size_bytes))),
                Span::styled(hit, if db.cache.low_hit_ratio { WARN } else { GOOD }),
                Span::raw(format!(" · lock menunggu {}", db.locks.len())),
            ]));
        }
        (None, Some(e)) => lines.push(Line::styled(format!("database: {e}"), WARN)),
        _ => {}
    }
    lines
}

fn panel_lines(s: &Snapshot, groups: &[PanelGroup]) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut last = None;
    for (group, panel) in s.panels.iter().filter(|(g, _)| groups.contains(g)) {
        if last != Some(*group) && groups.len() > 1 {
            lines.push(Line::styled(fmt::group_title(*group), HEAD));
            last = Some(*group);
        }
        if panel.rows.is_empty() {
            lines.push(Line::from(vec![
                Span::raw(format!("{:<30}", fmt::clip(&panel.title, 30))),
                Span::styled("belum ada data", DIM),
            ]));
        }
        for row in &panel.rows {
            let label = if row.key.is_empty() {
                panel.title.clone()
            } else {
                format!("{} · {}", panel.title, row.key)
            };
            let mut value = fmt::unit_value(panel.unit, row.value);
            if let Some(r) = row.per_minute {
                value.push_str(&format!(" ({r:.1}/mnt)"));
            }
            lines.push(Line::from(vec![
                Span::raw(format!("{:<30}", fmt::clip(&label, 30))),
                Span::styled(value, if row.warn { WARN } else { Style::new() }),
            ]));
        }
    }
    lines
}

fn http(frame: &mut Frame<'_>, s: &Snapshot, area: Rect) {
    let rows = s.routes.iter().map(|r| {
        let err = r.error_pct.unwrap_or(0.0);
        Row::new(vec![
            Cell::from(format!("{} {}", r.method, r.route)),
            Cell::from(r.rps.map_or("—".into(), |v| format!("{v:.2}"))),
            Cell::from(fmt::num(r.requests)),
            Cell::from(fmt::pct(r.error_pct)).style(if err > 1.0 { BAD } else { Style::new() }),
            Cell::from(fmt::ms(r.p50_ms)),
            Cell::from(fmt::ms(r.p95_ms)),
            Cell::from(fmt::ms(r.p99_ms)),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Min(30),
            Constraint::Length(8),
            Constraint::Length(10),
            Constraint::Length(7),
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Length(9),
        ],
    )
    .header(Row::new(["rute", "req/s", "total", "5xx", "p50", "p95", "p99"]).style(HEAD))
    .block(block("Rute (jendela antar-scrape)"));
    frame.render_widget(table, area);
}

fn queries(frame: &mut Frame<'_>, s: &Snapshot, selected: usize, area: Rect) {
    let top = s.db.as_ref().map(|d| &d.top);
    let Some(Ok(top)) = top else {
        let why = match (top, &s.db_error) {
            (Some(Err(e)), _) => e.clone(),
            (_, Some(e)) => e.clone(),
            _ => "database tidak dikonfigurasi".into(),
        };
        frame.render_widget(
            Paragraph::new(why)
                .style(WARN)
                .block(block("Query"))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    };
    let rows = top.iter().map(|q| {
        let flags: Vec<&str> = q.flags.iter().map(|f| flag_text(*f)).collect();
        Row::new(vec![
            Cell::from(fmt::ms(Some(q.total_ms))),
            Cell::from(fmt::ms(Some(q.mean_ms))),
            Cell::from(fmt::int(q.calls)),
            Cell::from(fmt::ratio(q.hit_ratio)),
            Cell::from(flags.join(",")).style(if flags.is_empty() { Style::new() } else { WARN }),
            Cell::from(q.query.clone()),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Length(7),
            Constraint::Length(16),
            Constraint::Min(20),
        ],
    )
    .header(Row::new(["total", "rata2", "panggil", "cache", "tanda", "query"]).style(HEAD))
    .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
    .block(block(
        "Query teratas (pg_stat_statements, menurut total waktu)",
    ));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn activity(frame: &mut Frame<'_>, s: &Snapshot, area: Rect) {
    let Some(db) = &s.db else {
        frame.render_widget(
            Paragraph::new(s.db_error.clone().unwrap_or_default()).style(WARN),
            area,
        );
        return;
    };
    let [top, bottom] =
        Layout::vertical([Constraint::Percentage(65), Constraint::Percentage(35)]).areas(area);
    let rows = db.activity.iter().map(|a| {
        let style = if a.idle_in_transaction() {
            WARN
        } else {
            Style::new()
        };
        Row::new(vec![
            Cell::from(a.pid.to_string()),
            Cell::from(a.state.clone()).style(style),
            Cell::from(fmt::ms(a.query_ms)),
            Cell::from(a.wait_event.clone().unwrap_or_default()),
            Cell::from(a.application.clone()),
            Cell::from(a.query.clone()),
        ])
    });
    frame.render_widget(
        Table::new(
            rows,
            [
                Constraint::Length(7),
                Constraint::Length(20),
                Constraint::Length(9),
                Constraint::Length(14),
                Constraint::Length(12),
                Constraint::Min(20),
            ],
        )
        .header(Row::new(["pid", "keadaan", "lama", "tunggu", "aplikasi", "query"]).style(HEAD))
        .block(block("Koneksi aktif")),
        top,
    );
    let lines: Vec<Line<'static>> = if db.locks.is_empty() {
        vec![Line::styled("Tidak ada query yang menunggu lock.", GOOD)]
    } else {
        db.locks
            .iter()
            .flat_map(|b| {
                [
                    Line::styled(
                        format!(
                            "pid {} menunggu {} · ditahan {:?} ({})",
                            b.pid,
                            fmt::ms(b.waiting_ms),
                            b.blocked_by,
                            b.blocker_state
                        ),
                        BAD,
                    ),
                    Line::raw(format!("  menunggu: {}", b.query)),
                    Line::styled(format!("  penahan:  {}", b.blocker_query), DIM),
                ]
            })
            .collect()
    };
    frame.render_widget(
        Paragraph::new(lines)
            .block(block("Lock"))
            .wrap(Wrap { trim: true }),
        bottom,
    );
}

fn panels_and_cache(frame: &mut Frame<'_>, s: &Snapshot, area: Rect) {
    let mut lines = panel_lines(s, &[PanelGroup::Queues, PanelGroup::Quality]);
    if let Some(db) = &s.db {
        lines.push(Line::raw(""));
        lines.push(Line::styled("PostgreSQL", HEAD));
        lines.push(Line::raw(format!(
            "{:<30}{}",
            "hit buffer cache",
            fmt::ratio(db.cache.hit_ratio)
        )));
        lines.push(Line::raw(format!(
            "{:<30}{}",
            "file sementara",
            fmt::bytes(db.cache.temp_bytes)
        )));
        lines.push(Line::raw(format!(
            "{:<30}{}",
            "deadlock",
            fmt::int(db.cache.deadlocks)
        )));
        for (state, n) in &db.cache.connections {
            lines.push(Line::raw(format!("{:<30}{n}", format!("koneksi {state}"))));
        }
    }
    if lines.is_empty() {
        lines.push(Line::styled(
            "Belum ada panel `queues`/`quality` di ops.toml.",
            DIM,
        ));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(block("Antrean, cache, dan kualitas"))
            .wrap(Wrap { trim: true }),
        area,
    );
}

fn logs(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let height = usize::from(area.height.saturating_sub(2));
    let mut lines: Vec<Line<'static>> = app
        .logs
        .iter()
        .rev()
        .take(height)
        .rev()
        .map(|l| {
            let style = match l.level {
                Some(Level::Error) => BAD,
                Some(Level::Warn) => WARN,
                _ => Style::new(),
            };
            let level = l.level.map_or("", Level::as_str);
            let time = l
                .timestamp
                .as_deref()
                .and_then(|t| t.get(11..19))
                .unwrap_or("");
            Line::from(vec![
                Span::styled(format!("{time} "), DIM),
                Span::styled(format!("{level:<5} "), style),
                Span::raw(l.message.clone()),
                Span::styled(
                    l.fields
                        .iter()
                        .map(|(k, v)| format!(" {k}={v}"))
                        .collect::<String>(),
                    DIM,
                ),
            ])
        })
        .collect();
    if let Some(e) = &app.log_error {
        lines.push(Line::styled(e.clone(), WARN));
    }
    if lines.is_empty() {
        lines.push(Line::styled("Menunggu log…", DIM));
    }
    frame.render_widget(Paragraph::new(lines).block(block("Log")), area);
}

fn explain_popup(frame: &mut Frame<'_>, view: &ExplainView) {
    let area = frame.area();
    let popup = Rect {
        x: area.width / 10,
        y: area.height / 10,
        width: area.width * 8 / 10,
        height: area.height * 8 / 10,
    };
    let lines: Vec<Line<'static>> = match view {
        ExplainView::Loading(q) => vec![
            Line::styled("Menjalankan EXPLAIN…", DIM),
            Line::raw(q.clone()),
        ],
        ExplainView::Failed(q, e) => vec![
            Line::styled(e.clone(), BAD),
            Line::raw(""),
            Line::raw(q.clone()),
        ],
        ExplainView::Ready(q, e) => {
            let mut lines = vec![Line::styled(q.clone(), DIM), Line::raw("")];
            for n in &e.nodes {
                let detail = match (n.self_ms, n.actual_rows) {
                    (Some(ms), Some(rows)) => {
                        format!("  sendiri {} · {} baris", fmt::ms(Some(ms)), fmt::num(rows))
                    }
                    _ => format!(
                        "  perkiraan {} baris · biaya {:.0}",
                        fmt::num(n.plan_rows),
                        n.cost
                    ),
                };
                let name = format!(
                    "{}{}{}",
                    "  ".repeat(n.depth),
                    n.node_type,
                    n.relation
                        .as_deref()
                        .map(|r| format!(" on {r}"))
                        .unwrap_or_default()
                );
                lines.push(Line::from(vec![
                    Span::styled(name, if n.misestimated { WARN } else { Style::new() }),
                    Span::styled(detail, DIM),
                ]));
            }
            lines.push(Line::raw(""));
            lines.extend(e.notes.iter().map(|n| Line::styled(format!("• {n}"), WARN)));
            lines
        }
    };
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .block(block("EXPLAIN · Esc tutup"))
            .wrap(Wrap { trim: false }),
        popup,
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::sync::Arc;

    use opskit_core::snapshot::{Probe, RouteStat};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            project: "app".into(),
            at: "2026-12-01T10:00:00Z".into(),
            base_url: "http://127.0.0.1:3000".into(),
            live: Probe {
                ok: true,
                status: Some(200),
                ms: 2.0,
                body: None,
                error: None,
            },
            ready: None,
            metrics_error: None,
            totals: TrendPoint {
                t: 0.0,
                rps: Some(1.5),
                p95_ms: Some(120.0),
                error_pct: Some(0.0),
                db_connections: None,
            },
            routes: vec![RouteStat {
                method: "POST".into(),
                route: "/api/v1/sessions/{id}/ask".into(),
                requests: 12.0,
                rps: Some(0.2),
                error_pct: Some(0.0),
                p50_ms: Some(800.0),
                p95_ms: Some(9000.0),
                p99_ms: None,
                last_seen_s: Some(2.0),
            }],
            panels: Vec::new(),
            db: None,
            db_error: Some("[database] tidak dikonfigurasi".into()),
            trend: Vec::new(),
        }
    }

    fn render(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn renders_overview_and_routes() {
        let mut app = App::new();
        app.snapshot = Some(Arc::new(snapshot()));
        let screen = render(&app);
        assert!(screen.contains("● sehat"));
        assert!(screen.contains("Latensi p95  120ms"));
        app.tab = Tab::Http;
        let screen = render(&app);
        assert!(screen.contains("/api/v1/sessions/{id}/ask"));
        assert!(screen.contains("9.0s"));
        app.tab = Tab::Queries;
        assert!(render(&app).contains("tidak dikonfigurasi"));
    }
}
