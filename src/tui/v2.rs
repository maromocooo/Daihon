//! The TUI for v2 scripts: the scenario list with progress (derived by daihon-core's
//! `status_report`), the checks of the selected scenario with who passed them, and recording
//! what a person verified on a real device (`[manual]` checks, `by: human`).

use std::path::{Path, PathBuf};

use anyhow::Result;
use daihon_core::derive::{CheckStatus, CheckView, ScenarioView, Status, StatusReport};
use daihon_core::state::{By, Evidence, RecordState};
use daihon_core::{CheckRecord, Mode, Project, status_report};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};

use crate::tui::app::FocusPane;

/// Who is recorded as having verified a check from the TUI (no personal names).
pub const TUI_ACTOR: &str = "owner";

pub struct V2App {
    pub root: PathBuf,
    pub project: Project,
    pub report: StatusReport,
    pub selected: usize,
    pub selected_check: usize,
    pub detail_scroll: u16,
    pub focus: FocusPane,
    pub status_message: Option<String>,
}

impl V2App {
    pub fn open(root: &Path) -> Result<Self> {
        let project = Project::open(root)?;
        Ok(Self::from_project(root.to_path_buf(), project))
    }

    pub fn from_project(root: PathBuf, project: Project) -> Self {
        let report = status_report(&project.script);
        Self {
            root,
            project,
            report,
            selected: 0,
            selected_check: 0,
            detail_scroll: 0,
            focus: FocusPane::List,
            status_message: None,
        }
    }

    pub fn reload(&mut self) {
        match Project::open(&self.root) {
            Ok(project) => {
                self.report = status_report(&project.script);
                self.project = project;
                if self.selected >= self.report.scenarios.len() {
                    self.selected = self.report.scenarios.len().saturating_sub(1);
                }
                let total = self.checks().len();
                if self.selected_check >= total {
                    self.selected_check = total.saturating_sub(1);
                }
            }
            Err(err) => self.status_message = Some(format!("読込エラー: {err}")),
        }
    }

    pub fn selected_scenario(&self) -> Option<&ScenarioView> {
        self.report.scenarios.get(self.selected)
    }

    pub fn checks(&self) -> Vec<&CheckView> {
        self.selected_scenario()
            .map(|s| s.steps.iter().flat_map(|st| st.checks.iter()).collect())
            .unwrap_or_default()
    }

    pub fn selected_check(&self) -> Option<&CheckView> {
        self.checks().get(self.selected_check).copied()
    }

    pub fn next(&mut self) {
        match self.focus {
            FocusPane::List if !self.report.scenarios.is_empty() => {
                self.selected = (self.selected + 1) % self.report.scenarios.len();
                self.selected_check = 0;
                self.detail_scroll = 0;
            }
            FocusPane::Detail => {
                let total = self.checks().len();
                if total > 0 {
                    self.selected_check = (self.selected_check + 1) % total;
                }
            }
            _ => {}
        }
    }

    pub fn previous(&mut self) {
        match self.focus {
            FocusPane::List if !self.report.scenarios.is_empty() => {
                let n = self.report.scenarios.len();
                self.selected = (self.selected + n - 1) % n;
                self.selected_check = 0;
                self.detail_scroll = 0;
            }
            FocusPane::Detail => {
                let total = self.checks().len();
                if total > 0 {
                    self.selected_check = (self.selected_check + total - 1) % total;
                }
            }
            _ => {}
        }
    }

