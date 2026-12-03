//! Commands that moved to Kantoku / Sakka, and hooks that older versions installed in other
//! projects: they must never make a commit or an agent session fail.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_daihon"))
        .args(args)
        .current_dir(dir)
        .env_remove("DAIHON_AGENT")
        .stdin(Stdio::null())
        .env_remove("DAIHON_INTERNAL_RUN")
        .output()
        .expect("run daihon")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A project set up by an old daihon: v1 scenarios and a `.daihon.toml` with the old sections.
fn old_project() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let sc = tmp.path().join("scenarios");
    std::fs::create_dir_all(&sc).unwrap();
    for f in ["01-rio-herdr-cross-machine.md", "02-sample-project-workflow.md", "03-rio-herdr-reconnect-latency.md"] {
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/scenarios").join(f), sc.join(f)).unwrap();
    }
    std::fs::write(
        tmp.path().join(".daihon.toml"),
        r#"scenarios_dir = "scenarios"
state_dir = ".daihon"

[agents]
register = "agy"
developer = "claude"
watcher = "codex"
watcher_fallbacks = ["agy"]

[agents.extra_args]
claude = ["--model", "opus"]

[watcher]
timeout_secs = 300
sandbox = "workspace-write"
hook_cooldown_secs = 60

[drift]
stagnant_runs_threshold = 3

[environment]
notes = "ssh"
hosts = ["host-a"]

[loop_policy]
auto_start_dev = false
max_retries = 2

[notify]
provider = "ntfy"
topic_env = "DAIHON_NTFY_TOPIC"
"#,
    )
    .unwrap();
    tmp
}

#[test]
fn hook_event_does_nothing_and_succeeds() {
    let tmp = old_project();
    for event in ["claude-stop", "claude-session-start", "some-future-event"] {
        let o = run_in(tmp.path(), &["hook-event", event]);
        assert_eq!(o.status.code(), Some(0), "{event}");
        assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{event}: {} / {}", text(&o.stdout), text(&o.stderr));
    }
    // agy expects a JSON reply; it gets the neutral one.
    let o = run_in(tmp.path(), &["hook-event", "agy-stop"]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(text(&o.stdout).trim(), r#"{"decision":"allow"}"#);
    assert!(o.stderr.is_empty());
    let o = run_in(tmp.path(), &["hook-event", "agy-session-start", "--no-spawn"]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(text(&o.stdout).trim(), "{}");
    // Even from a directory that does not exist, or with a broken config.
    let o = run_in(tmp.path(), &["--workdir", "/nonexistent-daihon-dir", "hook-event", "claude-stop"]);
    assert_eq!(o.status.code(), Some(0));
    std::fs::write(tmp.path().join(".daihon.toml"), "this is = = not toml").unwrap();
    let o = run_in(tmp.path(), &["hook-event", "claude-stop"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
    // Nothing was written.
    assert!(!tmp.path().join(".daihon").exists());
}

#[test]
fn hook_event_never_waits_for_an_open_stdin() {
    use std::io::Write;
    let tmp = old_project();
    let started = std::time::Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_daihon"))
        .args(["hook-event", "claude-stop"])
        .current_dir(tmp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Write a payload but keep stdin open.
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(br#"{"cwd":"/nowhere"}"#).unwrap();
    let o = child.wait_with_output().unwrap();
    drop(stdin);
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn watch_from_a_hook_succeeds_with_guidance() {
    let tmp = old_project();
    // The git post-commit hook of old versions.
    let o = run_in(tmp.path(), &["watch", "--background", "--if-changed"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(text(&o.stderr).contains("kantoku watch --root ."), "{}", text(&o.stderr));
    let o = run_in(tmp.path(), &["watch", "--dir", "scenarios", "--if-changed", "--dry-run-notify"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(!tmp.path().join(".daihon").exists());
}

#[test]
fn moved_commands_typed_by_a_person_exit_2_with_the_replacement() {
    let tmp = old_project();
    let cases: &[(&[&str], &str)] = &[
        (&["watch"], "kantoku watch --root ."),
        (&["watch", "--scenario", "x", "--interval", "15m"], "kantoku watch"),
        (&["watch", "--help"], "kantoku watch"),
        (&["fix", "--plan-only"], "kantoku fix"),
        (&["notify", "test", "--dry-run"], "kantoku notify"),
        (&["hook", "install"], "Kantoku"),
        (&["register", "ログインできる", "--yes"], "sakka add \"ログインできる\""),
        (&["togaki", "rio-herdr-cross-machine", "遅延が 50ms 以内"], "sakka add"),
    ];
    for (args, expected) in cases {
        let o = run_in(tmp.path(), args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        let err = text(&o.stderr);
        assert!(err.contains(expected), "{args:?}: {err}");
        assert!(err.lines().count() <= 2, "{args:?}: {err}");
    }
    // Spawned by an old daihon itself: never fails.
    let o = Command::new(env!("CARGO_BIN_EXE_daihon"))
        .args(["fix"])
        .current_dir(tmp.path())
        .env("DAIHON_INTERNAL_RUN", "1")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
}

#[test]
fn old_config_keys_are_ignored() {
    let tmp = old_project();
    let o = run_in(tmp.path(), &["validate"]);
    assert!(o.status.success(), "{}{}", text(&o.stdout), text(&o.stderr));
    let o = run_in(tmp.path(), &["status"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("rio-herdr-cross-machine"));
    // `--dry-run-notify` is still accepted by `check` (Kantoku used to pass it).
    let o = run_in(tmp.path(), &["check", "sample-project-workflow", "s1-c1", "--pass", "--dry-run-notify"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let md = std::fs::read_to_string(tmp.path().join("scenarios/02-sample-project-workflow.md")).unwrap();
    assert!(md.contains("- [x] [auto] s1-c1:"), "{md}");
    assert!(!tmp.path().join("daihon/state").exists());
}
