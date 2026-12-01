use std::fs;
use std::path::Path;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use daihon::tui::app::App;
use daihon::tui::render::render;
use tempfile::TempDir;

fn buffer_to_string(terminal: &Terminal<TestBackend>) -> String {
    terminal.backend().to_string()
}

#[test]
fn tui_distinguishes_passed_failed_ready_for_manual_and_pending_scenarios() {
    let dir = TempDir::new().unwrap();

    fs::write(
        dir.path().join("01-passed.md"),
        r#"---
id: all-passed
title: 全通シナリオ
priority: P1
status: passed
last_checked_at: 2026-11-25T10:00:00+09:00
last_checked_by: codex
---

## 概要
全部通った見本。

## ステップ

### Step 1: 完了ステップ
- status: passed

- [x] [auto] s1-c1: 正常終了する
"#,
    )
    .unwrap();

    fs::write(
        dir.path().join("02-failed.md"),
        r#"---
id: stopped-midway
title: 途中停止シナリオ
priority: P0
status: failed
last_checked_at: 2026-11-25T10:05:00+09:00
last_checked_by: codex
---

## 概要
Step 2 で止まった見本。

## ステップ

### Step 1: 準備
- status: passed

- [x] [auto] s1-c1: 初期化できる

### Step 2: 引き継ぎ
- status: failed
- failed_check: s2-c1

- [!] [auto] s2-c1: Ubuntu へ引き継げる
  - reason: handoff サブコマンドが未実装
"#,
    )
    .unwrap();

    fs::write(
        dir.path().join("03-wait.md"),
        r#"---
id: waiting-manual
title: 実機確認待ちシナリオ
priority: P2
status: ready_for_manual
---

## 概要
自動部分はすべて通過。

## ステップ

### Step 1: 実機確認
- status: ready_for_manual

- [x] [auto] s1-c1: 起動コマンド OK
- [ ] [manual] s1-c2: Rio 上で描画崩れがない
"#,
    )
    .unwrap();

    fs::write(
        dir.path().join("04-pending.md"),
        r#"---
id: not-yet-run
title: 未検証シナリオ
priority: P3
status: pending
---

## 概要
まだ一度も試していない見本。

## ステップ

### Step 1: 未実行
- status: pending

- [ ] [auto] s1-c1: 実行できる
"#,
    )
    .unwrap();

    let mut app = App::load(dir.path()).expect("App::load should succeed");
    // Priority sort puts P0 (stopped-midway) first.
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.id,
        "stopped-midway"
    );

    let backend = TestBackend::new(120, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| render(f, &app)).unwrap();

    let screen = buffer_to_string(&terminal);
    assert!(screen.contains("Scenarios (4)"), "ト書き0件時は Scenarios (4) のみ:\n{screen}");
    assert!(!screen.contains("Togaki ("), "ト書き0件時に Togaki 件数は出ないべき:\n{screen}");
    assert!(screen.contains("[FAIL]"), "FAIL バッジが表示されるべき:\n{screen}");
    assert!(screen.contains("[PASS]"), "PASS バッジが表示されるべき:\n{screen}");
    assert!(screen.contains("[WAIT]"), "WAIT バッジが表示されるべき:\n{screen}");
    assert!(screen.contains("[TODO]"), "TODO バッジが表示されるべき:\n{screen}");
    assert!(
        screen.contains("handoff サブコマンドが未実装"),
        "選択中シナリオの停止理由が表示されるべき:\n{screen}"
    );

    // Move selection to next scenario (P1: all-passed) and re-render.
    app.next();
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.id,
        "all-passed"
    );
    terminal.draw(|f| render(f, &app)).unwrap();
    let screen2 = buffer_to_string(&terminal);
    assert!(screen2.contains("all-passed"));
    assert!(screen2.contains("完了ステップ"));
}

#[test]
fn tui_renders_repository_sample_scenarios() {
    let app = App::load(Path::new("examples/scenarios")).expect("load sample scenarios");
    let backend = TestBackend::new(120, 32);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| render(f, &app)).unwrap();

    let screen = buffer_to_string(&terminal);
    assert!(
        screen.contains("Scenarios (2) / Togaki (1)"),
        "本筋シナリオ数とト書き数が分かれて表示されるべき:\n{screen}"
    );
    assert!(screen.contains("rio-herdr-cross-machine"));
    assert!(screen.contains("Step 2 [FAIL]"));
    assert!(screen.contains("[ト書き]"));
    assert!(screen.contains("[親待]"), "親が未通過のト書きは親待ちと出るべき:\n{screen}");
}

