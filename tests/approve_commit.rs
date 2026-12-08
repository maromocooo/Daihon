//! `[commit] approvals = true` のときの `daihon approve persona`（承認の記録だけをその場で commit する）のテスト。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const APPROVALS: &str = "daihon/state/approvals.json";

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

/// 名義などを決め打ちにした環境で動かす（呼んだ側の目印や git の設定を引き継がない）。
fn base_env(c: &mut Command, home: &Path, ident: bool) {
    c.env_remove("DAIHON_AGENT")
        .env_remove("DAIHON_INTERNAL_RUN")
        .env_remove("EMAIL")
        .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if ident {
        c.env("GIT_AUTHOR_NAME", "approver")
            .env("GIT_AUTHOR_EMAIL", "approver@example.invalid")
            .env("GIT_COMMITTER_NAME", "approver")
            .env("GIT_COMMITTER_EMAIL", "approver@example.invalid");
    } else {
        for k in ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"] {
            c.env_remove(k);
        }
    }
}

struct App {
    tmp: TempDir,
    ident: bool,
}

impl App {
    /// 見本 v2 を写し、`config` を `.daihon.toml` に足す。`git` なら dev で base を commit する。
    fn new(config: &str, git: bool, remove_approvals: bool) -> App {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("gitconfig"), "").unwrap();
        let app = App { tmp, ident: true };
        let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/v2");
        copy_dir(&examples, &app.dir());
        let toml = app.dir().join(".daihon.toml");
        let mut text = std::fs::read_to_string(&toml).unwrap();
        text.push_str(config);
        std::fs::write(&toml, text).unwrap();
        if remove_approvals {
            std::fs::remove_file(app.dir().join(APPROVALS)).unwrap();
        }
        if git {
            app.git_ok(&["init", "-q", "-b", "dev"]);
            app.git_ok(&["add", "-A"]);
            app.git_ok(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
        }
        app
    }

    fn dir(&self) -> PathBuf {
        self.tmp.path().join("app")
    }

    fn git(&self, args: &[&str]) -> Output {
        let mut c = Command::new("git");
        c.args(args).current_dir(self.dir());
        base_env(&mut c, self.tmp.path(), self.ident);
        c.output().unwrap()
    }

    fn git_ok(&self, args: &[&str]) -> String {
        let o = self.git(args);
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn daihon(&self, args: &[&str]) -> (Option<i32>, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_daihon"));
        c.args(args).current_dir(self.dir());
        base_env(&mut c, self.tmp.path(), self.ident);
        let o = c.output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        (o.status.code(), text)
    }

    fn approve(&self, persona: &str) -> String {
        let (code, out) = self.daihon(&["approve", "persona", persona]);
        assert_eq!(code, Some(0), "{out}");
        out
    }

    fn count(&self) -> String {
        self.git_ok(&["rev-list", "--count", "HEAD"]).trim().to_string()
    }

    fn head_files(&self) -> String {
        self.git_ok(&["show", "--name-only", "--format=", "HEAD"]).trim().to_string()
    }

    fn status(&self) -> String {
        self.git_ok(&["status", "--porcelain"])
    }

    fn approved(&self, persona: &str) -> bool {
        let (_, out) = self.daihon(&["status"]);
        out.lines().any(|l| l.contains(persona) && l.contains("承認済み"))
    }
}

const ON: &str = "\n[commit]\napprovals = true\n";

#[test]
fn commits_only_the_approvals_and_keeps_index_and_changes() {
    let app = App::new(ON, true, false);
    std::fs::write(app.dir().join("notes.txt"), "x\n").unwrap();
    app.git_ok(&["add", "notes.txt"]);
    let triage = app.dir().join("daihon/triage.md");
    let mut t = std::fs::read_to_string(&triage).unwrap();
    t.push_str("memo\n");
    std::fs::write(&triage, t).unwrap();

    let out = app.approve("two-machine-dev");
    assert_eq!(app.count(), "2");
    assert_eq!(app.git_ok(&["log", "-1", "--format=%an|%s"]).trim(), "approver|daihon approve persona two-machine-dev");
    assert_eq!(app.head_files(), APPROVALS);
    let st = app.status();
    assert!(st.lines().any(|l| l == "A  notes.txt"), "{st}");
    assert!(st.lines().any(|l| l == " M daihon/triage.md"), "{st}");
    assert!(!st.contains(APPROVALS), "{st}");
    let short = app.git_ok(&["rev-parse", "--short=7", "HEAD"]);
    assert!(out.contains(short.trim()) && out.contains(APPROVALS), "{out}");
    assert!(app.approved("two-machine-dev"));
}

#[test]
fn first_approval_adds_the_file() {
    let app = App::new(ON, true, true);
    app.approve("solo-dev");
    assert_eq!(app.git_ok(&["ls-files", APPROVALS]).trim(), APPROVALS);
    assert_eq!(app.head_files(), APPROVALS);
    assert_eq!(app.status(), "");
    assert_eq!(app.git_ok(&["branch", "--show-current"]).trim(), "dev");
}

#[test]
fn no_commit_without_a_true_setting() {
    for config in ["", "\n[commit]\napprovals = \"yes\"\n", "\n[commit]\napprovals = false\n"] {
        let app = App::new(config, true, false);
        let out = app.approve("two-machine-dev");
        assert_eq!(app.count(), "1", "{config}");
        assert!(app.status().contains(APPROVALS), "{config}");
        let (code, _) = app.daihon(&["status"]);
        assert_eq!(code, Some(0), "{config}");
        assert!(app.approved("two-machine-dev"), "{config}");
        assert!(out.contains(APPROVALS) && out.contains("git commit"), "{out}");
    }
}

#[test]
fn no_commit_outside_git_ignored_or_detached() {
    // git のリポジトリでない
    let app = App::new(ON, false, false);
    let out = app.approve("two-machine-dev");
    assert!(out.contains(APPROVALS) && out.contains("git commit"), "{out}");
    assert!(app.approved("two-machine-dev"));

    // .gitignore に当たる
    let app = App::new(ON, true, false);
    std::fs::write(app.dir().join(".gitignore"), format!("{APPROVALS}\n")).unwrap();
    app.git_ok(&["add", ".gitignore"]);
    app.git_ok(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "ignore"]);
    app.git_ok(&["rm", "-q", "--cached", APPROVALS]);
    app.git_ok(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "untrack"]);
    let (head, st) = (app.git_ok(&["rev-parse", "HEAD"]), app.status());
    let out = app.approve("two-machine-dev");
    assert!(out.contains(APPROVALS) && out.contains("commit"), "{out}");
    assert_eq!(app.git_ok(&["rev-parse", "HEAD"]), head);
    assert_eq!(app.status(), st);
    assert!(app.approved("two-machine-dev"));

    // HEAD がブランチを指していない
    let app = App::new(ON, true, false);
    app.git_ok(&["checkout", "-q", "--detach"]);
    let head = app.git_ok(&["rev-parse", "HEAD"]);
    let out = app.approve("two-machine-dev");
    assert!(out.contains(APPROVALS) && out.contains("commit"), "{out}");
    assert_eq!(app.git_ok(&["rev-parse", "HEAD"]), head);
    assert!(app.approved("two-machine-dev"));
}

