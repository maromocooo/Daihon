use std::fs;

use daihon::integrations::{
    InstallOptions, IntegrationTarget, install_integration, install_integration_with_options,
};
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn install_integrations_merges_rules_and_hooks_safely_and_idempotently() {
    // 1. agy: preserves existing AGENTS.md and existing .agents/hooks.json entries!
    let agy_dir = TempDir::new().unwrap();
    fs::write(agy_dir.path().join("AGENTS.md"), "# 既存プロジェクトルール\n- そのまま残ること\n")
        .unwrap();
    fs::create_dir_all(agy_dir.path().join(".agents")).unwrap();
    fs::write(
        agy_dir.path().join(".agents/hooks.json"),
        r#"{"existing-lint": {"PostToolUse": []}}"#,
    )
    .unwrap();

    let agy_files = install_integration(IntegrationTarget::Agy, agy_dir.path()).unwrap();
    assert_eq!(agy_files.len(), 3); // SKILL.md + AGENTS.md + .agents/hooks.json

    let agents_md = fs::read_to_string(agy_dir.path().join("AGENTS.md")).unwrap();
    assert!(agents_md.contains("# 既存プロジェクトルール"));
    assert!(agents_md.contains("<!-- daihon:start -->"));
    assert!(agents_md.contains("NEXT_TASK.md"));

    // Re-running install must be idempotent (only 1 managed block).
    install_integration(IntegrationTarget::Agy, agy_dir.path()).unwrap();
    let agents_md_again = fs::read_to_string(agy_dir.path().join("AGENTS.md")).unwrap();
    assert_eq!(
        agents_md_again.matches("<!-- daihon:start -->").count(),
        1
    );

    let hooks_json: Value =
        serde_json::from_str(&fs::read_to_string(agy_dir.path().join(".agents/hooks.json")).unwrap())
            .unwrap();
    assert!(hooks_json.get("existing-lint").is_some());
    assert!(hooks_json["daihon"]["SessionStart"].is_array());
    assert!(hooks_json["daihon"]["Stop"].is_array());

    // 2. codex: installs skill + AGENTS.md rule (respecting --no-rules too).
    let codex_dir = TempDir::new().unwrap();
    let codex_files = install_integration_with_options(
        IntegrationTarget::Codex,
        codex_dir.path(),
        InstallOptions {
            include_rules: false,
            include_hooks: false,
        },
    )
    .unwrap();
    assert_eq!(codex_files.len(), 1);
    assert!(!codex_dir.path().join("AGENTS.md").exists());

    // 3. claude: preserves existing CLAUDE.md and .claude/settings.json keys & hooks!
    let claude_dir = TempDir::new().unwrap();
    fs::write(claude_dir.path().join("CLAUDE.md"), "# 既存 CLAUDE ルール\n").unwrap();
    fs::create_dir_all(claude_dir.path().join(".claude")).unwrap();
    fs::write(
        claude_dir.path().join(".claude/settings.json"),
        r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo existing"}]}]}}"#,
    )
    .unwrap();

    let claude_files = install_integration(IntegrationTarget::Claude, claude_dir.path()).unwrap();
    assert_eq!(claude_files.len(), 7); // skill + 4 commands + CLAUDE.md + settings.json

    let claude_md = fs::read_to_string(claude_dir.path().join("CLAUDE.md")).unwrap();
    assert!(claude_md.contains("# 既存 CLAUDE ルール"));
    assert!(claude_md.contains("<!-- daihon:start -->"));

    install_integration(IntegrationTarget::Claude, claude_dir.path()).unwrap();
    let settings: Value = serde_json::from_str(
        &fs::read_to_string(claude_dir.path().join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["model"], "opus");
    assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(
        settings["hooks"]["SessionStart"].as_array().unwrap().len(),
        1
    );
}
