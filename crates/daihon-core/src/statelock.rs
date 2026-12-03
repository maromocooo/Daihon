//! 状態のファイルを書く瞬間のロックと、Kantoku が同じリポジトリで動いているかの見分け。
//!
//! * 状態のファイルを書く瞬間のロック: リポジトリのルートの [`STATE_LOCK_REL`]（`.daihon/state.lock`）に、
//!   OS のファイルロック（`flock`、排他）を取る。ページのボタン（[`crate::viewserve`]）と `daihon check`・
//!   `daihon approve` は、状態を読み直して書くあいだだけこのロックを持つ。ほかが持っていれば少し待ち、
//!   [`STATE_LOCK_WAIT`]（5 秒）待っても取れなければ、状態を変えずに断る。Kantoku の見張りのロック
//!   （`.kantoku/watch/watch.lock`）とは別物なので、見張りが動いていても記録は断らない。
//! * Kantoku が動いているか: 見張りのロック [`KANTOKU_WATCH_LOCK`] か、修正ループの印 [`KANTOKU_FIX_MARK`]
//!   を、ほかのプロセスが `flock` で持っているか。人の記録を付けた時点でどちらかが動いていたら、
//!   その記録を [`note_agent_time`] で手元に控え、ページの「前回見たときからの変更」で印を付ける。

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// 状態のファイルを書く瞬間のロック（リポジトリのルートからの相対パス）。
pub const STATE_LOCK_REL: &str = ".daihon/state.lock";

/// ロックが取れるまで待つ長さの目安。
pub const STATE_LOCK_WAIT: Duration = Duration::from_secs(5);

/// Kantoku の見張りが動いているあいだ持つロック（リポジトリのルートからの相対パス）。
pub const KANTOKU_WATCH_LOCK: &str = ".kantoku/watch/watch.lock";

/// Kantoku の修正ループが、始めてから終えるまで持つ印（リポジトリのルートからの相対パス）。
/// 修正ループはこのファイルに `flock` を取り、終えたら外して消す。
pub const KANTOKU_FIX_MARK: &str = ".kantoku/fix/running.lock";

/// 持っている状態のロック。手放すと外れる。
#[derive(Debug)]
pub struct StateLock {
    file: File,
}

impl Drop for StateLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// 状態のファイルを書く瞬間のロックを取る。ほかが持っていれば `wait` まで待ち、取れなければ理由を返す。
pub fn lock_state(root: &Path, wait: Duration) -> Result<StateLock, String> {
    let path = root.join(STATE_LOCK_REL);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let ignore = dir.join(".gitignore");
        if !ignore.exists() {
            let _ = std::fs::write(&ignore, "# daihon の手元の記録（git には載せない）\n*\n");
        }
    }
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(StateLock { file }),
            Err(TryLockError::WouldBlock) if start.elapsed() < wait => std::thread::sleep(Duration::from_millis(50)),
            Err(TryLockError::WouldBlock) => {
                return Err(format!(
                    "ほかが状態のファイルを書いている最中で、{} 秒待っても書けなかったので、記録しませんでした（少し待ってからもう一度押してください。ロック: {STATE_LOCK_REL}）",
                    wait.as_secs()
                ));
            }
            Err(TryLockError::Error(e)) => return Err(format!("{}: {e}", path.display())),
        }
    }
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

/// 同じリポジトリで Kantoku が動いているなら、その名前（`見張り`・`修正ループ`）。
pub fn agent_running(root: &Path) -> Option<&'static str> {
    if held_by_other(&root.join(KANTOKU_FIX_MARK)) {
        return Some("修正ループ");
    }
    if held_by_other(&root.join(KANTOKU_WATCH_LOCK)) {
        return Some("見張り");
    }
    None
}

/// エージェントが動いていたあいだに付いた人の記録の控え（git の管理フォルダからの相対パス）。
pub const AGENT_TIME_LOG_NAME: &str = "daihon/agent-time-records.jsonl";

/// 控えの 1 件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentTimeRecord {
    /// `check`・`foundation`・`approve`
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    /// 記録に書いた日時（記録の `at` と同じ文字列）。
    pub at: String,
    /// 動いていたもの（`見張り`・`修正ループ`）。
    pub agent: String,
}

fn agent_time_log(root: &Path) -> Option<PathBuf> {
    crate::human_log::git_dir_for(root).map(|g| g.join(AGENT_TIME_LOG_NAME))
}

/// 人の記録を付けた時点で Kantoku が動いていたら、控えに足す（台本ディレクトリの外。git にも載らない）。
pub fn note_agent_time(root: &Path, mut rec: AgentTimeRecord) {
    let Some(agent) = agent_running(root) else { return };
    rec.agent = agent.to_string();
    let Some(log) = agent_time_log(root) else { return };
    if let Some(dir) = log.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return;
    }
    let Ok(line) = serde_json::to_string(&rec) else { return };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log) {
        let _ = writeln!(f, "{line}");
    }
}

/// 控えをすべて読む（無ければ空）。
pub fn agent_time_records(root: &Path) -> Vec<AgentTimeRecord> {
    let Some(log) = agent_time_log(root) else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(log) else { return Vec::new() };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_and_gives_up_while_another_holds_the_state_lock() {
        let dir = tempfile::tempdir().unwrap();
        let held = lock_state(dir.path(), STATE_LOCK_WAIT).unwrap();
        let t0 = Instant::now();
        let err = lock_state(dir.path(), Duration::from_millis(300)).unwrap_err();
        assert!(t0.elapsed() >= Duration::from_millis(300));
        assert!(err.contains("記録しませんでした"));
        drop(held);
        assert!(lock_state(dir.path(), Duration::from_millis(300)).is_ok());
    }

    #[test]
    fn tells_a_running_watch_or_fix_loop() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(agent_running(dir.path()), None);
        let p = dir.path().join(KANTOKU_WATCH_LOCK);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let f = OpenOptions::new().create(true).append(true).open(&p).unwrap();
        assert_eq!(agent_running(dir.path()), None, "ファイルがあるだけでは動いていない");
        f.lock().unwrap();
        assert_eq!(agent_running(dir.path()), Some("見張り"));
        f.unlock().unwrap();
        let m = dir.path().join(KANTOKU_FIX_MARK);
        std::fs::create_dir_all(m.parent().unwrap()).unwrap();
        let g = OpenOptions::new().create(true).append(true).open(&m).unwrap();
        g.lock().unwrap();
        assert_eq!(agent_running(dir.path()), Some("修正ループ"));
    }
}
