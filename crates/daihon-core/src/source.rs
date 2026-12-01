//! 台本の読み出し元。ファイルシステムと、メモリ上のファイルの集まり（git の過去の時点など）を同じ口で扱う。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// リポジトリのルートからの相対パス（`/` 区切り）でファイルを読む口。
pub trait ScriptSource {
    /// ファイルの中身。なければ `None`。
    fn read(&self, rel: &str) -> Option<String>;
    /// ディレクトリの直下にあるファイルとディレクトリの名前（並びは名前順）。なければ空。
    fn list(&self, rel_dir: &str) -> Vec<String>;
    /// ディレクトリか。
    fn is_dir(&self, rel: &str) -> bool;
    /// ファイルか。
    fn is_file(&self, rel: &str) -> bool {
        self.read(rel).is_some()
    }
    /// 実行権限のあるファイルか（分からない場合は `true`）。
    fn is_executable(&self, _rel: &str) -> bool {
        true
    }
}

fn resolve(root: &Path, rel: &str) -> PathBuf {
    if rel.is_empty() || rel == "." {
        root.to_path_buf()
    } else {
        root.join(rel)
    }
}

/// ファイルシステムから読む。
#[derive(Debug, Clone)]
pub struct FsSource {
    pub root: PathBuf,
}

impl FsSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl ScriptSource for FsSource {
    fn read(&self, rel: &str) -> Option<String> {
        let path = resolve(&self.root, rel);
        if !path.is_file() {
            return None;
        }
        fs::read_to_string(path).ok()
    }

    fn list(&self, rel_dir: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(resolve(&self.root, rel_dir)) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn is_dir(&self, rel: &str) -> bool {
        resolve(&self.root, rel).is_dir()
    }

    fn is_file(&self, rel: &str) -> bool {
        resolve(&self.root, rel).is_file()
    }

    #[cfg(unix)]
    fn is_executable(&self, rel: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(resolve(&self.root, rel)).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
}

/// メモリ上のファイルの集まり（キーはルートからの相対パス）。
#[derive(Debug, Clone, Default)]
pub struct MemSource {
    pub files: BTreeMap<String, String>,
}

impl MemSource {
    pub fn new(files: BTreeMap<String, String>) -> Self {
        Self { files }
    }

    pub fn insert(&mut self, rel: impl Into<String>, contents: impl Into<String>) {
        self.files.insert(rel.into(), contents.into());
    }
}

fn dir_prefix(rel_dir: &str) -> String {
    let d = rel_dir.trim_end_matches('/');
    if d.is_empty() || d == "." { String::new() } else { format!("{d}/") }
}

impl ScriptSource for MemSource {
    fn read(&self, rel: &str) -> Option<String> {
        self.files.get(rel).cloned()
    }

    fn list(&self, rel_dir: &str) -> Vec<String> {
        let prefix = dir_prefix(rel_dir);
        let mut names: Vec<String> = self
            .files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix))
            .map(|rest| rest.split('/').next().unwrap_or(rest).to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    fn is_dir(&self, rel: &str) -> bool {
        let prefix = dir_prefix(rel);
        self.files.keys().any(|k| k.starts_with(&prefix))
    }
}
