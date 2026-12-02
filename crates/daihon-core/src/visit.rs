//! ページを見た回の記録（「前回見たときからの変更」の比べる相手）。
//!
//! - 見た時点は手元の `.daihon/`（リポジトリのルートの下）にだけ覚え、台本ディレクトリには書かない。
//!   `.daihon/.gitignore` に `*` を置いて、git にも載せない。
//! - ページを出すたびに、その時点の台本と状態の写し（`latest`）と時刻を覚える。
//! - 前にページを出してから `gap`（既定 30 分）以上あいたら、新しい「見た回」に入る。新しい回の比べる相手は、
//!   前の回の最後に出した時点の写し。同じ回の中で開き直しても比べる相手は変わらない（印が消えない）。
//! - はじめてのとき（記録が無いとき）は比べる相手が無い。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::common::atomic_write;
use crate::config::CONFIG_FILE;
use crate::project::{CoreError, CoreResult};
use crate::source::MemSource;

/// 見た時点を覚えるディレクトリ（リポジトリのルートからの相対）。
pub const VISIT_DIR: &str = ".daihon";
/// 見た時点を覚えるファイル（`VISIT_DIR` の下）。
pub const VISIT_FILE: &str = "view-visits.json";
/// 見た回を区切る間の既定（30 分）。
pub const DEFAULT_VISIT_GAP: Duration = Duration::from_secs(30 * 60);

/// 同じプロセスの中で同時に記録を書き換えないための鍵（`--serve` は接続ごとにスレッドで答える）。
static VISIT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VisitLog {
    daihon_view_visits: u32,
    /// 最後にページを出した時刻（RFC 3339、ミリ秒まで）。
    last_seen_at: String,
    /// 今の見た回が始まった時刻。
    visit_started_at: String,
    /// 今の見た回の比べる相手（前の回の最後に出した時点）の時刻。はじめての回は `None`。
    #[serde(default)]
    base_seen_at: Option<String>,
    /// 今の見た回の比べる相手の写し（ルートからの相対パス → 中身）。
    #[serde(default)]
    base: Option<BTreeMap<String, String>>,
    /// 最後にページを出した時点の写し。
    latest: BTreeMap<String, String>,
}

/// 見た回の比べる相手。
#[derive(Debug, Clone)]
pub enum VisitBase {
    /// はじめて開いた（比べる相手が無い）。
    First,
    /// 前の見た回の最後に出した時点。
    Previous {
        /// その時点の時刻（RFC 3339）。
        seen_at: String,
        /// その時点の台本と状態（ルートからの相対パス）。
        files: MemSource,
    },
}

/// `--visit-gap` の値を読む（`30m`・`2s`・`1h`・`90s`・`30min`。数字だけなら分）。
pub fn parse_visit_gap(s: &str) -> CoreResult<Duration> {
    let t = s.trim();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    let unit = t[digits.len()..].trim();
    let n: u64 = digits
        .parse()
        .map_err(|_| CoreError::Invalid(format!("見た回の区切り `{s}` を読めません（例: 30m・2s・1h）")))?;
    let secs = match unit {
        "" | "m" | "min" | "mins" | "分" => n * 60,
        "s" | "sec" | "secs" | "秒" => n,
        "h" | "hour" | "hours" | "時間" => n * 3600,
        _ => return Err(CoreError::Invalid(format!("見た回の区切り `{s}` の単位を読めません（s・m・h のどれか）"))),
    };
    Ok(Duration::from_secs(secs))
}

fn now_millis() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string()
}

fn parse_time(s: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(s).ok()
}

/// 写しに入れるファイルか（中身と状態。再実行用スクリプトは比べないので入れない）。
fn wanted(rel: &str, state_scripts: &str) -> bool {
    if rel.starts_with(state_scripts) {
        return false;
    }
    rel.ends_with(".md") || rel.ends_with(".json")
}

fn walk(root: &Path, rel_dir: &str, state_scripts: &str, out: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(root.join(rel_dir)) else { return };
    let mut names: Vec<(String, bool)> = entries
        .filter_map(Result::ok)
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
        .collect();
    names.sort();
    for (name, is_dir) in names {
        if name.starts_with('.') {
            continue;
        }
        let rel = format!("{rel_dir}/{name}");
        if is_dir {
            if !format!("{rel}/").starts_with(state_scripts) {
                walk(root, &rel, state_scripts, out);
            }
        } else if wanted(&rel, state_scripts)
            && let Ok(text) = std::fs::read_to_string(root.join(&rel))
        {
            out.insert(rel, text);
        }
    }
}

/// `root` の台本ディレクトリ `script_dir` の写し（`.daihon.toml` を含む。ルートからの相対パス → 中身）。
pub fn snapshot(root: &Path, script_dir: &str) -> BTreeMap<String, String> {
    let dir = script_dir.trim_end_matches('/');
    let state_scripts = format!("{dir}/state/scripts/");
    let mut out = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string(root.join(CONFIG_FILE)) {
        out.insert(CONFIG_FILE.to_string(), text);
    }
    walk(root, dir, &state_scripts, &mut out);
    out
}