#[test]
fn tui_wraps_long_titles_and_cjk_detail_without_clipping_on_narrow_window() {
    let mut app = App::load(Path::new("examples/scenarios")).expect("load sample scenarios");
    // Select the 3rd item (sample-project-workflow) on a narrow 84x30 window (similar to user screenshot).
    app.next();
    app.next();
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.id,
        "sample-project-workflow"
    );

    let mut terminal = Terminal::new(TestBackend::new(84, 30)).unwrap();
    terminal.draw(|f| render(f, &app)).unwrap();

    let screen = buffer_to_string(&terminal);
    // Split rendered screen lines into left pane (before the 2nd `│` separator) and right pane.
    let mut left_compact = String::new();
    let mut right_compact = String::new();
    for row in screen.lines().take(29) {
        let parts: Vec<&str> = row.split('│').collect();
        if parts.len() >= 4 {
            for ch in parts[1].chars() {
                if !matches!(ch, ' ' | '─' | '┌' | '┐' | '└' | '┘') {
                    left_compact.push(ch);
                }
            }
            for ch in parts[3].chars() {
                if !matches!(ch, ' ' | '─' | '┌' | '┐' | '└' | '┘') {
                    right_compact.push(ch);
                }
            }
        }
    }

    // Left pane must wrap full titles instead of clipping at right edge!
    assert!(
        left_compact.contains("Rioからherdrを使い、MacStudioとUbuntuをまたいで開発を続ける"),
        "左ペインの1件目タイトル全文が見切れずに表示されるべき:\n{screen}"
    );
    assert!(
        left_compact.contains("再接続とホスト切替の遅延が500ms以内に収まる"),
        "左ペインのト書きタイトル全文が見切れずに表示されるべき:\n{screen}"
    );
    assert!(
        left_compact.contains("試験台CLIでセッション作成・引き継ぎ・再開の一連の流れが通る"),
        "左ペインの3件目タイトル全文が見切れずに表示されるべき:\n{screen}"
    );

    // Right pane Detail must show short non-clipped border title, full wrapped body title,
    // AND never drop CJK characters around inline backticks!
    assert!(
        screen.contains("[P1] Detail"),
        "右ペイン枠タイトルが簡潔で切れずに表示されるべき:\n{screen}"
    );
    assert!(
        right_compact.contains("試験台CLIでセッション作成・引き継ぎ・再開の一連の流れが通る"),
        "右ペイン詳細の先頭にシナリオタイトル全文が表示されるべき:\n{screen}"
    );
    assert!(
        right_compact.contains("3つのステップすべてをローカルコマンドで自動検証（`auto`）できるようにし、"),
        "右ペイン概要の CJK 折り返しで文字欠けが起きないべき:\n{screen}"
    );
    // Compact footer fits completely on 84 cols without cutting off `q:終了`!
    assert!(
        screen.contains("q:終了"),
        "狭い画面でもフッター末尾まで切れずに表示されるべき:\n{screen}"
    );
}

#[test]
fn tui_priority_change_updates_markdown_surgically_and_resorts_tree() {
    use daihon::model::Priority;

    let dir = TempDir::new().unwrap();
    let sc1 = dir.path().join("01-first.md");
    let sc2 = dir.path().join("02-second.md");

    fs::write(
        &sc1,
        r#"---
id: first-scenario
title: 最初のシナリオ
priority: P1
status: pending
custom_note: keep-me
---

## 概要
ここだけは絶対に書き換えないでほしい概要。

## ステップ

### Step 1: 確認
- status: pending

- [ ] [auto] s1-c1: 動くこと
"#,
    )
    .unwrap();

    fs::write(
        &sc2,
        r#"---
id: second-scenario
title: 二番目のシナリオ
priority: P2
status: pending
---

## 概要
二番目の概要。

## ステップ

### Step 1: 確認
- status: pending

- [ ] [auto] s1-c1: 動くこと
"#,
    )
    .unwrap();

    let mut app = App::load(dir.path()).unwrap();
    // Move selection to `second-scenario` (index 1, P2) and promote it to P0.
    app.next();
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.id,
        "second-scenario"
    );

    app.set_selected_priority(Priority::P0);

    // It should re-sort to index 0 and keep selection on `second-scenario`.
    assert_eq!(app.selected, 0);
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.id,
        "second-scenario"
    );
    assert_eq!(
        app.selected_scenario()
            .unwrap()
            .scenario
            .front_matter
            .priority,
        Priority::P0
    );

    // Now demote `first-scenario` to P3 and confirm surgical preservation of `custom_note` & overview.
    app.next();
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.id,
        "first-scenario"
    );
    app.set_selected_priority(Priority::P3);

    let saved = fs::read_to_string(&sc1).unwrap();
    assert!(saved.contains("priority: P3"), "priority が更新されるべき:\n{saved}");
    assert!(saved.contains("custom_note: keep-me"), "未知キーが保持されるべき:\n{saved}");
    assert!(
        saved.contains("ここだけは絶対に書き換えないでほしい概要。"),
        "概要が保持されるべき:\n{saved}"
    );
}

