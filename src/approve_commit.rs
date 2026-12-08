//! `daihon approve persona` のあとで、承認の記録（台本の `state/approvals.json`）だけをその場で commit する。
//!
//! `.daihon.toml` の `[commit]` の表に `approvals = true` があるプロジェクトだけで動く（既定は commit しない）。
//! 使う人の index（`git add` で積んだもの）と作業中のフォルダのほかの変更には触らない。
//! 一時的な index に HEAD の木を読み込み、承認の記録だけを足して木と commit を作り、ブランチを進める。
//! 進められたときだけ、使う人の index の承認の記録の行を、作った commit と同じ中身にそろえる。
//!
//! commit しない・できないときは、承認そのものは失敗にせず、理由と自分で打つコマンドを返す。

use std::fs::{OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// デーモンが修正ループを回しているあいだ置く印（リポジトリのルートからの相対パス）。
pub const AUTO_FIX_MARK: &str = ".kantoku/auto-fix-running.json";

/// Kantoku の修正ループが握る錠（リポジトリのルートからの相対パス）。
pub const FIX_LOCK: &str = ".kantoku/fix/running.lock";

/// `[commit] approvals` の読み取り結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
    /// 表もキーも無い（既定）。
    Unset,
    /// 真偽値。
    Bool(bool),
    /// 真偽値でない値（無効として扱う）。
    NotBool,
}

impl Setting {
    pub fn enabled(&self) -> bool {
        matches!(self, Setting::Bool(true))
    }
}

/// `.daihon.toml` の中身から `[commit] approvals` を読む。読めない中身は既定として扱う。
pub fn parse_setting(text: &str) -> Setting {
    let Ok(value) = toml::from_str::<toml::Value>(text) else { return Setting::Unset };
    match value.get("commit") {
        None => Setting::Unset,
        Some(toml::Value::Table(t)) => match t.get("approvals") {
            None => Setting::Unset,
            Some(toml::Value::Boolean(b)) => Setting::Bool(*b),
            Some(_) => Setting::NotBool,
        },
        Some(_) => Setting::NotBool,
    }
}

/// `root` の `.daihon.toml` から `[commit] approvals` を読む。
pub fn load_setting(root: &Path) -> Setting {
    match std::fs::read_to_string(root.join(daihon_core::config::CONFIG_FILE)) {
        Ok(text) => parse_setting(&text),
        Err(_) => Setting::Unset,
    }
}

/// commit の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// commit した。
    Committed { short: String, branch: String },
    /// commit しなかった（理由と、自分で打つコマンド）。
    Skipped { reason: String, hint: String },
}

impl Outcome {
    /// 出力に出す文。
    pub fn message(&self, rel: &str) -> String {
        match self {
            Outcome::Committed { short, branch } => {
                format!("承認の記録 {rel} だけを commit しました: {short}（ブランチ {branch}。push はしていません）")
            }
            Outcome::Skipped { reason, hint } => {
                format!("承認の記録 {rel} は commit しませんでした（{reason}）。承認は記録済みです。\n{hint}")
            }
        }
    }
}

/// 自分で commit するときのコマンド（承認の記録だけを commit する）。
fn manual_command(rel: &str, persona: &str, force_add: bool) -> String {
    let add = if force_add { "git add -f" } else { "git add" };
    format!("{add} -- {rel} && git commit -m \"daihon approve persona {persona}\" -- {rel}")
}

fn hint_line(rel: &str, persona: &str) -> String {
    format!("自分で commit するとき: {}", manual_command(rel, persona, false))
}

fn skipped(reason: impl Into<String>, hint: impl Into<String>) -> Outcome {
    Outcome::Skipped { reason: reason.into(), hint: hint.into() }
}

