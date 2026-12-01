//! State TUI dan respons tombol (tanpa I/O, agar bisa dites).

use std::collections::VecDeque;
use std::sync::Arc;

use opskit_core::logs::LogLine;
use opskit_core::pg::Explain;
use opskit_core::snapshot::Snapshot;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Baris log yang disimpan untuk tab Log.
pub const LOG_KEEP: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Http,
    Queries,
    Activity,
    Queues,
    Logs,
}

impl Tab {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::Http,
        Self::Queries,
        Self::Activity,
        Self::Queues,
        Self::Logs,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Ringkas",
            Self::Http => "HTTP",
            Self::Queries => "Query",
            Self::Activity => "Aktivitas & lock",
            Self::Queues => "Antrean & cache",
            Self::Logs => "Log",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// Hasil EXPLAIN yang ditampilkan di jendela atas.
pub enum ExplainView {
    Loading(String),
    Ready(String, Box<Explain>),
    Failed(String, String),
}

/// Permintaan dari UI ke tugas latar.
pub enum Action {
    None,
    Quit,
    Explain(String),
}

pub struct App {
    pub tab: Tab,
    pub snapshot: Option<Arc<Snapshot>>,
    pub selected: usize,
    pub logs: VecDeque<LogLine>,
    pub log_error: Option<String>,
    pub explain: Option<ExplainView>,
    pub paused: bool,
}

impl App {
    pub fn new() -> Self {
        Self {
            tab: Tab::Overview,
            snapshot: None,
            selected: 0,
            logs: VecDeque::with_capacity(LOG_KEEP),
            log_error: None,
            explain: None,
            paused: false,
        }
    }

    pub fn push_log(&mut self, line: LogLine) {
        if self.logs.len() == LOG_KEEP {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }

    /// Query yang bisa dipilih di tab Query.
    fn query_count(&self) -> usize {
        self.snapshot
            .as_ref()
            .and_then(|s| s.db.as_ref())
            .and_then(|d| d.top.as_ref().ok())
            .map_or(0, Vec::len)
    }

    fn selected_query(&self) -> Option<String> {
        self.snapshot
            .as_ref()?
            .db
            .as_ref()?
            .top
            .as_ref()
            .ok()?
            .get(self.selected)
            .map(|q| q.query.clone())
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Action {
        if self.explain.is_some() {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                self.explain = None;
            }
            return Action::None;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Action::Quit;
            }
            KeyCode::Tab | KeyCode::Right => self.switch(1),
            KeyCode::BackTab | KeyCode::Left => self.switch(Tab::ALL.len() - 1),
            KeyCode::Char(c @ '1'..='6') => {
                let i = (c as usize) - ('1' as usize);
                self.tab = Tab::ALL[i];
                self.selected = 0;
            }
            KeyCode::Char('p') => self.paused = !self.paused,
            KeyCode::Down | KeyCode::Char('j') if self.tab == Tab::Queries => {
                self.selected = (self.selected + 1).min(self.query_count().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') if self.tab == Tab::Queries => {
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Enter if self.tab == Tab::Queries => {
                if let Some(q) = self.selected_query() {
                    self.explain = Some(ExplainView::Loading(q.clone()));
                    return Action::Explain(q);
                }
            }
            _ => {}
        }
        Action::None
    }

    fn switch(&mut self, step: usize) {
        self.tab = Tab::ALL[(self.tab.index() + step) % Tab::ALL.len()];
        self.selected = 0;
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyEventState;

    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: ratatui::crossterm::event::KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    #[test]
    fn tabs_cycle_and_quit() {
        let mut app = App::new();
        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Http);
        app.on_key(key(KeyCode::BackTab));
        app.on_key(key(KeyCode::BackTab));
        assert_eq!(app.tab, Tab::Logs);
        app.on_key(key(KeyCode::Char('3')));
        assert_eq!(app.tab, Tab::Queries);
        // Tanpa data, Enter tidak meminta EXPLAIN.
        assert!(matches!(app.on_key(key(KeyCode::Enter)), Action::None));
        assert!(matches!(app.on_key(key(KeyCode::Char('q'))), Action::Quit));
    }
}
