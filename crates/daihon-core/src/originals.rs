//! 原本の場所（試験台・見本の原本を置く場所）の指紋。
//!
//! 見張り（Kantoku）は、チェックを「通った」と記録するときに、原本の場所のファイルの指紋を
//! 記録の根拠（`evidence.originals`）に残す。
//!
//! ```json
//! "evidence": {
//!   "originals": {
//!     "dirs": ["testbed"],
//!     "files": { "testbed/sample-cli": "sha256:…" }
//!   }
//! }
//! ```
//!
//! - `dirs` は原本の場所（リポジトリのルートからの相対パス。フォルダでもファイルでもよい）。
//!   どこが原本の場所かはプロダクトごとに Kantoku の設定（`.kantoku-guard.json` の `original_dirs`）で決める。
//! - `files` は、そのときの原本の場所にあったファイル（ルートからの相対パス・`/` 区切り）と、
//!   中身（バイト列）の SHA-256（`sha256:<16 進>`）。
//!
//! 台本を読むとき（[`crate::Project::open`]）に、記録に出てくる原本の場所の今のファイルを読み、
//! 記録のときから変わった（中身が違う・増えた・消えた）ファイルがあれば、その記録の「通った」は
//! 検証待ちとして見せる（commit したかどうかは問わない）。指紋のない記録は今までどおり。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::state::{Record, RecordState, State};

/// 記録の根拠（`evidence`）の中で、原本の場所の指紋を置くキー。
pub const EVIDENCE_KEY: &str = "originals";

/// 記録を付けたときの、原本の場所の指紋。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginalsStamp {
    /// 原本の場所（ルートからの相対パス）。
    #[serde(default)]
    pub dirs: Vec<String>,
    /// ファイル（ルートからの相対パス）→ 中身の `sha256:<16 進>`。
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

impl OriginalsStamp {
    /// `root` の下の原本の場所 `dirs` の、今の指紋を取る。
    pub fn capture(root: &Path, dirs: &[String]) -> Self {
        let dirs: Vec<String> = dirs.iter().map(|d| normalize_rel(d)).filter(|d| !d.is_empty() && d != ".").collect();
        let mut files = BTreeMap::new();
        for d in &dirs {
            scan(root, d, &mut files);
        }
        Self { dirs, files }
    }

    /// 記録の根拠から指紋を取り出す。無い・読めないときは `None`。
    pub fn from_record(r: &Record) -> Option<Self> {
        let v = r.evidence.extra.get(EVIDENCE_KEY)?;
        let s: Self = serde_json::from_value(v.clone()).ok()?;
        (!s.dirs.is_empty()).then_some(s)
    }

    /// 記録の根拠（`evidence.extra`）に入れる値。
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// 台本を読んだときの、原本の場所の今のファイル（記録に出てくる原本の場所だけを読む）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginalsNow {
    /// 読んだ原本の場所。
    pub scanned: BTreeSet<String>,
    /// ファイル（ルートからの相対パス）→ 中身の `sha256:<16 進>`。
    pub files: BTreeMap<String, String>,
}

impl OriginalsNow {
    /// 状態の「通った」の記録に出てくる原本の場所を、`root` の下で読む。
    pub fn scan_for_state(root: &Path, state: &State) -> Self {
        let mut dirs: BTreeSet<String> = BTreeSet::new();
        for st in state.scenarios.values() {
            for ce in st.checks.values() {
                if let Some(s) = ce.result.as_ref().filter(|r| r.state == RecordState::Passed).and_then(OriginalsStamp::from_record) {
                    dirs.extend(s.dirs);
                }
            }
        }
        let mut files = BTreeMap::new();
        for d in &dirs {
            scan(root, d, &mut files);
        }
        Self { scanned: dirs, files }
    }

    /// 記録のときの指紋から変わったファイル（中身が違う・増えた・消えた。名前順）。
    /// 読んでいない原本の場所が指紋にあるときは、比べられないので空を返す。
    pub fn changed(&self, stamp: &OriginalsStamp) -> Vec<String> {
        if stamp.dirs.iter().any(|d| !self.scanned.contains(&normalize_rel(d))) {
            return Vec::new();
        }
        let mut out: BTreeSet<String> = BTreeSet::new();
        for (f, h) in &stamp.files {
            if self.files.get(f) != Some(h) {
                out.insert(f.clone());
            }
        }
        for f in self.files.keys() {
            if stamp.dirs.iter().any(|d| under(f, &normalize_rel(d))) && !stamp.files.contains_key(f) {
                out.insert(f.clone());
            }
        }
        out.into_iter().collect()
    }

