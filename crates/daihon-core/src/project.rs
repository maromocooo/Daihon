//! 版の判定と読み込み（仕様 9.2）。読み込みは寛容に行い、モデルと指摘の両方を返す。

use std::fmt;
use std::path::{Path, PathBuf};

use crate::common::join_rel;
use crate::config::{CONFIG_FILE, CoreConfig};
use crate::issue::{Issue, Report};
use crate::script::{Script, Version};
use crate::source::{FsSource, ScriptSource};
use crate::state::State;

/// daihon-core のエラー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// 台本が見つからない。
    NotFound(String),
    /// 受け付けられない入力（`by` に必要な根拠がない、など）。
    Invalid(String),
    /// この版では使えない操作（v1 のプロジェクトで先行調査を記録する、など）。
    Unsupported(String),
    /// 読み書きの失敗。
    Io(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::NotFound(m) => write!(f, "台本が見つかりません: {m}"),
            CoreError::Invalid(m) => write!(f, "受け付けられません: {m}"),
            CoreError::Unsupported(m) => write!(f, "この版では使えません: {m}"),
            CoreError::Io(m) => write!(f, "読み書きに失敗しました: {m}"),
        }
    }
}

impl std::error::Error for CoreError {}

pub type CoreResult<T> = Result<T, CoreError>;

/// 版の判定の結果。`dir` はルートからの相対パス。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detected {
    V2 { dir: String },
    V1 { dir: String },
    None,
}

/// 9.2 の手順で版を判定する。
pub fn detect(src: &dyn ScriptSource, cfg: &CoreConfig) -> Detected {
    if src.is_file(&join_rel(&cfg.script_dir, "spec.md")) {
        return Detected::V2 { dir: cfg.script_dir.clone() };
    }
    let has_v1 = src.list(&cfg.scenarios_dir).iter().any(|n| n.ends_with(".md"));
    if has_v1 {
        Detected::V1 { dir: cfg.scenarios_dir.clone() }
    } else {
        Detected::None
    }
}

/// 読み込んだ台本と、その指摘。
#[derive(Debug, Clone)]
pub struct Project {
    /// リポジトリのルート（書き込みに使う）。メモリから読んだときは空。
    pub root: PathBuf,
    pub config: CoreConfig,
    pub script: Script,
    /// 形式チェックの結果（読み込みの指摘と、ファイルをまたぐ指摘）。
    pub report: Report,
}

impl Project {
    /// ルートの `.daihon.toml` と 9.2 の手順で台本を探して読む。
    pub fn open(root: impl AsRef<Path>) -> CoreResult<Project> {
        let root = root.as_ref();
        let src = FsSource::new(root);
        let mut p = Self::load(&src)?;
        p.root = root.to_path_buf();
        if p.script.version == Version::V1 {
            p.report = v1_report(&src, Some(root), &p.script.dir, p.report.issues);
        }
        p.refresh_originals();
        Ok(p)
    }

    /// 原本の場所の今のファイルを読み直す（記録に出てくる原本の場所だけ。[`crate::originals`]）。
    /// ルートのない読み込み（git の過去の時点など）では何もしない。
    pub fn refresh_originals(&mut self) {
        if self.root.as_os_str().is_empty() {
            return;
        }
        self.script.originals_now = Some(crate::originals::OriginalsNow::scan_for_state(&self.root, &self.script.state));
    }

    /// 任意の読み出し元から読む（git の過去の時点など）。`root` は空になる。
    pub fn load(src: &dyn ScriptSource) -> CoreResult<Project> {
        let cfg = CoreConfig::load(src);
        match detect(src, &cfg) {
            Detected::V2 { dir } => Ok(Self::load_v2(src, &cfg, &dir)),
            Detected::V1 { dir } => Ok(Self::load_v1(src, &cfg, &dir)),
            Detected::None => Err(CoreError::NotFound(format!(
                "{}/spec.md も {}/*.md もありません",
                cfg.script_dir, cfg.scenarios_dir
            ))),
        }
    }

