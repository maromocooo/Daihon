//! `daihon` CLI の v2 対応（validate・status・check・approve・diff・spec・migrate・init）のテスト。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_daihon")
}

fn run(dir: &Path, args: &[&str]) -> Output {
    // 呼んだ側（Kantoku の修正ループなど）から引き継いだ目印で、移ったコマンドの断り方が変わらないようにする。
    Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env_remove("DAIHON_AGENT")
        .env_remove("DAIHON_INTERNAL_RUN")
        .output()
        .expect("run daihon")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), &dest).unwrap();
        }
    }
}

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples")
}

fn temp_v2() -> TempDir {
    let tmp = TempDir::new().unwrap();
    copy_dir(&examples().join("v2"), tmp.path());
    tmp
}

#[test]
fn validate_and_status_on_examples_v2() {
    let tmp = temp_v2();
    let o = run(tmp.path(), &["validate"]);
    assert!(o.status.success(), "{}", stdout(&o));
    assert!(stdout(&o).contains("エラー 0 件、警告 2 件"), "{}", stdout(&o));
    // パスを指定しても v2 として検証する（ファイルならそのファイルの指摘だけ）。
    let o = run(tmp.path(), &["validate", "daihon/scenarios.md"]);
    assert!(stdout(&o).contains("V2-LIST-RISK-NOSPIKE") && !stdout(&o).contains("V2-STATE-SCRIPT"), "{}", stdout(&o));

    let o = run(tmp.path(), &["status"]);
    let text = stdout(&o);
    assert!(text.contains("session-start  作業中"), "{text}");
    assert!(text.contains("hotkey-resume  未検証  @solo-dev"), "{text}");
    assert!(text.contains("依存待ち: spike:global-hotkey"), "{text}");
    assert!(text.find("\n見送り\n").unwrap() < text.find("\nペルソナ\n").unwrap(), "{text}");
    assert!(text.contains("two-machine-dev  2 台のマシンを行き来する人  — 承認後に変更あり"), "{text}");

    let o = run(tmp.path(), &["status", "--json"]);
    let json: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let dn = json["scenarios"].as_array().unwrap().iter().find(|s| s["id"] == "done-notify").unwrap();
    let s1 = &dn["steps"][0]["checks"];
    assert_eq!(s1[1]["record"]["evidence"]["script"], "daihon/state/scripts/done-notify/s1-c2.sh");
    assert_eq!(s1[2]["record"]["evidence"]["probability"], 0.97);
    assert_eq!(s1[0]["foundation"]["by"], "human");
}

