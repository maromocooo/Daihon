//! CI の run を根拠にした記録（`daihon ci record` / `daihon ci list` / `daihon check spike … --ci-run`）のテスト。
//!
//! 一時フォルダに写した見本だけを使う。呼んだ側（Kantoku の修正ループなど）から引き継いだ印で結果が
//! 変わらないよう、子のプロセスの環境は、テストごとに決めた印だけにする。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const INSIDE: &str = "GEKIDAN_INSIDE_RUN";
const AGENT: &str = "DAIHON_AGENT";
const U: &str = "https://github.com/example/sample-cli/actions/runs";
const C40: &str = "0123456789abcdef0123456789abcdef01234567";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_daihon")
}

/// `agent`・`inside` の印だけを付けて daihon を動かす（ほかの印は引き継がない）。
fn run(dir: &Path, agent: Option<&str>, inside: Option<&str>, args: &[&str]) -> Output {
    let mut c = Command::new(bin());
    c.args(args).current_dir(dir).env_remove(AGENT).env_remove(INSIDE).env_remove("DAIHON_INTERNAL_RUN");
    if let Some(a) = agent {
        c.env(AGENT, a);
    }
    if let Some(i) = inside {
        c.env(INSIDE, i);
    }
    c.output().expect("run daihon")
}

fn out(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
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

fn temp_v2() -> TempDir {
    let tmp = TempDir::new().unwrap();
    copy_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/v2"), tmp.path());
    let git = |args: &[&str]| {
        assert!(Command::new("git").args(args).current_dir(tmp.path()).output().unwrap().status.success(), "{args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
    tmp
}

fn snapshot(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = Vec::new();
    let mut stack = vec![d.to_path_buf()];
    while let Some(p) = stack.pop() {
        for e in std::fs::read_dir(&p).unwrap() {
            let e = e.unwrap().path();
            if e.is_dir() {
                stack.push(e)
            } else {
                v.push((e.clone(), std::fs::read(&e).unwrap()))
            }
        }
    }
    v.sort();
    v
}

fn human_log_lines(dir: &Path) -> usize {
    let o = Command::new("git").args(["rev-parse", "--absolute-git-dir"]).current_dir(dir).output().unwrap();
    let gd = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    std::fs::read_to_string(gd.join("daihon/human-records.log")).map(|t| t.lines().count()).unwrap_or(0)
}

#[test]
fn records_and_lists_ci_runs() {
    let tmp = temp_v2();
    let d = tmp.path();
    let a = Some("ci-test");
    let r1 = format!("{U}/1001");
    let r2 = format!("{U}/1002");
    let r3 = format!("{U}/1003");
    for args in [
        vec!["ci", "record", "--run", &r1, "--workflow", "ci.yml", "--commit", C40, "--conclusion", "success", "--tests", "96,0"],
        vec!["ci", "record", "--run", &r2, "--workflow", "ci.yml", "--commit", "89abcdef0123456789abcdef0123456789abcdef", "--conclusion", "failure", "--tests", "95,1"],
        vec!["ci", "record", "--run", &r3, "--workflow", "quick-start.yml", "--commit", "0123456", "--conclusion", "success"],
    ] {
        let o = run(d, a, None, &args);
        assert!(o.status.success(), "{args:?}: {}", out(&o));
    }

    let o = run(d, a, None, &["ci", "list", "--all", "--json"]);
    let all: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), 3);
    for r in all {
        assert_eq!(r["repo"], "example/sample-cli");
        assert_eq!(r["by"], "ci");
        assert_eq!(r["actor"], "ci-test");
        assert_eq!(r["run_checked"], false);
        assert!(r["at"].is_string() && r["workflow"].is_string() && r["commit"].is_string() && r["conclusion"].is_string());
    }
    assert_eq!(all[0]["tests"]["passed"], 96);
    assert_eq!(all[0]["tests"]["failed"], 0);
    assert!(all[2]["tests"].is_null());

    let o = run(d, a, None, &["ci", "list", "--json"]);
    let latest: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let latest = latest.as_array().unwrap();
    assert_eq!(latest.len(), 2);
    assert!(latest.iter().any(|r| r["workflow"] == "ci.yml" && r["run_url"] == r2.as_str()));
    assert!(latest.iter().any(|r| r["workflow"] == "quick-start.yml" && r["run_url"] == r3.as_str()));

    let text = out(&run(d, a, None, &["ci", "list"]));
    let l2 = text.lines().find(|l| l.contains("runs/1002")).expect(&text);
    let l3 = text.lines().find(|l| l.contains("runs/1003")).expect(&text);
    for l in [l2, l3] {
        assert!(l.contains("CI の記録") && l.contains("道具は run を確かめていない"), "{l}");
    }
    assert!(l2.contains("89abcde") && l2.contains("テスト 通過 95・失敗 1"), "{l2}");
    assert!(l3.contains("テストの数は読んでいない"), "{l3}");
    assert!(!text.contains("runs/1001"), "既定は組ごとの最新だけ: {text}");

    let v = out(&run(d, None, None, &["validate"]));
    assert!(v.contains("エラー 0 件") && !v.contains("V2-LAYOUT-UNKNOWN"), "{v}");
    assert_eq!(human_log_lines(d), 0, "CI の記録は人の記録の控えに足さない");
}

#[test]
fn refuses_bad_ci_input_and_writes_nothing() {
    let tmp = temp_v2();
    let d = tmp.path();
    let base = |run_url: &str, commit: &str, tests: &str| {
        vec![
            "ci".to_string(),
            "record".into(),
            "--run".into(),
            run_url.into(),
            "--workflow".into(),
            "ci.yml".into(),
            "--commit".into(),
            commit.into(),
            "--conclusion".into(),
            "success".into(),
            "--tests".into(),
            tests.into(),
        ]
    };
    let ok = format!("{U}/1001");
    for args in [
        base("https://example.com/runs/1001", C40, "96,0"),
        base(&ok, "xyz", "96,0"),
        base(&ok, C40, "96"),
        base(&ok, C40, "95,1"),
    ] {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let o = run(d, Some("ci-test"), None, &a);
        assert!(!o.status.success(), "{a:?}");
    }
    assert!(!d.join("daihon/state/ci-runs.json").exists());
}

#[test]
fn records_spike_result_from_ci_and_keeps_history() {
    let tmp = temp_v2();
    let d = tmp.path();
    let r1 = format!("{U}/1001");
    let o = run(
        d,
        Some("ci-test"),
        None,
        &["check", "spike", "notify-permission", "--go", "--reason", "CI の run で確かめた", "--ci-run", &r1, "--commit", C40, "--tests", "96,0"],
    );
    assert!(o.status.success(), "{}", out(&o));
    // --ci-run の無い記録は、目印つきでは今までどおり断る
    let o = run(d, Some("ci-test"), None, &["check", "spike", "global-hotkey", "--go", "--reason", "x"]);
    assert!(!o.status.success());
    assert!(!d.join("daihon/state/spikes/global-hotkey.json").exists());

    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join("daihon/state/spikes/notify-permission.json")).unwrap()).unwrap();
    assert_eq!(j["result"], "go");
    assert_eq!(j["by"], "ci");
    assert_eq!(j["actor"], "ci-test");
    assert_eq!(j["evidence"]["run_url"], r1.as_str());
    assert_eq!(j["evidence"]["commit"], C40);
    assert_eq!(j["evidence"]["tests"]["passed"], 96);
    assert_eq!(j["evidence"]["tests"]["failed"], 0);
    assert_eq!(j["evidence"]["run_checked"], false);
    assert_eq!(j["evidence"]["summary"], "CI の run で確かめた");
    assert_eq!(j["history"].as_array().unwrap().last().unwrap()["result"], "conditional");
    assert!(out(&run(d, None, None, &["validate"])).contains("エラー 0 件"));
    assert_eq!(human_log_lines(d), 0);

    // 状態と ページに、CI の記録として出る（人の記録の言葉では出ない）
    let o = run(d, None, None, &["ci", "record", "--run", &format!("{U}/1003"), "--workflow", "quick-start.yml", "--commit", "0123456", "--conclusion", "success"]);
    assert!(o.status.success(), "{}", out(&o));
    let status = out(&run(d, None, None, &["status"]));
    let view_path = d.join("view.html");
    assert!(run(d, None, None, &["view", "--out", view_path.to_str().unwrap()]).status.success());
    let html = std::fs::read_to_string(&view_path).unwrap();
    for text in [&status, &html] {
        for w in ["CI の記録", "道具は run を確かめていない", r1.as_str(), "0123456", "runs/1003"] {
            assert!(text.contains(w), "{w} が無い: {text}");
        }
        let lines: Vec<&str> = text.lines().collect();
        let i = lines.iter().position(|l| l.contains("runs/1003")).unwrap();
        assert!(lines[i].contains("テストの数は読んでいない") || lines.get(i + 1).is_some_and(|l| l.contains("テストの数は読んでいない")));
        for l in lines.iter().filter(|l| l.contains("notify-permission")) {
            assert!(!l.contains("人の記録") && !l.contains("人が確かめた"), "{l}");
        }
    }
    // owner（目印なし）が打った記録の actor は owner
    let o = run(d, None, None, &["ci", "list", "--json"]);
    let latest: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(latest.as_array().unwrap().iter().any(|r| r["actor"] == "owner" && r["by"] == "ci"));
}