    /// Moves to the detail pane, on the first `[manual]` check that has not passed.
    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            FocusPane::List => {
                if let Some(pos) = self
                    .checks()
                    .iter()
                    .position(|c| c.mode == Mode::Manual && c.status != CheckStatus::Passed)
                {
                    self.selected_check = pos;
                }
                FocusPane::Detail
            }
            FocusPane::Detail => FocusPane::List,
        };
    }

    /// Records the selected check as verified by a person (`by: human`). Only `[manual]`
    /// checks: the others are recorded by Kantoku.
    pub fn record_selected(&mut self, state: RecordState) {
        let (Some(scenario), Some(check)) = (self.selected_scenario(), self.selected_check()) else {
            return;
        };
        let (sid, cid, mode) = (scenario.id.clone(), check.id.clone(), check.mode);
        if mode != Mode::Manual {
            self.status_message = Some(format!("{cid} は [{}] のチェックです。人が記録するのは [manual] だけ（ほかは Kantoku が付けます）", mode.as_str()));
            return;
        }
        let input = CheckRecord {
            state,
            by: By::Human,
            actor: Some(TUI_ACTOR.to_string()),
            at: None,
            evidence: Evidence::default(),
        };
        match self.project.record_check(&sid, &cid, input) {
            Ok(()) => {
                let kept = self.selected_check;
                self.reload();
                self.selected_check = kept.min(self.checks().len().saturating_sub(1));
                let status = self.selected_scenario().map(|s| s.status.label()).unwrap_or("");
                self.status_message = Some(format!("記録しました: {sid}/{cid} -> {state:?}（シナリオの状態: {status}）"));
            }
            Err(err) => self.status_message = Some(format!("記録できません: {err}")),
        }
    }

    /// Space / x: passed <-> pending.
    pub fn toggle_selected_passed(&mut self) {
        let Some(check) = self.selected_check() else { return };
        let next = if check.status == CheckStatus::Passed { RecordState::Pending } else { RecordState::Passed };
        self.record_selected(next);
    }
}

fn status_color(status: Status) -> Color {
    match status {
        Status::Passed => Color::Green,
        Status::Failed => Color::Red,
        Status::ReadyForManual => Color::Yellow,
        Status::InProgress => Color::Cyan,
        Status::Pending => Color::Gray,
        Status::Undetailed | Status::Declined => Color::DarkGray,
    }
}

fn check_mark(status: CheckStatus) -> (&'static str, Color) {
    match status {
        CheckStatus::Passed => ("[x]", Color::Green),
        CheckStatus::Failed => ("[!]", Color::Red),
        CheckStatus::Stale => ("[~]", Color::Yellow),
        CheckStatus::Pending => ("[ ]", Color::Gray),
    }
}

pub fn render(frame: &mut Frame, app: &V2App) {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(1)])
        .split(frame.area());
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
        .split(vertical[0]);
    render_list(frame, app, columns[0]);
    render_detail(frame, app, columns[1]);
    render_footer(frame, app, vertical[1]);
}

fn border(focused: bool) -> Style {
    if focused { Style::default().fg(Color::Cyan) } else { Style::default() }
}

fn render_list(frame: &mut Frame, app: &V2App, area: Rect) {
    let active = app.report.scenarios.iter().filter(|s| s.status != Status::Declined).count();
    let declined = app.report.scenarios.len() - active;
    let title = format!(" {} — シナリオ ({active}) / 見送り ({declined}) ", app.report.title);
    let items: Vec<ListItem> = app
        .report
        .scenarios
        .iter()
        .map(|s| {
            let prio = s.priority.map(|p| p.to_string()).unwrap_or_else(|| "--".into());
            let mut spans = vec![
                Span::styled(format!("{} ", s.status.label()), Style::default().fg(status_color(s.status)).add_modifier(Modifier::BOLD)),
                Span::raw(format!("{prio} ")),
                Span::styled(format!("{} ", s.id), Style::default().add_modifier(Modifier::BOLD)),
            ];
            if s.counts.total > 0 {
                spans.push(Span::styled(format!("{}/{} ", s.counts.passed, s.counts.total), Style::default().fg(Color::DarkGray)));
            }
            if !s.blocked_by.is_empty() {
                spans.push(Span::styled("[待ち] ", Style::default().fg(Color::Yellow)));
            }
            spans.push(Span::raw(s.summary.clone()));
            ListItem::new(Line::from(spans))
        })
        .collect();
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).border_style(border(app.focus == FocusPane::List)).title(title))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default();
    if !app.report.scenarios.is_empty() {
        state.select(Some(app.selected));
    }
    frame.render_stateful_widget(list, area, &mut state);
}

