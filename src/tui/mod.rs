pub mod app;
pub mod render;

use std::io;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::config::HarnessConfig;
use crate::model::{CheckState, Priority};
use crate::tui::app::{App, FocusPane};

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

/// Launches the interactive minimal scenario TUI for `scenarios_dir`: browse the script and
/// its progress, and record what a human verified on a real device (no registration screens;
/// writing scenarios belongs to Sakka).
pub fn run_tui(workdir: &Path, scenarios_dir: &Path, config: &HarnessConfig) -> Result<()> {
    let state_dir = config.resolve_state_dir(workdir);
    let mut app = App::load_with_config(
        scenarios_dir,
        &state_dir,
        config.drift.clone(),
        config.notify.clone(),
    )?;

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let _guard = TerminalGuard;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    loop {
        terminal.draw(|frame| render::render(frame, &app))?;

        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
        {
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                break;
            }
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Down | KeyCode::Char('j') => app.next(),
                KeyCode::Up | KeyCode::Char('k') => app.previous(),
                KeyCode::Tab => app.toggle_focus(),
                KeyCode::Char('r') => app.reload(),
                KeyCode::Char('m') if app.focus == FocusPane::List => app.focus_manual_checks(),
                KeyCode::Char(' ') | KeyCode::Char('x') if app.focus == FocusPane::Detail => {
                    app.toggle_selected_check_passed();
                }
                KeyCode::Char('!') if app.focus == FocusPane::Detail => {
                    app.set_selected_check_state(CheckState::Failed);
                }
                KeyCode::Char('u') if app.focus == FocusPane::Detail => {
                    app.set_selected_check_state(CheckState::Pending);
                }
                KeyCode::PageDown | KeyCode::Char('J') if app.focus == FocusPane::Detail => {
                    app.scroll_detail_down();
                }
                KeyCode::PageUp | KeyCode::Char('K') if app.focus == FocusPane::Detail => {
                    app.scroll_detail_up();
                }
                KeyCode::Char('0') => app.set_selected_priority(Priority::P0),
                KeyCode::Char('1') => app.set_selected_priority(Priority::P1),
                KeyCode::Char('2') => app.set_selected_priority(Priority::P2),
                KeyCode::Char('3') => app.set_selected_priority(Priority::P3),
                _ => {}
            }
        }
    }

    Ok(())
}
