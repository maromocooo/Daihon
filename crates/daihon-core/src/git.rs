//! git の過去の時点の台本を読む口と、比べる相手のない時の空の台本。
//!
//! `daihon diff` や Sakka の「今回足した・変えたシナリオ」のように、2 つの時点の台本を比べるときに使う。
//! git は外部コマンド（`git ls-tree` と `git show`）で呼ぶ。

use std::path::Path;
use std::process::Command;

use crate::config::{CONFIG_FILE, CoreConfig};
use crate::project::{CoreError, CoreResult, Project};
use crate::script::Version;
use crate::source::{MemSource, ScriptSource};

/// git の `rev` の時点の台本（`script_dir` の下と `.daihon.toml`）を、メモリ上のファイルとして取り出す。
///
/// `root` はリポジトリの中のディレクトリ（リポジトリのルートでなくてよい）。パスは `root` からの相対で入る。
/// `rev` が無い、`root` が git の管理下にない、git を実行できない、のときはエラー。
pub fn git_source_at(root: &Path, rev: &str, script_dir: &str) -> CoreResult<MemSource> {
    let ls = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-tree", "-r", "--name-only", rev, "--", script_dir, CONFIG_FILE])
        .output()
        .map_err(|e| CoreError::Io(format!("git を実行できません: {e}")))?;
    if !ls.status.success() {
        return Err(CoreError::NotFound(format!(
            "git ls-tree {rev} に失敗しました: {}",
            String::from_utf8_lossy(&ls.stderr).trim()
        )));
    }
    // ls-tree の出力は -C のディレクトリからの相対パス（--full-name を付けない）。
    let mut mem = MemSource::default();
    for path in String::from_utf8_lossy(&ls.stdout).lines() {
        let show = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["show", &format!("{rev}:./{path}")])
            .output()
            .map_err(|e| CoreError::Io(format!("git を実行できません: {e}")))?;
        if show.status.success() {
            mem.insert(path.to_string(), String::from_utf8_lossy(&show.stdout).into_owned());
        }
    }
    Ok(mem)
}

impl Project {
    /// 中身のない v2 の台本（比べる相手の時点に台本がなかったとき）。`dir` は台本ディレクトリ。
    pub fn empty_v2(dir: &str) -> Project {
        let mut mem = MemSource::default();
        mem.insert(format!("{dir}/spec.md"), "---\ndaihon: 2\nproject: empty\n---\n\n## 目的\n-\n");
        mem.insert(format!("{dir}/scenarios.md"), "## シナリオ\n");
        Project::load_v2(&mem, &CoreConfig { script_dir: dir.to_string(), ..CoreConfig::default() }, dir)
    }

    /// `src` の v2 の台本。読めない・v2 でないときは [`Project::empty_v2`]。
    pub fn load_v2_or_empty(src: &dyn ScriptSource, dir: &str) -> Project {
        match Project::load(src) {
            Ok(p) if p.version() == Version::V2 => p,
            _ => Project::empty_v2(dir),
        }
    }

    /// git の `rev` の時点の v2 の台本（その時点に台本がなければ空の台本）。
    pub fn at_git_rev(root: &Path, rev: &str, dir: &str) -> CoreResult<Project> {
        let mem = git_source_at(root, rev, dir)?;
        Ok(Project::load_v2_or_empty(&mem, dir))
    }

    /// [`Project::at_git_rev`] と同じだが、commit がまだ無いリポジトリの `HEAD` は空の台本とみなす。
    ///
    /// 戻り値の 2 つ目は、commit が無いので空の台本とみなしたか。空とみなすのは `rev` が `HEAD` のときだけで、
    /// 無い名前の ref は今までどおりエラー。
    pub fn at_git_rev_or_unborn(root: &Path, rev: &str, dir: &str) -> CoreResult<(Project, bool)> {
        if rev == "HEAD" && head_is_unborn(root) {
            return Ok((Project::empty_v2(dir), true));
        }
        Ok((Project::at_git_rev(root, rev, dir)?, false))
    }
}