#[test]
fn inside_run_refuses_ci_records() {
    let tmp = temp_v2();
    let d = tmp.path();
    let state = d.join("daihon/state");
    let before = snapshot(&state);
    let r1 = format!("{U}/1001");
    for args in [
        vec!["ci", "record", "--run", &r1, "--workflow", "ci.yml", "--commit", C40, "--conclusion", "success", "--tests", "96,0"],
        vec!["check", "spike", "notify-permission", "--go", "--reason", "x", "--ci-run", &r1, "--commit", C40, "--tests", "96,0"],
    ] {
        let o = run(d, Some("ci-test"), Some("ci-test-inside"), &args);
        assert!(!o.status.success(), "{args:?}");
        assert!(out(&o).contains(INSIDE), "{}", out(&o));
    }
    assert!(before == snapshot(&state), "中から呼ばれたときは状態を変えない");
}

#[test]
fn ci_record_without_run_url_is_a_format_error() {
    let tmp = temp_v2();
    let d = tmp.path();
    let r1 = format!("{U}/1001");
    let o = run(d, Some("ci-test"), None, &["check", "spike", "notify-permission", "--go", "--reason", "x", "--ci-run", &r1, "--commit", C40]);
    assert!(o.status.success(), "{}", out(&o));
    let p = d.join("daihon/state/spikes/notify-permission.json");
    let mut j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    j["evidence"].as_object_mut().unwrap().remove("run_url");
    std::fs::write(&p, serde_json::to_string_pretty(&j).unwrap()).unwrap();
    let o = run(d, None, None, &["validate"]);
    assert!(!o.status.success());
    let v = out(&o);
    assert!(v.lines().any(|l| l.contains("V2-STATE-RECORD") && l.contains("notify-permission")), "{v}");
    let spec = out(&run(d, None, None, &["spec"]));
    assert!(spec.contains("ci-runs.json") && spec.contains("run_checked"));
}