#[test]
fn failed_commit_without_identity_leaves_the_index_alone() {
    let mut app = App::new(ON, true, false);
    app.ident = false;
    app.git_ok(&["config", "user.useConfigOnly", "true"]);
    let out = app.approve("two-machine-dev");
    assert_eq!(app.count(), "1");
    assert_eq!(app.git_ok(&["diff", "--cached", "--name-only"]), "");
    assert!(app.approved("two-machine-dev"));
    assert!(out.contains("git config") && out.contains("git commit") && out.contains(APPROVALS), "{out}");
}

#[test]
fn no_commit_while_the_fix_loop_runs() {
    let app = App::new(ON, true, false);
    std::fs::create_dir_all(app.dir().join(".kantoku")).unwrap();
    let mark = app.dir().join(".kantoku/auto-fix-running.json");
    let write_mark = |pid: u32| {
        std::fs::write(
            &mark,
            format!("{{\"pid\":{pid},\"scenario\":\"x\",\"started_at\":\"2026-12-08T00:00:00+09:00\",\"ends_by\":\"2099-01-01T00:00:00+09:00\"}}\n"),
        )
        .unwrap();
    };
    write_mark(std::process::id());
    let out = app.approve("two-machine-dev");
    assert_eq!(app.count(), "1");
    assert!(out.contains("kantoku") && out.contains("git commit") && out.contains(APPROVALS), "{out}");

    // 印が古い（pid のプロセスが動いていない）なら commit する
    let mut child = Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    write_mark(dead);
    app.approve("two-machine-dev");
    assert_eq!(app.count(), "2");
    assert_eq!(app.head_files(), APPROVALS);
}

#[test]
fn agent_mark_still_refuses_and_changes_nothing() {
    let app = App::new(ON, true, false);
    let head = app.git_ok(&["rev-parse", "HEAD"]);
    let before = std::fs::read(app.dir().join(APPROVALS)).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_daihon"));
    c.args(["approve", "persona", "two-machine-dev"]).current_dir(app.dir());
    base_env(&mut c, app.tmp.path(), true);
    let o = c.env("DAIHON_AGENT", "caller-x").output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("DAIHON_AGENT"));
    assert_eq!(app.git_ok(&["rev-parse", "HEAD"]), head);
    assert_eq!(std::fs::read(app.dir().join(APPROVALS)).unwrap(), before);
}