fn log_path(root: &Path) -> std::path::PathBuf {
    root.join(VISIT_DIR).join(VISIT_FILE)
}

fn read_log(root: &Path) -> Option<VisitLog> {
    let text = std::fs::read_to_string(log_path(root)).ok()?;
    serde_json::from_str(&text).ok()
}

/// 見た時点の記録の写しを読む（覚えた写しの中に、承認したときのペルソナを探すときに使う）。
pub fn remembered_snapshots(root: &Path) -> Vec<BTreeMap<String, String>> {
    let Some(log) = read_log(root) else { return Vec::new() };
    let mut v = vec![log.latest];
    if let Some(b) = log.base {
        v.push(b);
    }
    v
}

/// ページを出す時点を記録し、この回の比べる相手を返す。
///
/// `gap` 以上あいていれば新しい見た回に入り、前の回の最後に出した時点を比べる相手にする。
pub fn take_visit(root: &Path, script_dir: &str, gap: Duration) -> CoreResult<VisitBase> {
    let _guard = VISIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_millis();
    let now_t = parse_time(&now).expect("now parses");
    let latest = snapshot(root, script_dir);
    let prev = read_log(root);
    let log = match prev {
        None => VisitLog {
            daihon_view_visits: 1,
            last_seen_at: now.clone(),
            visit_started_at: now.clone(),
            base_seen_at: None,
            base: None,
            latest,
        },
        Some(prev) => {
            let elapsed = parse_time(&prev.last_seen_at).map(|t| now_t.signed_duration_since(t));
            let new_visit = match elapsed {
                Some(d) => d.num_milliseconds() < 0 || d.num_milliseconds() as u128 >= gap.as_millis(),
                None => true,
            };
            if new_visit {
                VisitLog {
                    daihon_view_visits: 1,
                    last_seen_at: now.clone(),
                    visit_started_at: now.clone(),
                    base_seen_at: Some(prev.last_seen_at),
                    base: Some(prev.latest),
                    latest,
                }
            } else {
                VisitLog { last_seen_at: now.clone(), latest, ..prev }
            }
        }
    };
    let dir = root.join(VISIT_DIR);
    let ignore = dir.join(".gitignore");
    if !ignore.exists() {
        atomic_write(&ignore, "# daihon view が見た時点を覚える場所（手元だけ。git には載せない）\n*\n")
            .map_err(|e| CoreError::Io(format!("{}: {e}", ignore.display())))?;
    }
    let path = log_path(root);
    let text = serde_json::to_string(&log).map_err(|e| CoreError::Invalid(e.to_string()))?;
    atomic_write(&path, &text).map_err(|e| CoreError::Io(format!("{}: {e}", path.display())))?;
    Ok(match (log.base_seen_at, log.base) {
        (Some(seen_at), Some(files)) => VisitBase::Previous { seen_at, files: MemSource::new(files) },
        _ => VisitBase::First,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_parses() {
        assert_eq!(parse_visit_gap("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_visit_gap("2s").unwrap(), Duration::from_secs(2));
        assert_eq!(parse_visit_gap("1h").unwrap(), Duration::from_secs(3600));
        assert_eq!(parse_visit_gap("30").unwrap(), Duration::from_secs(1800));
        assert!(parse_visit_gap("x").is_err());
        assert!(parse_visit_gap("3d").is_err());
    }

    #[test]
    fn visits_are_split_by_gap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("daihon/state/scripts/a")).unwrap();
        std::fs::write(root.join("daihon/scenarios.md"), "one\n").unwrap();
        std::fs::write(root.join("daihon/state/scripts/a/s1-c1.sh"), "#!/bin/sh\n").unwrap();

        assert!(matches!(take_visit(root, "daihon", Duration::from_secs(600)).unwrap(), VisitBase::First));
        assert!(root.join(".daihon/.gitignore").exists());
        // 同じ回の中ではずっと比べる相手が無い
        std::fs::write(root.join("daihon/scenarios.md"), "two\n").unwrap();
        assert!(matches!(take_visit(root, "daihon", Duration::from_secs(600)).unwrap(), VisitBase::First));
        // 間があいたら、前の回の最後の写しと比べる
        std::fs::write(root.join("daihon/scenarios.md"), "three\n").unwrap();
        let VisitBase::Previous { files, .. } = take_visit(root, "daihon", Duration::ZERO).unwrap() else { panic!("new visit") };
        assert_eq!(files.files.get("daihon/scenarios.md").map(String::as_str), Some("two\n"));
        assert!(!files.files.keys().any(|k| k.contains("state/scripts")));
        // 同じ回の中で開き直しても、比べる相手は変わらない
        std::fs::write(root.join("daihon/scenarios.md"), "four\n").unwrap();
        let VisitBase::Previous { files, .. } = take_visit(root, "daihon", Duration::from_secs(600)).unwrap() else { panic!("same visit") };
        assert_eq!(files.files.get("daihon/scenarios.md").map(String::as_str), Some("two\n"));
    }
}
