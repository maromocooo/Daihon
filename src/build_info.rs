//! `daihon build-info`: the build information of this binary, in the same
//! shape as `kantoku build-info` and `sakka build-info`.
//!
//! The binary carries the commit, the source folder (the whole repository,
//! with `daihon-core` in it) and the source hash it was built from
//! (`build.rs`). `build-info` hashes the source now with the same rule
//! (`source_hash.rs`) and says whether they are the same — by contents, never
//! by file times. `DAIHON_BUILD_SOURCE` points the check at another folder.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::source_hash;

/// The tool's name in `build-info`.
const NAME: &str = "daihon";

/// Environment variable naming the folder to compare as the source now.
pub const BUILD_SOURCE_ENV: &str = "DAIHON_BUILD_SOURCE";

/// Whether the binary matches the source now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceCheck {
    Same,
    Different,
    Unknown,
}

impl SourceCheck {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Different => "different",
            Self::Unknown => "unknown",
        }
    }
}

/// The build information of this binary.
#[derive(Debug, Clone)]
pub struct BuildInfo {
    pub version: String,
    pub commit: Option<String>,
    /// The source folder built from.
    pub built_source: String,
    /// The folder compared as the source now (`DAIHON_BUILD_SOURCE`, else `built_source`).
    pub source: String,
    pub source_hash: String,
    pub source_hash_now: Option<String>,
    pub source_check: SourceCheck,
}

impl BuildInfo {
    /// This binary, compared with the source now.
    pub fn current() -> Self {
        let override_source = std::env::var_os(BUILD_SOURCE_ENV)
            .filter(|v| !v.is_empty())
            .map(|v| absolute(Path::new(&v)).display().to_string());
        Self::compare(
            env!("DAIHON_BUILT_SOURCE"),
            env!("DAIHON_BUILT_SOURCE_HASH"),
            env!("DAIHON_BUILT_COMMIT"),
            override_source,
        )
    }

    fn compare(built_source: &str, source_hash: &str, commit: &str, override_source: Option<String>) -> Self {
        let built_source = built_source.to_string();
        let source_hash = source_hash.to_string();
        let commit = Some(commit.to_string()).filter(|c| !c.is_empty());
        let source = override_source.unwrap_or_else(|| built_source.clone());
        let source_hash_now = source_hash::source_hash(Path::new(&source));
        let source_check = match &source_hash_now {
            None => SourceCheck::Unknown,
            Some(_) if source_hash.is_empty() => SourceCheck::Unknown,
            Some(now) if *now == source_hash => SourceCheck::Same,
            Some(_) => SourceCheck::Different,
        };
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit,
            built_source,
            source,
            source_hash,
            source_hash_now,
            source_check,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": NAME,
            "version": self.version,
            "commit": self.commit,
            "source": self.source,
            "source_hash": self.source_hash,
            "source_hash_now": self.source_hash_now,
            "source_check": self.source_check.as_str(),
        })
    }

    pub fn render_text(&self) -> String {
        let mut o = String::new();
        o.push_str(&format!("{NAME} {}\n", self.version));
        o.push_str(&format!(
            "作ったときの commit: {}\n",
            self.commit.as_deref().unwrap_or("分からない（git が無かった）")
        ));
        o.push_str(&format!("作ったときのソースの場所: {}\n", self.built_source));
        o.push_str(&format!("作ったときのソースのハッシュ: {}\n", self.source_hash));
        if self.source != self.built_source {
            o.push_str(&format!("いまのソースの場所（{BUILD_SOURCE_ENV}）: {}\n", self.source));
        }
        o.push_str(&format!(
            "いまのソースのハッシュ: {}\n",
            self.source_hash_now
                .as_deref()
                .unwrap_or("分からない（ソースの場所が無い・読めない）")
        ));
        let verdict = match self.source_check {
            SourceCheck::Same => "同じ".to_string(),
            SourceCheck::Different => "違う（作り直すと、いまのソースの中身になる）".to_string(),
            SourceCheck::Unknown => format!("比べられない（{} を読めない）", self.source),
        };
        o.push_str(&format!("いまのソースと: {verdict}\n"));
        o
    }
}

/// `daihon build-info [--json]`: always exit code 0.
pub fn run(json: bool) {
    let info = BuildInfo::current();
    if json {
        println!("{}", serde_json::to_string_pretty(&info.to_json()).unwrap_or_default());
    } else {
        print!("{}", info.render_text());
    }
}

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_build_has_the_shared_shape() {
        let i = BuildInfo::current();
        let j = i.to_json();
        let mut keys: Vec<&String> = j.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["commit", "name", "source", "source_check", "source_hash", "source_hash_now", "version"]
        );
        assert_eq!(j["name"], NAME);
        assert!(i.source_hash.starts_with("sha256:") && i.source_hash.len() == 71, "{}", i.source_hash);
        assert!(Path::new(&i.built_source).join("Cargo.toml").is_file());
    }

    #[test]
    fn compare_same_different_unknown() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.rs"), "fn a() {}\n").unwrap();
        let built = source_hash::source_hash(&src).unwrap();
        let s = src.display().to_string();

        let same = BuildInfo::compare(&s, &built, "", None);
        assert_eq!(same.source_check, SourceCheck::Same);
        assert_eq!(same.source_hash_now.as_deref(), Some(built.as_str()));
        assert!(same.commit.is_none());
        assert!(same.render_text().contains("同じ"));

        std::fs::write(src.join("a.rs"), "fn a() {}\n// changed\n").unwrap();
        assert_eq!(BuildInfo::compare(&s, &built, "", None).source_check, SourceCheck::Different);

        let none = d.path().join("none").display().to_string();
        let unknown = BuildInfo::compare(&s, &built, "", Some(none.clone()));
        assert_eq!(unknown.source_check, SourceCheck::Unknown);
        assert!(unknown.source_hash_now.is_none());
        assert_eq!(unknown.to_json()["source"], none);
        assert!(unknown.to_json()["source_hash_now"].is_null());
    }
}