/// 承認を記録したあとに呼ぶ。`root` は台本のルート、`rel` は承認の記録のルートからの相対パス。
pub fn commit_approval(root: &Path, rel: &str, persona: &str) -> Outcome {
    let setting = load_setting(root);
    if !setting.enabled() {
        let reason = match setting {
            Setting::NotBool => "`.daihon.toml` の `[commit] approvals` が真偽値でないので、無効として扱いました",
            Setting::Bool(false) => "`.daihon.toml` の `[commit] approvals` が false です",
            _ => "`.daihon.toml` に `[commit] approvals = true` がありません",
        };
        return skipped(reason, hint_line(rel, persona));
    }
    if let Some(what) = fix_loop_running(root) {
        return skipped(
            format!("kantoku の{what}が回っているあいだは commit しません"),
            format!("kantoku が回し終わってから打つコマンド: {}", manual_command(rel, persona, false)),
        );
    }
    let git = Git { root: root.to_path_buf() };
    match git.run(&["rev-parse", "--is-inside-work-tree"]) {
        Some(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true" => {}
        _ => return skipped("git のリポジトリの中ではありません", hint_line(rel, persona)),
    }
    if git.run(&["check-ignore", "-q", "--", rel]).is_some_and(|o| o.status.success()) {
        return skipped(
            "承認の記録が .gitignore に当たっています",
            format!(
                "git に載せるなら .gitignore から外してから: {}（.gitignore のまま入れるなら git add -f）",
                manual_command(rel, persona, false)
            ),
        );
    }
    let branch = match git.run(&["symbolic-ref", "-q", "--short", "HEAD"]) {
        Some(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => {
            return skipped(
                "HEAD がブランチを指していません",
                format!("ブランチに切り替えてから（git switch <ブランチ>）: {}", manual_command(rel, persona, false)),
            );
        }
    };
    match git.commit_only(rel, persona) {
        Ok(short) => Outcome::Committed { short, branch },
        Err(Failure::Identity(detail)) => skipped(
            format!("git の名義が無くて commit できませんでした: {detail}"),
            format!(
                "git config user.name \"<名前>\" と git config user.email \"<メールアドレス>\" で名義を設定してから: {}",
                manual_command(rel, persona, false)
            ),
        ),
        Err(Failure::Other(detail)) => {
            skipped(format!("commit に失敗しました: {detail}"), hint_line(rel, persona))
        }
    }
}

/// 修正ループが回っているなら、その名前。
fn fix_loop_running(root: &Path) -> Option<&'static str> {
    if let Ok(text) = std::fs::read_to_string(root.join(AUTO_FIX_MARK)) {
        let pid = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("pid").and_then(|p| p.as_u64()));
        if let Some(pid) = pid
            && pid_alive(pid)
        {
            return Some("デーモンの修正ループ");
        }
    }
    if held_by_other(&root.join(FIX_LOCK)) {
        return Some("修正ループ");
    }
    None
}

