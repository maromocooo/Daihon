use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};

const AGY_SKILL: &str =
    include_str!("../../integrations/agy/.agents/skills/daihon/SKILL.md");
const CODEX_SKILL: &str =
    include_str!("../../integrations/codex/.agents/skills/daihon/SKILL.md");
const CLAUDE_SKILL: &str =
    include_str!("../../integrations/claude/.claude/skills/daihon/SKILL.md");
const CLAUDE_CMD_STATUS: &str =
    include_str!("../../integrations/claude/.claude/commands/daihon-status.md");
const ALWAYS_ON_RULE: &str = include_str!("../../integrations/rules/scenario-first.md");

const RULE_START: &str = "<!-- daihon:start -->";
const RULE_END: &str = "<!-- daihon:end -->";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationTarget {
    Agy,
    Codex,
    Claude,
}

/// What `install_integration_with_options` writes besides the skill.
///
/// Lifecycle hooks (`daihon hook-event …`) are no longer installed: watching moved to Kantoku.
/// Hooks that older versions installed stay where they are and do nothing.
#[derive(Debug, Clone, Copy)]
pub struct InstallOptions {
    pub include_rules: bool,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self { include_rules: true }
    }
}

impl fmt::Display for IntegrationTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IntegrationTarget::Agy => f.write_str("agy"),
            IntegrationTarget::Codex => f.write_str("codex"),
            IntegrationTarget::Claude => f.write_str("claude"),
        }
    }
}

impl FromStr for IntegrationTarget {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "agy" => Ok(IntegrationTarget::Agy),
            "codex" => Ok(IntegrationTarget::Codex),
            "claude" => Ok(IntegrationTarget::Claude),
            other => Err(format!(
                "未対応の連携先 '{other}'（agy / codex / claude のいずれかを指定してください）"
            )),
        }
    }
}

/// Installs the skill and the always-on rule block into `target_project_dir`, preserving any
/// existing user rules.
pub fn install_integration(
    target: IntegrationTarget,
    target_project_dir: &Path,
) -> Result<Vec<PathBuf>> {
    install_integration_with_options(target, target_project_dir, InstallOptions::default())
}

pub fn install_integration_with_options(
    target: IntegrationTarget,
    target_project_dir: &Path,
    options: InstallOptions,
) -> Result<Vec<PathBuf>> {
    let files: Vec<(&str, &str)> = match target {
        IntegrationTarget::Agy => vec![(".agents/skills/daihon/SKILL.md", AGY_SKILL)],
        IntegrationTarget::Codex => {
            vec![(".agents/skills/daihon/SKILL.md", CODEX_SKILL)]
        }
        IntegrationTarget::Claude => vec![
            (".claude/skills/daihon/SKILL.md", CLAUDE_SKILL),
            (".claude/commands/daihon-status.md", CLAUDE_CMD_STATUS),
        ],
    };

    let mut written = Vec::new();
    for (rel_path, content) in files {
        let dest = target_project_dir.join(rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, content)
            .with_context(|| format!("連携ファイルの書き出しに失敗しました: {}", dest.display()))?;
        written.push(dest);
    }

    if options.include_rules {
        let rule_file = match target {
            IntegrationTarget::Agy | IntegrationTarget::Codex => {
                target_project_dir.join("AGENTS.md")
            }
            IntegrationTarget::Claude => target_project_dir.join("CLAUDE.md"),
        };
        upsert_managed_markdown_block(&rule_file, ALWAYS_ON_RULE)?;
        written.push(rule_file);
    }

    Ok(written)
}

/// Idempotently appends or updates the `<!-- daihon:start --> ... <!-- daihon:end -->`
/// managed block in an existing Markdown file without disturbing any other content.
pub fn upsert_managed_markdown_block(path: &Path, block: &str) -> Result<()> {
    let trimmed_block = block.trim();
    let updated = if path.exists() {
        let existing = fs::read_to_string(path)
            .with_context(|| format!("ルールファイルを読み込めません: {}", path.display()))?;
        if let (Some(start), Some(end)) = (existing.find(RULE_START), existing.find(RULE_END)) {
            let after_end = end + RULE_END.len();
            let before = &existing[..start];
            let after = existing[after_end..].trim_start_matches('\n');
            if after.is_empty() {
                format!("{before}{trimmed_block}\n")
            } else {
                format!("{before}{trimmed_block}\n\n{after}")
            }
        } else if existing.trim().is_empty() {
            format!("{trimmed_block}\n")
        } else if existing.ends_with('\n') {
            format!("{existing}\n{trimmed_block}\n")
        } else {
            format!("{existing}\n\n{trimmed_block}\n")
        }
    } else {
        format!("{trimmed_block}\n")
    };

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, updated)
        .with_context(|| format!("ルールファイルを書き込めません: {}", path.display()))?;
    Ok(())
}
