use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::model::scenario::{CheckState, Priority, ScenarioStatus, VerifyMode};
use crate::model::store::{
    LoadedScenario, TreeEntry, load_scenarios_tree, order_as_tree, save_updated_scenario,
};
use crate::v1::record_manual_check;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    List,
    Detail,
}

#[derive(Debug, Clone, Default)]
pub struct ChildrenSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub pending: usize,
}

#[derive(Debug, Clone)]
pub struct App {
    pub dir: PathBuf,
    pub entries: Vec<TreeEntry>,
    pub selected: usize,
    pub selected_check: usize,
    pub detail_scroll: u16,
    pub focus: FocusPane,
    pub status_message: Option<String>,
}

impl App {
    pub fn load(dir: &Path) -> Result<Self> {
        let entries = load_scenarios_tree(dir)?;
        Ok(Self::from_entries(dir.to_path_buf(), entries))
    }

    pub fn from_scenarios(dir: PathBuf, scenarios: Vec<LoadedScenario>) -> Self {
        Self::from_entries(dir, order_as_tree(scenarios))
    }

    fn from_entries(dir: PathBuf, entries: Vec<TreeEntry>) -> Self {
        Self {
            dir,
            entries,
            selected: 0,
            selected_check: 0,
            detail_scroll: 0,
            focus: FocusPane::List,
            status_message: None,
        }
    }

    pub fn reload(&mut self) {
        self.reload_and_select(None);
    }

    pub fn reload_and_select(&mut self, select_id: Option<&str>) {
        match load_scenarios_tree(&self.dir) {
            Ok(entries) => {
                let target_id = select_id.map(ToOwned::to_owned).or_else(|| {
                    self.selected_scenario()
                        .map(|s| s.scenario.front_matter.id.clone())
                });
                self.entries = entries;
                if let Some(id) = target_id
                    && let Some(pos) = self
                        .entries
                        .iter()
                        .position(|e| e.loaded.scenario.front_matter.id == id)
                {
                    self.selected = pos;
                } else if self.selected >= self.entries.len() {
                    self.selected = self.entries.len().saturating_sub(1);
                }
                let total_checks = self.total_checks_in_selected();
                if total_checks == 0 {
                    self.selected_check = 0;
                } else if self.selected_check >= total_checks {
                    self.selected_check = total_checks - 1;
                }
                self.detail_scroll = 0;
                if select_id.is_none() {
                    let (scenarios, togakis) = self.counts();
                    self.status_message = if togakis > 0 {
                        Some(format!(
                            "再読込完了 (シナリオ {scenarios} / ト書き {togakis})"
                        ))
                    } else {
                        Some(format!("再読込完了 (シナリオ {scenarios})"))
                    };
                }
            }
            Err(err) => {
                self.status_message = Some(format!("読込エラー: {err}"));
            }
        }
    }

    /// Returns `(root_scenario_count, togaki_count)`.
    pub fn counts(&self) -> (usize, usize) {
        let togaki = self
            .entries
            .iter()
            .filter(|e| e.loaded.scenario.is_togaki())
            .count();
        (self.entries.len().saturating_sub(togaki), togaki)
    }

    /// Surgically updates the selected scenario/Togaki's priority on disk and re-sorts the tree.
    pub fn set_selected_priority(&mut self, new_priority: Priority) {
        let Some(selected) = self.selected_scenario().cloned() else {
            return;
        };
        let id = selected.scenario.front_matter.id.clone();
        if selected.scenario.front_matter.priority == new_priority {
            self.status_message = Some(format!("{id} はすでに {new_priority} です"));
            return;
        }
        let mut updated = selected.scenario;
        updated.front_matter.priority = new_priority;
        match save_updated_scenario(&selected.path, &updated) {
            Ok(()) => {
                self.reload_and_select(Some(&id));
                self.status_message = Some(format!("優先度を変更しました: {id} -> {new_priority}"));
            }
            Err(err) => {
                self.status_message = Some(format!("優先度変更エラー: {err}"));
            }
        }
    }

    pub fn selected_entry(&self) -> Option<&TreeEntry> {
        self.entries.get(self.selected)
    }

    pub fn selected_scenario(&self) -> Option<&LoadedScenario> {
        self.entries.get(self.selected).map(|e| &e.loaded)
    }

    pub fn total_checks_in_selected(&self) -> usize {
        self.selected_scenario()
            .map(|s| s.scenario.steps.iter().map(|st| st.checks.len()).sum())
            .unwrap_or(0)
    }

    pub fn selected_check_info(&self) -> Option<(String, VerifyMode, CheckState)> {
        let sc = &self.selected_scenario()?.scenario;
        sc.steps
            .iter()
            .flat_map(|st| st.checks.iter())
            .nth(self.selected_check)
            .map(|c| (c.id.clone(), c.mode, c.state))
    }