#[cfg(unix)]
fn pid_alive(pid: u64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    if pid <= 0 {
        return false;
    }
    // シグナル 0 は送らずに、プロセスがあるかだけを確かめる。権限が無いのはプロセスがある印。
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn pid_alive(_pid: u64) -> bool {
    // 確かめられない環境では、回っているとみなして commit しない（元に戻しやすいほう）。
    true
}

/// `path` のロックを、いまほかのプロセスが持っているか（ファイルが無ければ持っていない）。
fn held_by_other(path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).open(path) else { return false };
    match file.try_lock_shared() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

enum Failure {
    Identity(String),
    Other(String),
}

struct Git {
    root: PathBuf,
}

impl Git {
    fn cmd(&self) -> Command {
        let mut c = Command::new("git");
        c.current_dir(&self.root);
        c
    }

    fn run(&self, args: &[&str]) -> Option<Output> {
        self.cmd().args(args).output().ok()
    }

    /// 一時的な index で承認の記録だけの commit を作り、ブランチを進める。戻り値は commit の短い id。
    fn commit_only(&self, rel: &str, persona: &str) -> Result<String, Failure> {
        let index = self.temp_index()?;
        let result = self.commit_with_index(&index, rel, persona);
        let _ = std::fs::remove_file(&index);
        let commit = result?;
        // 使う人の index の、承認の記録の行だけを作った commit と同じ中身にする（ほかの行には触らない）。
        let _ = self.run(&["update-index", "--add", "--", rel]);
        let short = self
            .run(&["rev-parse", "--short=7", &commit])
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|| commit.clone());
        Ok(short)
    }

    fn temp_index(&self) -> Result<PathBuf, Failure> {
        let name = format!("daihon-approve-index-{}", std::process::id());
        let o = self.run(&["rev-parse", "--git-path", &name]).ok_or_else(|| Failure::Other("git を実行できません".into()))?;
        if !o.status.success() {
            return Err(Failure::Other(stderr_line(&o)));
        }
        let p = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        let abs = if p.is_absolute() { p } else { self.root.join(p) };
        let _ = std::fs::remove_file(&abs);
        Ok(abs)
    }

    fn with_index(&self, index: &Path, args: &[&str]) -> Result<Output, Failure> {
        self.cmd()
            .env("GIT_INDEX_FILE", index)
            .args(args)
            .output()
            .map_err(|e| Failure::Other(format!("git を実行できません: {e}")))
    }

    fn commit_with_index(&self, index: &Path, rel: &str, persona: &str) -> Result<String, Failure> {
        let parent = self
            .run(&["rev-parse", "-q", "--verify", "HEAD^{commit}"])
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if let Some(parent) = &parent {
            ok(self.with_index(index, &["read-tree", parent])?)?;
        }
        ok(self.with_index(index, &["update-index", "--add", "--", rel])?)?;
        let tree = ok(self.with_index(index, &["write-tree"])?)?;
        let subject = format!("daihon approve persona {persona}");
        let body = format!(
            "{subject}\n\n人が daihon approve persona でペルソナ `{persona}` を承認した記録（{rel}）。\n"
        );
        let mut args = vec!["commit-tree", tree.as_str()];
        if let Some(parent) = &parent {
            args.extend(["-p", parent.as_str()]);
        }
        let mut c = self.cmd();
        c.args(&args).env("GIT_INDEX_FILE", index).arg("-m").arg(&body);
        let o = c.output().map_err(|e| Failure::Other(format!("git を実行できません: {e}")))?;
        if !o.status.success() {
            let msg = stderr_line(&o);
            let all = String::from_utf8_lossy(&o.stderr).to_string();
            let identity = ["user.email", "user.name", "identity", "who you are", "auto-detection", "empty ident"];
            if identity.iter().any(|k| all.contains(k)) {
                return Err(Failure::Identity(msg));
            }
            return Err(Failure::Other(msg));
        }
        let commit = String::from_utf8_lossy(&o.stdout).trim().to_string();
        // ブランチを進める（その間にほかが進めていたら、進めずに失敗にする）。
        let old = parent.clone().unwrap_or_default();
        ok(self.with_index(index, &["update-ref", "-m", &subject, "HEAD", &commit, &old])?)?;
        Ok(commit)
    }
}

fn ok(o: Output) -> Result<String, Failure> {
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(Failure::Other(stderr_line(&o)))
    }
}

fn stderr_line(o: &Output) -> String {
    let s = String::from_utf8_lossy(&o.stderr);
    let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() { format!("終了コード {:?}", o.status.code()) } else { lines.join(" / ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_setting() {
        assert_eq!(parse_setting("script_dir = \"daihon\"\n"), Setting::Unset);
        assert_eq!(parse_setting("[commit]\napprovals = true\n"), Setting::Bool(true));
        assert_eq!(parse_setting("[commit]\napprovals = false\n"), Setting::Bool(false));
        assert_eq!(parse_setting("[commit]\napprovals = \"yes\"\n"), Setting::NotBool);
        assert_eq!(parse_setting("[commit]\n"), Setting::Unset);
        assert_eq!(parse_setting("commit = 1\n"), Setting::NotBool);
        assert!(parse_setting("[commit]\napprovals = true\n").enabled());
        assert!(!parse_setting("[commit]\napprovals = \"yes\"\n").enabled());
    }

    #[test]
    fn manual_command_names_the_path_and_git_commit() {
        let c = manual_command("daihon/state/approvals.json", "solo-dev", false);
        assert!(c.contains("git commit"));
        assert!(c.contains("daihon/state/approvals.json"));
        assert!(c.contains("daihon approve persona solo-dev"));
    }
}