    /// 記録が「通った」で、原本の場所のファイルが記録のときから変わっていれば、そのファイル。
    pub fn changed_for(&self, record: &Record) -> Vec<String> {
        if record.state != RecordState::Passed {
            return Vec::new();
        }
        OriginalsStamp::from_record(record).map(|s| self.changed(&s)).unwrap_or_default()
    }
}

/// ファイル 1 つの中身（バイト列）の `sha256:<16 進>`。読めなければ `None`。
pub fn hash_file(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    Some(out)
}

fn normalize_rel(p: &str) -> String {
    let mut s = p.trim();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    s.trim_end_matches('/').to_string()
}

fn under(file: &str, dir: &str) -> bool {
    file == dir || file.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

/// `rel`（ファイルかフォルダ）の下のファイルを読んで `out` に足す。`.git` は読まない。
/// フォルダへのシンボリックリンクはたどらない（ファイルへのリンクは、指す先の中身を読む）。
fn scan(root: &Path, rel: &str, out: &mut BTreeMap<String, String>) {
    let path = root.join(rel);
    let Ok(meta) = std::fs::symlink_metadata(&path) else { return };
    if meta.is_dir() {
        let Ok(entries) = std::fs::read_dir(&path) else { return };
        let mut names: Vec<String> = entries.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for name in names {
            if name == ".git" {
                continue;
            }
            scan(root, &format!("{rel}/{name}"), out);
        }
    } else if meta.file_type().is_symlink() {
        if path.is_file() {
            if let Some(h) = hash_file(&path) {
                out.insert(rel.to_string(), h);
            }
        }
    } else if meta.is_file() {
        if let Some(h) = hash_file(&path) {
            out.insert(rel.to_string(), h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{By, Evidence};

    fn passed_with(stamp: &OriginalsStamp) -> Record {
        let mut evidence = Evidence::default();
        evidence.extra.insert(EVIDENCE_KEY.into(), stamp.to_value());
        Record {
            state: RecordState::Passed,
            by: By::Script,
            actor: None,
            at: None,
            def_hash: "sha256:x".into(),
            evidence,
            extra: Default::default(),
        }
    }

    fn now_for(root: &Path, dirs: &[&str]) -> OriginalsNow {
        let mut files = BTreeMap::new();
        for d in dirs {
            scan(root, d, &mut files);
        }
        OriginalsNow { scanned: dirs.iter().map(|d| d.to_string()).collect(), files }
    }

    #[test]
    fn a_changed_added_or_removed_file_in_the_original_place_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("testbed/sub")).unwrap();
        std::fs::write(root.join("testbed/sample-cli"), "#!/bin/sh\n").unwrap();
        std::fs::write(root.join("testbed/sub/a.txt"), "a").unwrap();
        std::fs::write(root.join("notes.txt"), "x").unwrap();
        let stamp = OriginalsStamp::capture(root, &["./testbed/".into()]);
        assert_eq!(stamp.dirs, vec!["testbed"]);
        assert_eq!(stamp.files.keys().cloned().collect::<Vec<_>>(), vec!["testbed/sample-cli", "testbed/sub/a.txt"]);
        let rec = passed_with(&stamp);
        assert_eq!(OriginalsStamp::from_record(&rec).as_ref(), Some(&stamp));
        assert!(now_for(root, &["testbed"]).changed_for(&rec).is_empty(), "変わっていなければ空");

        // 原本の場所の外が変わっても戻らない
        std::fs::write(root.join("notes.txt"), "y").unwrap();
        assert!(now_for(root, &["testbed"]).changed_for(&rec).is_empty());

        std::fs::write(root.join("testbed/sample-cli"), "#!/bin/sh\n# 足した行\n").unwrap();
        std::fs::write(root.join("testbed/new"), "n").unwrap();
        std::fs::remove_file(root.join("testbed/sub/a.txt")).unwrap();
        assert_eq!(
            now_for(root, &["testbed"]).changed_for(&rec),
            vec!["testbed/new", "testbed/sample-cli", "testbed/sub/a.txt"]
        );
        // 落ちた記録は対象にしない・読んでいない場所は比べない
        let mut failed = rec.clone();
        failed.state = RecordState::Failed;
        assert!(now_for(root, &["testbed"]).changed_for(&failed).is_empty());
        assert!(now_for(root, &["other"]).changed_for(&rec).is_empty());
    }

    #[test]
    fn a_record_without_a_stamp_is_left_alone() {
        let rec = Record {
            state: RecordState::Passed,
            by: By::Script,
            actor: None,
            at: None,
            def_hash: "sha256:x".into(),
            evidence: Evidence::default(),
            extra: Default::default(),
        };
        assert!(OriginalsStamp::from_record(&rec).is_none());
        assert!(OriginalsNow::default().changed_for(&rec).is_empty());
    }
}
