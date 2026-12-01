//! v1 scripts (`scenarios/*.md`): recording what a person verified, and the short brief for
//! a coding agent. Watching, notifications and fix loops moved to Kantoku.

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use chrono::Local;

use crate::model::{
    CheckState, Scenario, ScenarioStatus, StepStatus, load_scenarios_tree, save_updated_scenario,
    validate_file,
};

/// Writes a human check result back into a v1 scenario file (`[x]` / `[!]` / `[ ]`), recomputes
/// the step and scenario statuses, and returns the updated scenario. No notification is sent:
/// notices are Kantoku's job.
pub fn record_manual_check(
    scenario_path: &Path,
    check_id: &str,
    new_state: CheckState,
    reason: Option<String>,
) -> Result<Scenario> {
    let mut scenario = validate_file(scenario_path).map_err(|issues| {
        let details = issues
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n  ");
        anyhow!("シナリオ形式エラー:\n  {details}")
    })?;

    let mut found = false;
    for step in &mut scenario.steps {
        for check in &mut step.checks {
            if check.id == check_id {
                check.state = new_state;
                check.reason = match new_state {
                    CheckState::Failed => Some(
                        reason
                            .clone()
                            .unwrap_or_else(|| "手動確認で NG となりました".to_string()),
                    ),
                    CheckState::Passed | CheckState::Pending => None,
                };
                found = true;
            }
        }
    }
    if !found {
        bail!(
            "チェック項目 ID `{check_id}` がシナリオ `{}` 内に見つかりません",
            scenario.front_matter.id
        );
    }

    scenario.recompute_statuses();
    scenario.front_matter.last_checked_at = Some(Local::now().to_rfc3339());
    scenario.front_matter.last_checked_by = Some("manual".to_string());
    // A scenario that is no longer passing may be notified again later (by Kantoku).
    if matches!(
        scenario.front_matter.status,
        ScenarioStatus::Failed | ScenarioStatus::Pending | ScenarioStatus::InProgress
    ) {
        scenario.front_matter.notified_pass_at = None;
    }

    save_updated_scenario(scenario_path, &scenario)?;
    Ok(scenario)
}

/// A concise brief of the v1 scenarios for a coding agent (`daihon context`). Empty when there
/// are no scenarios yet.
pub fn render_agent_context(scenarios_dir: &Path) -> Result<String> {
    let tree = load_scenarios_tree(scenarios_dir)?;
    if tree.is_empty() {
        return Ok(String::new());
    }

    let mut lines = vec!["[daihon] 現在の登録シナリオ・ト書き状況（優先度・親子順）:".to_string()];
    let mut any_failed = false;

    for entry in tree.iter().take(8) {
        let sc = &entry.loaded.scenario;
        let prefix = if entry.depth > 0 {
            let branch = if entry.is_last_sibling { "└─" } else { "├─" };
            format!("{} {branch} [ト書き] ", "  ".repeat(entry.depth))
        } else {
            "- ".to_string()
        };
        let blocked_note = match &entry.blocked_by_parent {
            Some(pid) => format!(" (親待ち: {pid})"),
            None => String::new(),
        };
        let stop_info = if entry.blocked_by_parent.is_none()
            && sc.front_matter.status == ScenarioStatus::Failed
        {
            any_failed = true;
            sc.steps
                .iter()
                .find(|s| s.status == StepStatus::Failed)
                .map(|s| {
                    format!(
                        " (停止: Step {} / {})",
                        s.number,
                        s.failed_check.as_deref().unwrap_or("-")
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        lines.push(format!(
            "{prefix}[{}] {} `{}`: {}{blocked_note}{stop_info}",
            sc.front_matter.priority, sc.front_matter.status, sc.front_matter.id, sc.front_matter.title,
        ));
    }

    if any_failed {
        lines.push(String::new());
        lines.push(
            "方針: 単体パーツより最優先シナリオ（親→ト書き順）の停止ステップ解消を優先してください。台本には書き込まず、進み具合は `daihon status` で確かめてください。"
                .to_string(),
        );
    }

    Ok(lines.join("\n"))
}