    /// Switches focus directly to Detail pane and positions the check cursor on the first
    /// `[manual]` check item (or check 0 if none exist).
    pub fn focus_manual_checks(&mut self) {
        if self.selected_scenario().is_none() {
            return;
        }
        self.focus = FocusPane::Detail;
        if let Some(sc) = self.selected_scenario().map(|s| &s.scenario)
            && let Some(pos) = sc
                .steps
                .iter()
                .flat_map(|st| st.checks.iter())
                .position(|c| c.mode == VerifyMode::Manual && c.state != CheckState::Passed)
                .or_else(|| {
                    sc.steps
                        .iter()
                        .flat_map(|st| st.checks.iter())
                        .position(|c| c.mode == VerifyMode::Manual)
                })
        {
            self.selected_check = pos;
        }
    }

    /// Toggles the currently highlighted check in Detail pane (`Passed` <-> `Pending`),
    /// persisting surgically to Markdown.
    pub fn toggle_selected_check_passed(&mut self) {
        let Some((_, _, current_state)) = self.selected_check_info() else {
            return;
        };
        let next_state = if current_state == CheckState::Passed {
            CheckState::Pending
        } else {
            CheckState::Passed
        };
        self.set_selected_check_state(next_state);
    }

    pub fn set_selected_check_state(&mut self, new_state: CheckState) {
        let Some(selected) = self.selected_scenario().cloned() else {
            return;
        };
        let Some((check_id, _, _)) = self.selected_check_info() else {
            return;
        };
        let scenario_id = selected.scenario.front_matter.id.clone();
        let kept_check_idx = self.selected_check;
        match record_manual_check(&selected.path, &check_id, new_state, None) {
            Ok(updated) => {
                self.reload_and_select(Some(&scenario_id));
                let max_idx = self.total_checks_in_selected().saturating_sub(1);
                self.selected_check = kept_check_idx.min(max_idx);
                self.status_message = Some(format!(
                    "チェック更新: {scenario_id}/{check_id} -> [{}] (全体: {})",
                    new_state.marker(),
                    updated.front_matter.status
                ));
            }
            Err(err) => {
                self.status_message = Some(format!("チェック更新エラー: {err}"));
            }
        }
    }

    pub fn scroll_detail_down(&mut self) {
        self.detail_scroll = self.detail_scroll.saturating_add(3);
    }

    pub fn scroll_detail_up(&mut self) {
        self.detail_scroll = self.detail_scroll.saturating_sub(3);
    }

    pub fn children_summary_for(&self, parent_id: &str) -> ChildrenSummary {
        let mut summary = ChildrenSummary::default();
        for entry in &self.entries {
            if entry.loaded.scenario.front_matter.parent.as_deref() == Some(parent_id) {
                summary.total += 1;
                match entry.loaded.scenario.front_matter.status {
                    ScenarioStatus::Passed | ScenarioStatus::ReadyForManual => summary.passed += 1,
                    ScenarioStatus::Failed => summary.failed += 1,
                    ScenarioStatus::Pending | ScenarioStatus::InProgress => summary.pending += 1,
                }
            }
        }
        summary
    }

    pub fn next(&mut self) {
        match self.focus {
            FocusPane::List => {
                if !self.entries.is_empty() {
                    self.selected = (self.selected + 1) % self.entries.len();
                    self.selected_check = 0;
                    self.detail_scroll = 0;
                }
            }
            FocusPane::Detail => {
                let total = self.total_checks_in_selected();
                if total > 0 {
                    self.selected_check = (self.selected_check + 1) % total;
                } else {
                    self.detail_scroll = self.detail_scroll.saturating_add(1);
                }
            }
        }
    }

    pub fn previous(&mut self) {
        match self.focus {
            FocusPane::List => {
                if !self.entries.is_empty() {
                    if self.selected == 0 {
                        self.selected = self.entries.len() - 1;
                    } else {
                        self.selected -= 1;
                    }
                    self.selected_check = 0;
                    self.detail_scroll = 0;
                }
            }
            FocusPane::Detail => {
                let total = self.total_checks_in_selected();
                if total > 0 {
                    if self.selected_check == 0 {
                        self.selected_check = total - 1;
                    } else {
                        self.selected_check -= 1;
                    }
                } else {
                    self.detail_scroll = self.detail_scroll.saturating_sub(1);
                }
            }
        }
    }

    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            FocusPane::List => {
                // Default to first unpassed [manual] check if any when entering Detail pane.
                if let Some(sc) = self.selected_scenario().map(|s| &s.scenario)
                    && let Some(pos) = sc
                        .steps
                        .iter()
                        .flat_map(|st| st.checks.iter())
                        .position(|c| c.mode == VerifyMode::Manual && c.state != CheckState::Passed)
                {
                    self.selected_check = pos;
                }
                FocusPane::Detail
            }
            FocusPane::Detail => FocusPane::List,
        };
    }
}
