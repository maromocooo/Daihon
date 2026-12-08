//! v1 と v2 を同じ形で扱う台本のモデル（中身）。状態は [`crate::state`]。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Serialize, Serializer};

pub use crate::model::scenario::Priority;
use crate::state::State;

/// 形式の版。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Version {
    V1,
    V2,
}

/// チェックの検証区分。`Other` は v1 を寛容に読んだときだけ（区分がない・未知）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Auto,
    Manual,
    Other,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Manual => "manual",
            Mode::Other => "other",
        }
    }

    /// 導出で「自動の項目」として数えるか（`Other` は自動として扱う）。
    pub fn counts_as_auto(self) -> bool {
        !matches!(self, Mode::Manual)
    }
}

/// 依存先（`after:`）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dependency {
    Scenario(String),
    Spike(String),
}

impl Dependency {
    pub fn parse(s: &str) -> Self {
        match s.strip_prefix("spike:") {
            Some(id) => Dependency::Spike(id.to_string()),
            None => Dependency::Scenario(s.to_string()),
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Dependency::Scenario(id) | Dependency::Spike(id) => id,
        }
    }
}

impl fmt::Display for Dependency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Dependency::Scenario(id) => f.write_str(id),
            Dependency::Spike(id) => write!(f, "spike:{id}"),
        }
    }
}

impl Serialize for Dependency {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// 台本全体。
#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub version: Version,
    /// 台本ディレクトリ（v2）または v1 のシナリオの置き場所。ルートからの相対パス。
    pub dir: String,
    /// v2 の `spec.md`。
    pub spec: Option<Spec>,
    pub personas: Vec<Persona>,
    /// 一覧の順（稼働中のあとに見送り）。
    pub scenarios: Vec<ScenarioEntry>,
    pub spikes: Vec<Spike>,
    pub triage: Vec<TriageEntry>,
    pub state: State,
    /// 台本ディレクトリの中にあるファイル（ルートからの相対パス）。
    #[serde(skip)]
    pub files: BTreeSet<String>,
    /// 再実行用スクリプト（ルートからの相対パス → 見出し行）。
    #[serde(skip)]
    pub scripts: BTreeMap<String, crate::v2::ScriptHeader>,
    /// 原本の場所の今のファイル（ファイルシステムから読んだときだけ。記録の「通った」が
    /// 原本の場所の変わる前のものかを見るのに使う。[`crate::originals`]）。
    #[serde(skip)]
    pub originals_now: Option<crate::originals::OriginalsNow>,
}

impl Script {
    pub fn scenario(&self, id: &str) -> Option<&ScenarioEntry> {
        self.scenarios.iter().find(|s| s.id == id)
    }

    pub fn persona(&self, id: &str) -> Option<&Persona> {
        self.personas.iter().find(|p| p.id == id)
    }

    pub fn spike(&self, id: &str) -> Option<&Spike> {
        self.spikes.iter().find(|s| s.id == id)
    }

    /// 稼働中のシナリオ。
    pub fn active_scenarios(&self) -> impl Iterator<Item = &ScenarioEntry> {
        self.scenarios.iter().filter(|s| !s.declined)
    }

    /// 台本ディレクトリの中の相対パスを、ルートからの相対パスにする。
    pub fn rel(&self, inner: &str) -> String {
        crate::common::join_rel(&self.dir, inner)
    }

    /// v2 の状態ディレクトリ（ルートからの相対パス）。
    pub fn state_dir(&self) -> String {
        self.rel("state")
    }

    /// 表示名（spec の title、なければ project、v1 では台本ディレクトリ）。
    pub fn title(&self) -> String {
        match &self.spec {
            Some(spec) => spec.title.clone().unwrap_or_else(|| spec.project.clone()),
            None => self.dir.clone(),
        }
    }
}

/// `spec.md`。
#[derive(Debug, Clone, Serialize)]
pub struct Spec {
    pub path: String,
    /// front matter の `daihon`（整数でなければ `None`）。
    pub daihon: Option<i64>,
    pub project: String,
    pub title: Option<String>,
    /// `## 目的` の本文。
    pub purpose: String,
    /// 本文全体（front matter を除く）。
    pub body: String,
}

/// ペルソナ。
#[derive(Debug, Clone, Serialize)]
pub struct Persona {
    pub id: String,
    pub name: String,
    pub path: String,
    /// ファイル全体。
    pub raw: String,
    /// ペルソナのハッシュ（11.7）。
    pub hash: String,
    /// `## ` 見出し → 本文。
    pub sections: BTreeMap<String, String>,
}

/// 一覧の行 1 つ（稼働中または見送り）と、その詳細。
#[derive(Debug, Clone, Serialize)]
pub struct ScenarioEntry {
    pub id: String,
    /// 1 行の説明（v1 では title）。
    pub summary: String,
    pub priority: Option<Priority>,
    pub personas: Vec<String>,
    pub declined: bool,
    pub reason: Option<String>,
    pub risk: Vec<String>,
    pub after: Vec<Dependency>,
    pub tags: Vec<String>,
    /// グループ見出し（`### …`）。
    pub group: Option<String>,
    /// 一覧（v2）での行番号。
    pub line: Option<usize>,
    pub detail: Option<Detail>,
    /// v1 から読んだときの情報。
    pub legacy: Option<Legacy>,
}