    /// v2 の台本ディレクトリを指定して読む。
    pub fn load_v2(src: &dyn ScriptSource, cfg: &CoreConfig, dir: &str) -> Project {
        let loaded = crate::v2::load(src, dir, cfg);
        let mut issues = loaded.issues;
        issues.extend(crate::validate::validate_v2(&loaded.script));
        let mut report = Report { issues };
        report.sort();
        Project { root: PathBuf::new(), config: cfg.clone(), script: loaded.script, report }
    }

    /// v1 のシナリオの置き場所を指定して読む（寛容な読み込み。厳密な形式チェックは `Project::open` が加える）。
    pub fn load_v1(src: &dyn ScriptSource, cfg: &CoreConfig, dir: &str) -> Project {
        let mut issues = Vec::new();
        let loaded = crate::legacy::load_dir(src, dir, &mut issues);
        let mut state = State::default();
        let mut scenarios = Vec::new();
        for sc in loaded {
            state.scenarios.insert(sc.entry.id.clone(), sc.state);
            scenarios.push(sc.entry);
        }
        let mut files = std::collections::BTreeSet::new();
        for name in src.list(dir) {
            files.insert(join_rel(dir, &name));
        }
        let script = Script {
            version: Version::V1,
            dir: dir.to_string(),
            spec: None,
            personas: Vec::new(),
            scenarios,
            spikes: Vec::new(),
            triage: Vec::new(),
            state,
            files,
            scripts: Default::default(),
            originals_now: None,
        };
        let report = v1_report(src, None, dir, issues);
        Project { root: PathBuf::new(), config: cfg.clone(), script, report }
    }

    /// `daihon validate <パス>` のための読み込み（9.2 の後半）。
    ///
    /// - `spec.md` のあるディレクトリ、またはその中のファイル → v2（ファイルなら、そのファイルの指摘だけを残す）
    /// - それ以外のディレクトリ・ファイル → v1
    pub fn open_path(path: impl AsRef<Path>) -> CoreResult<Project> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(CoreError::NotFound(format!("{} がありません", path.display())));
        }
        let start = if path.is_dir() { path.to_path_buf() } else { path.parent().unwrap_or(Path::new(".")).to_path_buf() };
        let mut cursor = Some(start.as_path());
        while let Some(dir) = cursor {
            if is_v2_spec(&dir.join("spec.md")) {
                let mut p = open_v2_dir(dir)?;
                if path.is_file() {
                    let rel = rel_to(&p.root, path);
                    p.report.issues.retain(|i| i.path.as_deref() == Some(rel.as_str()));
                }
                return Ok(p);
            }
            if path.is_dir() {
                break;
            }
            cursor = dir.parent();
        }
        // v1。
        let (root, dir) = if path.is_dir() {
            (path.to_path_buf(), ".".to_string())
        } else {
            (path.parent().unwrap_or(Path::new(".")).to_path_buf(), ".".to_string())
        };
        let src = FsSource::new(&root);
        let cfg = CoreConfig { scenarios_dir: dir.clone(), ..CoreConfig::default() };
        let mut p = Self::load_v1(&src, &cfg, &dir);
        p.root = root.clone();
        let mut report = if path.is_dir() {
            v1_report(&src, Some(&root), &dir, p.report.issues)
        } else {
            v1_file_report(path)
        };
        report.sort();
        p.report = report;
        Ok(p)
    }

    /// ディスクから読み直す。
    pub fn reload(&mut self) -> CoreResult<()> {
        let fresh = if self.script.version == Version::V2 {
            let src = FsSource::new(&self.root);
            let mut p = Self::load_v2(&src, &self.config, &self.script.dir);
            p.root = self.root.clone();
            p
        } else {
            let src = FsSource::new(&self.root);
            let mut p = Self::load_v1(&src, &self.config, &self.script.dir);
            p.report = v1_report(&src, Some(&self.root), &self.script.dir, p.report.issues);
            p.root = self.root.clone();
            p
        };
        *self = fresh;
        self.refresh_originals();
        Ok(())
    }

    /// ルートからの相対パスを絶対パスにする。
    pub fn abs(&self, rel: &str) -> PathBuf {
        if rel.is_empty() || rel == "." { self.root.clone() } else { self.root.join(rel) }
    }

    pub fn version(&self) -> Version {
        self.script.version
    }
}

