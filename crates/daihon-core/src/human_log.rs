//! 人の記録と、エージェントの目印（設計メモ「台本に書き込める範囲」）。
//!
//! * 目印: 修正ループの開発役のように、人でない書き手のプロセスには、それを動かす道具
//!   （Kantoku）が環境変数 [`AGENT_MARK_ENV`] を付ける。目印のある環境から打った
//!   `daihon check`・`daihon approve` と、目印のある環境で出したページ（`daihon view --serve`）の
//!   記録は、[`refuse_if_agent`] で断る（状態は変えない）。人の記録は人だけが付ける。
//! * 人の記録の控え: 人の記録（`by: human` の結果・土台確認・ペルソナの承認・人の発見）を
//!   書いたら、書いたあとのファイルの中身のハッシュと場所を、git の管理フォルダの中の
//!   [`HUMAN_LOG_NAME`] に 1 行ずつ足す（台本ディレクトリの外なので、台本の差分にも
//!   `git status` にも出ない）。修正ループは、開発役が動いているあいだに変わった状態の
//!   ファイルのうち、いまの中身がこの控えの最後の行と同じものを「人が付けた記録」として
//!   失格に数えない。控えのない書き換え（状態のファイルを直接置くなど）は、書いた記録が
//!   `by: human` でも人の記録にはならない。
//!
//! 控えの 1 行は `sha256:<小文字 16 進><TAB><ファイルの絶対パス>`。git の管理下にないときは
//! 控えを残さない（その場合、開発役が動いているあいだの人の記録も失格に数えられる）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::common::sha256_tagged;

/// エージェント（人でない書き手）のプロセスに付く目印の環境変数。空でなければ目印あり。
pub const AGENT_MARK_ENV: &str = "DAIHON_AGENT";

/// 人の記録を断るときの文に必ず入れる決まり（`daihon check`・`daihon approve`・ページの記録のどれでも）。
/// Kantoku が開発役に渡すタスクにも同じ文を書く。
pub const HUMAN_CHECK_RULE: &str = "人の確認は人が行う決まり。回避せず、詰まりとして報告する。";

/// 人の記録の控えのファイル（git の管理フォルダからの相対パス）。
pub const HUMAN_LOG_NAME: &str = "daihon/human-records.log";

/// いまのプロセスに付いている目印（無い・空なら `None`）。
pub fn agent_mark() -> Option<String> {
    std::env::var(AGENT_MARK_ENV).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// 目印のある環境で人の記録を断るときの理由。
pub fn agent_refusal(what: &str, mark: &str) -> String {
    format!(
        "{what}は記録しませんでした: 開発役（エージェント）からは人の記録はできません（環境変数 {AGENT_MARK_ENV}={mark} が付いています）。\
         人の確認と承認は、人が自分の端末で daihon check・daihon approve か、ページのボタンで付けます。{HUMAN_CHECK_RULE}"
    )
}

/// 目印があれば、断る理由（[`agent_refusal`]）を返す。
pub fn refuse_if_agent(what: &str) -> Result<(), String> {
    match agent_mark() {
        Some(mark) => Err(agent_refusal(what, &mark)),
        None => Ok(()),
    }
}

/// `dir` を含む git の管理フォルダ（絶対パス）。git の管理下にない・git を実行できないときは `None`。
pub fn git_dir_for(dir: &Path) -> Option<PathBuf> {
    let out = Command::new("git").arg("-C").arg(dir).args(["rev-parse", "--absolute-git-dir"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// `file` の人の記録の控えのファイル（`file` を含む git の管理フォルダの中）。
pub fn human_log_path(file: &Path) -> Option<PathBuf> {
    git_dir_for(file.parent()?).map(|g| g.join(HUMAN_LOG_NAME))
}

fn canonical(file: &Path) -> PathBuf {
    std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf())
}

/// 人の記録を書いたあとの `file` を控えに足す。控えを残せなくても記録そのものは成功のまま
/// （残せなかったときは `false`）。
pub fn note_human_write(file: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    let Some(log) = human_log_path(file) else { return false };
    if let Some(parent) = log.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let line = format!("{}\t{}\n", sha256_tagged(&text), canonical(file).display());
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .is_ok()
}

/// 控えの長さ（バイト）。修正ループが開発役を動かす前に控えておき、[`human_written`] に渡す。
pub fn human_log_len(log: &Path) -> u64 {
    std::fs::metadata(log).map(|m| m.len()).unwrap_or(0)
}

/// `files` のうち、いまの中身が、控え `log` の `since` バイト目より後に足された、そのファイルの
/// 最後の行と同じもの（人が付けた記録で、そのあと誰も書き換えていないもの）。
pub fn human_written(log: &Path, since: u64, files: &[PathBuf]) -> Vec<PathBuf> {
    let Ok(bytes) = std::fs::read(log) else { return Vec::new() };
    let start = usize::try_from(since).unwrap_or(usize::MAX).min(bytes.len());
    let tail = String::from_utf8_lossy(&bytes[start..]);
    let mut last: std::collections::HashMap<PathBuf, String> = std::collections::HashMap::new();
    for line in tail.lines() {
        if let Some((hash, path)) = line.split_once('\t') {
            last.insert(PathBuf::from(path), hash.to_string());
        }
    }
    files
        .iter()
        .filter(|f| {
            let Some(hash) = last.get(&canonical(f)) else { return false };
            std::fs::read_to_string(f).is_ok_and(|t| &sha256_tagged(&t) == hash)
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_init(dir: &Path) {
        assert!(Command::new("git").arg("-C").arg(dir).args(["init", "-q"]).status().unwrap().success());
    }

    #[test]
    fn notes_human_writes_and_tells_them_from_later_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        git_init(dir.path());
        let a = dir.path().join("daihon/state/scenarios/a.json");
        let b = dir.path().join("daihon/state/scenarios/b.json");
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::write(&a, "{}\n").unwrap();
        std::fs::write(&b, "{}\n").unwrap();
        let log = human_log_path(&a).unwrap();
        assert!(log.ends_with(HUMAN_LOG_NAME));
        let since = human_log_len(&log);
        // 前からの行は数えない
        std::fs::write(&a, "{\"x\":1}\n").unwrap();
        assert!(note_human_write(&a));
        let since2 = human_log_len(&log);
        assert!(since2 > since);
        std::fs::write(&a, "{\"x\":2}\n").unwrap();
        assert!(note_human_write(&a));
        let files = vec![a.clone(), b.clone()];
        assert_eq!(human_written(&log, since, &files), vec![a.clone()], "控えのない b は人の記録でない");
        assert_eq!(human_written(&log, human_log_len(&log), &files), Vec::<PathBuf>::new(), "控えた時点より前の行は数えない");
        // 人が書いたあとに書き換えられたら人の記録でない
        std::fs::write(&a, "{\"x\":3}\n").unwrap();
        assert!(human_written(&log, since, &files).is_empty());
    }

    #[test]
    fn no_log_outside_git() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.json");
        std::fs::write(&a, "{}").unwrap();
        // 一時フォルダが git の管理下にあるときは確かめられないので、無いときだけ見る
        if git_dir_for(dir.path()).is_none() {
            assert!(!note_human_write(&a));
            assert!(human_log_path(&a).is_none());
        }
    }

    #[test]
    fn refusal_names_the_developer() {
        let msg = agent_refusal("チェックの結果", "kantoku-developer");
        assert!(msg.contains("開発役"));
        assert!(msg.contains(AGENT_MARK_ENV));
        assert!(msg.contains("人の確認は人が行う決まり。回避せず、詰まりとして報告する"));
    }
}