impl ScenarioEntry {
    pub fn checks(&self) -> impl Iterator<Item = &Check> {
        self.detail.iter().flat_map(|d| d.steps.iter().flat_map(|s| s.checks.iter()))
    }

    pub fn check(&self, id: &str) -> Option<&Check> {
        self.checks().find(|c| c.id == id)
    }

    /// 通し稽古用の目的のハッシュ（11.7）。
    pub fn purpose_hash(&self) -> String {
        let overview = self.detail.as_ref().map_or("", |d| d.overview.as_str());
        crate::common::purpose_hash(&self.summary, &self.personas, overview)
    }

    /// 先頭のペルソナ（主なペルソナ）。
    pub fn primary_persona(&self) -> Option<&str> {
        self.personas.first().map(String::as_str)
    }
}

/// シナリオの詳細（v2 の `scenarios/<id>.md`、または v1 のファイルの本文）。
#[derive(Debug, Clone, Serialize)]
pub struct Detail {
    pub path: String,
    pub hosts: Vec<String>,
    /// `## 概要` の本文。
    pub overview: String,
    pub requirements: Vec<Requirement>,
    pub steps: Vec<Step>,
    /// `## 変更の要約` の行（`- <YYYY-MM-DD>: <何が変わったか>`）。書いた順。
    /// 人が読むための添え書きなので、定義のハッシュにも `daihon diff` にも入れない。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub change_notes: Vec<ChangeNote>,
}

/// `## 変更の要約` の 1 行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeNote {
    /// `YYYY-MM-DD`。
    pub date: String,
    /// 何が変わったかの 1 行。
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Requirement {
    pub id: String,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub number: usize,
    pub title: String,
    pub line: usize,
    pub checks: Vec<Check>,
}

/// チェック 1 つ（定義）。
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub id: String,
    pub mode: Mode,
    /// 人が要る理由（`[manual:…]`）。
    pub reasons: Vec<String>,
    pub foundation: bool,
    /// 本文（区分と id を除いたもの）。
    pub text: String,
    /// 操作（区切りがなければ空）。
    pub operation: String,
    /// 期待（区切りがなければ本文全体）。
    pub expect: String,
    pub covers: Vec<String>,
    /// 補助行 `spike:`。このチェックを人が通せば残りの条件が満たされる、条件つき可の先行調査（15.6）。
    /// 定義ハッシュには入らない。書けるのは `manual` のチェックだけ。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spikes: Vec<String>,
    /// 補助行 `spike:` の行番号（無ければ 0）。
    #[serde(skip)]
    pub spike_line: usize,
    /// 補助行 `title:`。人が読むための短い見出し（15.6）。見た目だけなので定義ハッシュには入らない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 補助行 `steps:`。人の確認ですること（3 手まで、15.6）。人の確認では定義ハッシュに入る。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// 補助行 `ok:`。人の確認の、こうなれば OK（1 行、15.6）。人の確認では定義ハッシュに入る。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<String>,
    pub line: usize,
    /// 定義ハッシュ（11.7）。
    pub def_hash: String,
}

/// v1 のファイルから読んだときの付加情報。
#[derive(Debug, Clone, Serialize)]
pub struct Legacy {
    pub path: String,
    pub togaki: bool,
    pub parent: Option<String>,
    pub attach_step: Option<usize>,
    /// ファイルに書かれていた `status`。
    pub status: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_checked_by: Option<String>,
    pub notified_pass_at: Option<String>,
    /// front matter のすべてのキー（`kantoku_plan_id` などの未定義のキーを含む）。
    pub front_matter: serde_json::Map<String, serde_json::Value>,
    /// ステップごとに書かれていた `status`。
    pub step_statuses: Vec<Option<String>>,
    /// チェック id → 書かれていた状態記号（` `・`x`・`X`・`!`・`-`・`~` など）。
    pub markers: BTreeMap<String, String>,
}

/// 先行調査の定義。
#[derive(Debug, Clone, Serialize)]
pub struct Spike {
    pub id: String,
    pub path: String,
    pub deadline: Option<String>,
    pub risk: Vec<String>,
    pub question: String,
    /// （id、条件、行番号）。
    pub criteria: Vec<(String, String, usize)>,
    pub def_hash: String,
    pub sections: BTreeMap<String, String>,
}

/// 発見の仕分け 1 行。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Applied,
    Declined,
}

#[derive(Debug, Clone, Serialize)]
pub struct TriageEntry {
    pub finding: String,
    pub disposition: Disposition,
    pub refs: Vec<Dependency>,
    pub note: String,
    pub line: usize,
}