/// `path`（ファイルまたはディレクトリ）を含む v2 の台本ディレクトリを探す（`spec.md` に `daihon:` があるディレクトリ）。
pub fn find_v2_dir(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() { path.to_path_buf() } else { path.parent()?.to_path_buf() };
    if is_v2_spec(&start.join("spec.md")) {
        return Some(start);
    }
    if path.is_dir() {
        return None;
    }
    let mut cursor = start.parent();
    while let Some(dir) = cursor {
        if is_v2_spec(&dir.join("spec.md")) {
            return Some(dir.to_path_buf());
        }
        cursor = dir.parent();
    }
    None
}

fn is_v2_spec(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .map(|t| {
            let doc = crate::md::split_doc(&t);
            doc.front_matter.is_some_and(|m| m.contains_key("daihon"))
                || doc.raw_front_matter.iter().any(|l| l.starts_with("daihon:"))
        })
        .unwrap_or(false)
}

fn rel_to(root: &Path, path: &Path) -> String {
    let abs = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (r, p) = (abs(root), abs(path));
    match p.strip_prefix(&r) {
        Ok(rest) => rest.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// v2 の台本ディレクトリ（絶対パス）を読む。ルートは `.daihon.toml` の `script_dir` が一致する祖先、なければ親。
fn open_v2_dir(dir: &Path) -> CoreResult<Project> {
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut cursor = canon.parent();
    while let Some(anc) = cursor {
        if anc.join(CONFIG_FILE).is_file() {
            let src = FsSource::new(anc);
            let cfg = CoreConfig::load(&src);
            if std::fs::canonicalize(anc.join(&cfg.script_dir)).ok().as_deref() == Some(canon.as_path()) {
                let mut p = Project::load_v2(&src, &cfg, &cfg.script_dir);
                p.root = anc.to_path_buf();
                return Ok(p);
            }
        }
        cursor = anc.parent();
    }
    let parent = canon.parent().unwrap_or(Path::new("/")).to_path_buf();
    let name = canon.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into());
    let src = FsSource::new(&parent);
    let cfg = CoreConfig { script_dir: name.clone(), ..CoreConfig::default() };
    let mut p = Project::load_v2(&src, &cfg, &name);
    p.root = parent;
    Ok(p)
}

fn convert_v1_issue(root: Option<&Path>, i: crate::model::ValidationIssue) -> Issue {
    let path = i.path.map(|p| match root {
        Some(r) => p.strip_prefix(r).map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string_lossy().into_owned()),
        None => p.to_string_lossy().into_owned(),
    });
    Issue::new("V1-FORMAT", path.as_deref(), i.line, i.message)
}

/// v1 の厳密な形式チェック（1〜7 章）に、寛容な読み込みの警告を足す。
fn v1_report(src: &dyn ScriptSource, root: Option<&Path>, dir: &str, lenient: Vec<Issue>) -> Report {
    let mut issues = lenient;
    match root {
        Some(r) => {
            let abs = if dir == "." { r.to_path_buf() } else { r.join(dir) };
            let rep = crate::model::validate_path(&abs);
            for f in rep.files {
                issues.extend(f.issues.into_iter().map(|i| convert_v1_issue(Some(r), i)));
            }
            issues.extend(rep.cross_file_issues.into_iter().map(|i| convert_v1_issue(Some(r), i)));
        }
        None => {
            for name in src.list(dir).into_iter().filter(|n| n.ends_with(".md")) {
                let rel = join_rel(dir, &name);
                if let Some(text) = src.read(&rel)
                    && let Err(errs) = crate::model::validate_str(&text, Some(Path::new(&rel)))
                {
                    issues.extend(errs.into_iter().map(|i| convert_v1_issue(None, i)));
                }
            }
        }
    }
    let mut report = Report { issues };
    report.sort();
    report
}

fn v1_file_report(path: &Path) -> Report {
    let mut issues = Vec::new();
    if let Err(errs) = crate::model::validate_file(path) {
        let root = path.parent();
        issues.extend(errs.into_iter().map(|i| convert_v1_issue(root, i)));
    }
    Report { issues }
}