#[test]
fn tui_toggles_manual_checks_in_detail_pane_and_writes_back_to_markdown() {
    use daihon::model::ScenarioStatus;
    use daihon::tui::app::FocusPane;

    let dir = TempDir::new().unwrap();
    let scenarios_dir = dir.path().join("scenarios");
    let state_dir = dir.path().join(".daihon");
    fs::create_dir_all(&scenarios_dir).unwrap();

    let sc_path = scenarios_dir.join("01-manual-demo.md");
    fs::write(
        &sc_path,
        r#"---
id: manual-demo
title: 実機確認デモ
priority: P0
status: ready_for_manual
---

## 概要
自動テスト通過後の手動確認デモ。

## ステップ

### Step 1: 起動と見た目
- status: ready_for_manual

- [x] [auto] s1-c1: ビルド成功
- [ ] [manual] s1-c2: 実機で見た目に崩れがない
"#,
    )
    .unwrap();

    let mut app = App::load(&scenarios_dir).unwrap();

    // #10: Jump directly to first unpassed [manual] check (`s1-c2`, index 1).
    app.focus_manual_checks();
    assert_eq!(app.focus, FocusPane::Detail);
    assert_eq!(app.selected_check, 1);

    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|f| render(f, &app)).unwrap();
    let before = buffer_to_string(&terminal);
    assert!(
        before.contains("▸ [ ] [manual] s1-c2:"),
        "選択中の manual チェックに ▸ カーソルが出るべき:\n{before}"
    );

    // Toggle selected [manual] check -> Passed -> whole scenario transitions to Passed (no notification: Kantoku's job).
    app.toggle_selected_check_passed();
    assert_eq!(
        app.selected_scenario().unwrap().scenario.front_matter.status,
        ScenarioStatus::Passed
    );
    let saved = fs::read_to_string(&sc_path).unwrap();
    assert!(saved.contains("- [x] [manual] s1-c2:"));
    assert!(!state_dir.join("notifications.jsonl").exists());
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

#[test]
fn tui_v2_shows_progress_and_records_manual_checks_as_human() {
    use daihon::tui::app::FocusPane;
    use daihon::tui::v2::{V2App, render as render_v2};
    use daihon_core::state::RecordState;

    let tmp = TempDir::new().unwrap();
    copy_dir(Path::new("examples/v2"), tmp.path());
    let mut app = V2App::open(tmp.path()).unwrap();

    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    terminal.draw(|f| render_v2(f, &app)).unwrap();
    let screen = buffer_to_string(&terminal);
    for expected in ["作業中", "止まっている", "人の確認待ち", "詳細なし", "見送り", "session-start", "[待ち]"] {
        assert!(screen.contains(expected), "{expected}:\n{screen}");
    }

    // done-notify: Tab jumps to the first [manual] check that has not passed.
    app.selected = app.report.scenarios.iter().position(|s| s.id == "done-notify").unwrap();
    app.toggle_focus();
    assert_eq!(app.focus, FocusPane::Detail);
    let check = app.selected_check().unwrap();
    assert_eq!(check.mode, daihon_core::Mode::Manual);
    let check_id = check.id.clone();
    terminal.draw(|f| render_v2(f, &app)).unwrap();
    let screen = buffer_to_string(&terminal);
    assert!(screen.contains("▸ [ ] [manual:") && screen.contains(&check_id), "{screen}");

    app.toggle_selected_passed();
    let state = fs::read_to_string(tmp.path().join("daihon/state/scenarios/done-notify.json")).unwrap();
    assert!(state.contains("\"by\": \"human\""), "{state}");
    assert!(app.status_message.as_deref().unwrap_or("").contains("記録しました"), "{:?}", app.status_message);

    // [auto] checks are not recorded from the TUI.
    app.selected_check = app.checks().iter().position(|c| c.mode == daihon_core::Mode::Auto).unwrap();
    let before = fs::read_to_string(tmp.path().join("daihon/state/scenarios/done-notify.json")).unwrap();
    app.record_selected(RecordState::Failed);
    assert!(app.status_message.as_deref().unwrap_or("").contains("Kantoku"));
    assert_eq!(before, fs::read_to_string(tmp.path().join("daihon/state/scenarios/done-notify.json")).unwrap());
}