#[test]
fn agent_mark_refuses_check_and_approve() {
    let tmp = temp_v2();
    let state_dir = tmp.path().join("daihon/state");
    let snapshot = |d: &Path| {
        let mut v: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let mut stack = vec![d.to_path_buf()];
        while let Some(p) = stack.pop() {
            for e in std::fs::read_dir(&p).unwrap() {
                let e = e.unwrap().path();
                if e.is_dir() { stack.push(e) } else { v.push((e.clone(), std::fs::read(&e).unwrap())) }
            }
        }
        v.sort();
        v
    };
    let before = snapshot(&state_dir);
    let marked = |args: &[&str]| {
        Command::new(bin()).args(args).current_dir(tmp.path()).env("DAIHON_AGENT", "kantoku-developer").output().unwrap()
    };
    for args in [&["check", "done-notify", "s2-c2", "--pass"][..], &["approve", "persona", "two-machine-dev"]] {
        let o = marked(args);
        assert!(!o.status.success(), "{args:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("開発役") && err.contains("DAIHON_AGENT"), "{err}");
    }
    assert!(before == snapshot(&state_dir), "目印のある環境からは状態を変えない");
    // 空の目印は目印なし
    let o = Command::new(bin()).args(["check", "done-notify", "s2-c2", "--pass"]).current_dir(tmp.path()).env("DAIHON_AGENT", "").output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn human_records_are_noted_in_the_git_dir() {
    let tmp = temp_v2();
    assert!(Command::new("git").arg("-C").arg(tmp.path()).args(["init", "-q"]).status().unwrap().success());
    let o = run(tmp.path(), &["check", "done-notify", "s2-c2", "--fail", "--reason", "本文の文字が小さい"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let state = tmp.path().join("daihon/state/scenarios/done-notify.json");
    let log = daihon_core::human_log::human_log_path(&state).unwrap();
    assert!(log.starts_with(std::fs::canonicalize(tmp.path().join(".git")).unwrap()), "{}", log.display());
    assert_eq!(daihon_core::human_log::human_written(&log, 0, &[state.clone()]), vec![state.clone()]);
    assert!(run(tmp.path(), &["approve", "persona", "two-machine-dev"]).status.success());
    let approvals = tmp.path().join("daihon/state/approvals.json");
    assert_eq!(daihon_core::human_log::human_written(&log, 0, &[approvals.clone()]), vec![approvals]);
    // 直接書き換えたものは人の記録にならない
    std::fs::write(&state, "{}\n").unwrap();
    assert!(daihon_core::human_log::human_written(&log, 0, &[state]).is_empty());
}

#[test]
fn check_approve_and_refusals_on_v2() {
    let tmp = temp_v2();
    let o = run(tmp.path(), &["check", "done-notify", "s2-c2", "--pass", "--device", "内蔵ディスプレイ"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let state = std::fs::read_to_string(tmp.path().join("daihon/state/scenarios/done-notify.json")).unwrap();
    assert!(state.contains("\"by\": \"human\"") && state.contains("内蔵ディスプレイ"));
    // manual の [foundation] でないチェックの土台確認は断る。
    assert!(!run(tmp.path(), &["check", "done-notify", "s2-c2", "--foundation", "--pass"]).status.success());
    // 先行調査。
    let o = run(tmp.path(), &["check", "spike", "global-hotkey", "--no-go", "--reason", "Wayland で受け取れない"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(tmp.path().join("daihon/state/spikes/global-hotkey.json").is_file());
    // 満たせなかった合格条件がないので、NOUNMET の警告が出る。
    assert!(stdout(&run(tmp.path(), &["validate"])).contains("V2-STATE-SPIKE-NOUNMET"));
    // 仮想テストの穴つきの失敗。
    let o = run(tmp.path(), &["check", "done-notify", "s1-c1", "--fail", "--reason", "実機では音が鳴らない", "--gap", "s1-c2"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(std::fs::read_to_string(tmp.path().join("daihon/state/scenarios/done-notify.json")).unwrap().contains("virtual_gaps"));

    let before = std::fs::read_to_string(tmp.path().join("daihon/state/approvals.json")).unwrap();
    let o = run(tmp.path(), &["approve", "persona", "nobody"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("nobody"));
    assert_eq!(before, std::fs::read_to_string(tmp.path().join("daihon/state/approvals.json")).unwrap());
    assert!(run(tmp.path(), &["approve", "persona", "two-machine-dev"]).status.success());
    assert!(stdout(&run(tmp.path(), &["status"])).contains("two-machine-dev  2 台のマシンを行き来する人  — 承認済み"));

    for cmd in [&["watch"][..], &["fix"]] {
        let o = run(tmp.path(), cmd);
        assert!(!o.status.success());
        assert!(String::from_utf8_lossy(&o.stderr).contains("Kantoku"), "{cmd:?}");
    }
    for cmd in [&["register", "x", "--yes"][..], &["togaki", "x"]] {
        let o = run(tmp.path(), cmd);
        assert_eq!(o.status.code(), Some(2), "{cmd:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("sakka add"), "{cmd:?}");
    }
    let ctx = stdout(&run(tmp.path(), &["context", "--scenario", "session-start", "--for", "yakusha"]));
    assert!(ctx.contains("ひとりで開発する人") && !ctx.contains("sample-cli init"), "{ctx}");
    assert!(stdout(&run(tmp.path(), &["spec"])).contains("# 台本の形式仕様（v1・v2）"));
}

#[test]
fn diff_against_git_ref() {
    let tmp = temp_v2();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(tmp.path())
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);
    let o = run(tmp.path(), &["diff", "--since", "HEAD"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("変更なし"), "{}", stdout(&o));
    let list = tmp.path().join("daihon/scenarios.md");
    let text = std::fs::read_to_string(&list).unwrap();
    std::fs::write(&list, text.replace("## 見送り", "- `session-rename` [P3] @solo-dev: セッションの名前を後から変える\n\n## 見送り")).unwrap();
    let o = run(tmp.path(), &["diff", "--since", "HEAD"]);
    assert_eq!(stdout(&o).trim(), "+ session-rename [P3] @solo-dev: セッションの名前を後から変える");
}

#[test]
fn v1_status_keeps_rows_and_adds_steps() {
    let o = run(&examples(), &["status", "--json"]);
    assert!(o.status.success());
    let rows: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rio = rows.as_array().unwrap().iter().find(|r| r["id"] == "rio-herdr-cross-machine").unwrap();
    assert_eq!(rio["status"], "failed");
    assert_eq!(rio["passed_steps"], 1);
    assert_eq!(rio["steps"][0]["checks"][0]["record"]["by"], "legacy");
    assert_eq!(rio["steps"][0]["checks"][0]["record"]["evidence"]["source"], "scenarios/01-rio-herdr-cross-machine.md");
    let text = stdout(&run(&examples(), &["status"]));
    assert!(text.contains("rio-herdr-cross-machine  止まっている"), "{text}");
}

#[test]
fn migrate_and_init_v2() {
    let tmp = TempDir::new().unwrap();
    copy_dir(&examples().join("scenarios"), &tmp.path().join("scenarios"));
    let o = run(tmp.path(), &["migrate", "--project", "sample", "--dry-run"]);
    assert!(o.status.success() && stdout(&o).contains("作る予定: daihon/spec.md"), "{}", stdout(&o));
    assert!(!tmp.path().join("daihon").exists());
    assert!(run(tmp.path(), &["migrate", "--project", "sample"]).status.success());
    let o = run(tmp.path(), &["validate"]);
    assert!(stdout(&o).contains("V2-CHECK-ARROW") && stdout(&o).contains("V2-LAYOUT-V1-LEFTOVER"), "{}", stdout(&o));
    assert!(!run(tmp.path(), &["migrate"]).status.success(), "2 回目は断る");

    let fresh = TempDir::new().unwrap();
    let o = run(fresh.path(), &["init", "--v2", "--project", "my-app", "--no-gitignore"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let cfg = std::fs::read_to_string(fresh.path().join(".daihon.toml")).unwrap();
    assert!(cfg.contains("script_dir = \"daihon\""));
    let o = run(fresh.path(), &["validate"]);
    assert!(o.status.success(), "{}", stdout(&o));
    assert!(stdout(&o).contains("V2-CONTENT-TODO"));
}

#[test]
fn spike_unmet_criteria_are_recorded_and_unknown_ids_refused() {
    let tmp = temp_v2();
    let path = tmp.path().join("daihon/state/spikes/global-hotkey.json");
    let o = run(tmp.path(), &["check", "spike", "global-hotkey", "--no-go", "--reason", "Wayland で受け取れない", "--unmet", "p1,p2"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("満たせなかった合格条件: p1, p2"), "{}", stdout(&o));
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["result"], "no_go");
    assert_eq!(json["criteria"]["p1"], "unmet");
    assert_eq!(json["criteria"]["p2"], "unmet");
    assert!(json["criteria"].get("p3").is_none());
    let v = stdout(&run(tmp.path(), &["validate"]));
    assert!(!v.contains("V2-STATE-SPIKE-NOUNMET"), "{v}");

    // 定義にない合格条件の id は終了コード 1 で断り、状態を変えない。
    let before = std::fs::read_to_string(&path).unwrap();
    let o = run(tmp.path(), &["check", "spike", "global-hotkey", "--conditional", "X11 だけ", "--reason", "r", "--unmet", "p1,p9"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("p9"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(before, std::fs::read_to_string(&path).unwrap());

    // 条件つき可でも書ける（繰り返し指定もできる）。
    let o = run(tmp.path(), &["check", "spike", "global-hotkey", "--conditional", "X11 だけ", "--reason", "r", "--unmet", "p2", "--unmet", "p3"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["result"], "conditional");
    assert_eq!(json["criteria"]["p2"], "unmet");
    assert_eq!(json["criteria"]["p3"], "unmet");

    // 可や、先行調査でない記録とは一緒に使えない。
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(!run(tmp.path(), &["check", "spike", "global-hotkey", "--go", "--reason", "r", "--unmet", "p1"]).status.success());
    assert!(!run(tmp.path(), &["check", "done-notify", "s2-c2", "--pass", "--unmet", "p1"]).status.success());
    assert_eq!(before, std::fs::read_to_string(&path).unwrap());

    let help = stdout(&run(tmp.path(), &["check", "--help"]));
    assert!(help.contains("--unmet"), "{help}");
}