fn detail_lines(app: &V2App) -> Vec<Line<'static>> {
    let Some(s) = app.selected_scenario() else {
        return vec![Line::raw("シナリオがありません（台本を書くのは Sakka: `sakka write`）")];
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(s.status.label().to_string(), Style::default().fg(status_color(s.status)).add_modifier(Modifier::BOLD)),
            Span::raw(format!("  {}", s.summary)),
        ]),
    ];
    if !s.personas.is_empty() {
        lines.push(Line::raw(format!("ペルソナ: {}", s.personas.join(", "))));
    }
    if let Some(reason) = &s.reason {
        lines.push(Line::raw(format!("理由: {reason}")));
    }
    if !s.blocked_by.is_empty() {
        let deps: Vec<String> = s.blocked_by.iter().map(|d| d.to_string()).collect();
        lines.push(Line::styled(format!("待っているもの: {}", deps.join(", ")), Style::default().fg(Color::Yellow)));
    }
    if s.counts.total > 0 {
        let by: Vec<String> = s.passed_by.iter().map(|(b, n)| format!("{b} {n}")).collect();
        lines.push(Line::raw(format!(
            "チェック {}/{} 通過{}",
            s.counts.passed,
            s.counts.total,
            if by.is_empty() { String::new() } else { format!("（{}）", by.join("、")) }
        )));
    }
    let mut idx = 0usize;
    for step in &s.steps {
        lines.push(Line::raw(""));
        lines.push(Line::styled(format!("Step {}: {}", step.number, step.title), Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)));
        for c in &step.checks {
            let selected = app.focus == FocusPane::Detail && idx == app.selected_check;
            let (mark, color) = check_mark(c.status);
            let by = c
                .record
                .as_ref()
                .filter(|_| c.status != CheckStatus::Pending)
                .map(|r| format!("  (by: {})", r.by))
                .unwrap_or_default();
            let mode = if c.reasons.is_empty() { c.mode.as_str().to_string() } else { format!("{}:{}", c.mode.as_str(), c.reasons.join(",")) };
            let style = if selected { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() };
            lines.push(Line::from(vec![
                Span::styled(if selected { "▸ " } else { "  " }, style),
                Span::styled(mark, style.fg(color)),
                Span::styled(format!(" [{mode}] {}: {}", c.id, c.text), style),
                Span::styled(by, Style::default().fg(Color::DarkGray)),
            ]));
            idx += 1;
        }
    }
    lines
}

fn render_detail(frame: &mut Frame, app: &V2App, area: Rect) {
    let title = app.selected_scenario().map(|s| format!(" {} ", s.id)).unwrap_or_else(|| " Detail ".into());
    let detail = Paragraph::new(detail_lines(app))
        .block(Block::default().borders(Borders::ALL).border_style(border(app.focus == FocusPane::Detail)).title(title))
        .wrap(Wrap { trim: false })
        .scroll((app.detail_scroll, 0));
    frame.render_widget(detail, area);
}

fn render_footer(frame: &mut Frame, app: &V2App, area: Rect) {
    let help = match app.focus {
        FocusPane::List => "j/k: 選択  Tab: チェックへ  r: 再読込  q: 終了",
        FocusPane::Detail => "j/k: チェック  Space/x: 通過切替  !: 失敗  u: 未検証  J/K: スクロール  Tab: 一覧へ  q: 終了",
    };
    let text = match &app.status_message {
        Some(msg) => format!("{help}  |  {msg}"),
        None => help.to_string(),
    };
    frame.render_widget(Paragraph::new(text).style(Style::default().fg(Color::DarkGray)), area);
}