/// `root` が git の作業ツリーの中にあって、commit がまだ 1 つも無い（HEAD が指す先が無い）か。
///
/// git の管理下にない・git を実行できない、のときは `false`。
pub fn head_is_unborn(root: &Path) -> bool {
    let inside = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true");
    if !inside {
        return false;
    }
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "-q", "--verify", "HEAD^{commit}"])
        .output()
        .is_ok_and(|o| !o.status.success())
}

/// `root` からの相対パス `rel` のファイルの、git の履歴にある版（新しい順に最大 `limit` 件）から、`pred` に合う最初の中身を返す。
///
/// git の管理下にない・履歴が無い・git を実行できない、のときは `None`。
pub fn find_file_version(root: &Path, rel: &str, limit: usize, pred: impl Fn(&str) -> bool) -> Option<String> {
    let log = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--format=%H", "-n", &limit.to_string(), "--", rel])
        .output()
        .ok()?;
    if !log.status.success() {
        return None;
    }
    for commit in String::from_utf8_lossy(&log.stdout).lines() {
        let show = Command::new("git").arg("-C").arg(root).args(["show", &format!("{commit}:./{rel}")]).output().ok()?;
        if show.status.success() {
            let text = String::from_utf8_lossy(&show.stdout).into_owned();
            if pred(&text) {
                return Some(text);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_v2_has_no_scenarios_and_diffs_as_all_added() {
        let empty = Project::empty_v2("daihon");
        assert_eq!(empty.version(), Version::V2);
        assert!(empty.script.scenarios.is_empty());
        assert_eq!(empty.report.errors(), 0, "{:?}", empty.report);

        let mut mem = MemSource::default();
        mem.insert("daihon/spec.md", "---\ndaihon: 2\nproject: demo\n---\n\n## 目的\n- 試す\n");
        mem.insert("daihon/scenarios.md", "## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let new = Project::load_v2_or_empty(&mem, "daihon");
        let entries = crate::diff(&empty.script, &new.script);
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn non_v2_source_falls_back_to_empty() {
        let p = Project::load_v2_or_empty(&MemSource::default(), "daihon");
        assert_eq!(p.version(), Version::V2);
        assert!(p.script.scenarios.is_empty());
    }

    #[test]
    fn git_source_at_reads_a_past_revision() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        let git = |args: &[&str]| {
            let o = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        git(&["init", "-q"]);
        std::fs::create_dir_all(root.join("daihon")).unwrap();
        std::fs::write(root.join("daihon/scenarios.md"), "## シナリオ\n").unwrap();
        std::fs::write(root.join("README.md"), "x\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::write(root.join("daihon/scenarios.md"), "changed\n").unwrap();

        let mem = git_source_at(root, "HEAD", "daihon").unwrap();
        assert_eq!(mem.read("daihon/scenarios.md").as_deref(), Some("## シナリオ\n"));
        assert!(mem.read("README.md").is_none());
        assert!(git_source_at(root, "no-such-rev", "daihon").is_err());
        assert!(!head_is_unborn(root));
        let (_, unborn) = Project::at_git_rev_or_unborn(root, "HEAD", "daihon").unwrap();
        assert!(!unborn);
    }

    #[test]
    fn unborn_head_is_empty_but_unknown_ref_is_error() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        let o = Command::new("git").arg("-C").arg(root).args(["init", "-q"]).output().unwrap();
        assert!(o.status.success());
        assert!(head_is_unborn(root));
        let (p, unborn) = Project::at_git_rev_or_unborn(root, "HEAD", "daihon").unwrap();
        assert!(unborn);
        assert!(p.script.scenarios.is_empty());
        assert!(Project::at_git_rev_or_unborn(root, "no-such-ref", "daihon").is_err());
    }

    #[test]
    fn not_a_repo_is_not_unborn() {
        let tmp = tempfile::TempDir::new().unwrap();
        assert!(!head_is_unborn(tmp.path()));
    }
}
