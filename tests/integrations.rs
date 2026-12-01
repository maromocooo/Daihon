use std::fs;

use daihon::integrations::{
    InstallOptions, IntegrationTarget, install_integration, install_integration_with_options,
};
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn install_integrations_merges_rules_safely_and_idempotently_without_hooks() {
    // 1. agy: preserves existing AGENTS.md and leaves .agents/hooks.json alone.
    let agy_dir = TempDir::new().unwrap();
    fs::write(agy_dir.path().join("AGENTS.md"), "# 既存プロジェクトルール\n- そのまま残ること\n")
        .unwrap();
    fs::create_dir_all(agy_dir.path().join(".agents")).unwrap();
    let existing_hooks = r#"{"existing-lint": {"PostToolUse": []}}"#;
    fs::write(agy_dir.path().join(".agents/hooks.json"), existing_hooks).unwrap();

    let agy_files = install_integration(IntegrationTarget::Agy, agy_dir.path()).unwrap();
    assert_eq!(agy_files.len(), 2); // SKILL.md + AGENTS.md

    let agents_md = fs::read_to_string(agy_dir.path().join("AGENTS.md")).unwrap();
    assert!(agents_md.contains("# 既存プロジェクトルール"));
    assert!(agents_md.contains("<!-- daihon:start -->"));
    // The new division of roles.
    assert!(agents_md.contains("daihon status") && agents_md.contains("daihon context"));
    assert!(agents_md.contains("kantoku watch") && agents_md.contains("sakka"));
    assert!(agents_md.contains("台本には書き込まない"));
    assert!(!agents_md.contains("daihon watch") && !agents_md.contains("daihon register"));

    // Re-running install must be idempotent (only 1 managed block).
    install_integration(IntegrationTarget::Agy, agy_dir.path()).unwrap();
    let agents_md_again = fs::read_to_string(agy_dir.path().join("AGENTS.md")).unwrap();
    assert_eq!(agents_md_again.matches("<!-- daihon:start -->").count(), 1);
    assert_eq!(fs::read_to_string(agy_dir.path().join(".agents/hooks.json")).unwrap(), existing_hooks);

    let skill = fs::read_to_string(agy_dir.path().join(".agents/skills/daihon/SKILL.md")).unwrap();
    assert!(skill.contains("daihon status") && skill.contains("sakka") && skill.contains("kantoku watch"));

    // 2. codex: installs skill only with --no-rules.
    let codex_dir = TempDir::new().unwrap();
    let codex_files = install_integration_with_options(
        IntegrationTarget::Codex,
        codex_dir.path(),
        InstallOptions { include_rules: false },
    )
    .unwrap();
    assert_eq!(codex_files.len(), 1);
    assert!(!codex_dir.path().join("AGENTS.md").exists());

    // 3. claude: preserves CLAUDE.md, adds no lifecycle hooks to .claude/settings.json.
    let claude_dir = TempDir::new().unwrap();
    fs::write(claude_dir.path().join("CLAUDE.md"), "# 既存 CLAUDE ルール\n").unwrap();
    fs::create_dir_all(claude_dir.path().join(".claude")).unwrap();
    let settings_before = r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo existing"}]}]}}"#;
    fs::write(claude_dir.path().join(".claude/settings.json"), settings_before).unwrap();

    let claude_files = install_integration(IntegrationTarget::Claude, claude_dir.path()).unwrap();
    assert_eq!(claude_files.len(), 3); // skill + status command + CLAUDE.md
    assert!(!claude_dir.path().join(".claude/commands/daihon-register.md").exists());
    assert!(!claude_dir.path().join(".claude/commands/daihon-watch.md").exists());

    let claude_md = fs::read_to_string(claude_dir.path().join("CLAUDE.md")).unwrap();
    assert!(claude_md.contains("# 既存 CLAUDE ルール"));
    assert!(claude_md.contains("<!-- daihon:start -->"));

    let settings: Value = serde_json::from_str(
        &fs::read_to_string(claude_dir.path().join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings, serde_json::from_str::<Value>(settings_before).unwrap());
}

#[test]
fn cli_init_integration_accepts_old_no_hooks_flag() {
    let dir = TempDir::new().unwrap();
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_daihon"))
        .args(["--workdir", &dir.path().to_string_lossy(), "init-integration", "claude", "--no-hooks"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(dir.path().join(".claude/skills/daihon/SKILL.md").is_file());
    assert!(!dir.path().join(".claude/settings.json").exists());
}
