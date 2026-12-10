//! 状態（仕様 18 章）。v2 では `state/` の JSON、v1 では本文の状態記号から作る。
//!
//! 定義していないキーは `extra` に入れて、書き戻すときも保持する。

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 記録の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordState {
    Passed,
    Failed,
    /// 検証待ちに戻した。
    Pending,
}

/// 何を根拠に付けたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Script,
    Judge,
    Model,
    Yakusha,
    Human,
    Legacy,
    /// CI の run を読んで分かったこと（18.1・18.8）。人の確認ではない。道具は run を確かめない。
    Ci,
}

impl By {
    pub fn as_str(self) -> &'static str {
        match self {
            By::Script => "script",
            By::Judge => "judge",
            By::Model => "model",
            By::Yakusha => "yakusha",
            By::Human => "human",
            By::Legacy => "legacy",
            By::Ci => "ci",
        }
    }
}

impl fmt::Display for By {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 根拠。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rehearsal: Option<String>,
    /// `virtual` または `real`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// `by: ci` の根拠: CI の run の URL（18.1）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_url: Option<String>,
    /// `by: ci` の根拠: run の commit。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// `by: ci` の根拠: ログで読んだテストの数（渡したときだけ）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<crate::ci::CiTests>,
    /// `by: ci` の根拠: 道具が run を確かめたか（いまの道具は確かめないので `false`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_checked: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Evidence {
    pub fn is_empty(&self) -> bool {
        *self == Evidence::default()
    }

    /// `env` の省略時の値を補った値。
    pub fn env_or_default(&self, by: By) -> &str {
        match self.env.as_deref() {
            Some(e) => e,
            None if by == By::Human => "real",
            None => "virtual",
        }
    }
}

/// 記録（チェックの結果・土台確認に共通の形）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub state: RecordState,
    pub by: By,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// `legacy` で日時が分からないときだけ省略できる。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub def_hash: String,
    #[serde(default, skip_serializing_if = "Evidence::is_empty")]
    pub evidence: Evidence,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// チェック 1 つの状態。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CheckEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Record>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foundation: Option<Record>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Record>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 通し稽古の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Reached,
    NotReached,
    Aborted,
}

/// 通し稽古の記録。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rehearsal {
    pub id: String,
    pub at: String,
    pub persona: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub persona_hash: String,
    pub purpose_hash: String,
    pub outcome: Outcome,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 仮想テストの穴の片側。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GapSide {
    pub check: String,
    pub by: By,
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 仮想テストの穴。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VirtualGap {
    pub at: String,
    #[serde(rename = "virtual")]
    pub virtual_side: GapSide,
    pub real: GapSide,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn two() -> u32 {
    2
}

/// `state/scenarios/<id>.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioState {
    #[serde(default = "two")]
    pub daihon: u32,
    pub scenario: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub checks: BTreeMap<String, CheckEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rehearsals: Vec<Rehearsal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub virtual_gaps: Vec<VirtualGap>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notified: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ScenarioState {
    pub fn new(scenario: &str) -> Self {
        Self {
            daihon: 2,
            scenario: scenario.to_string(),
            checks: BTreeMap::new(),
            rehearsals: Vec::new(),
            virtual_gaps: Vec::new(),
            notified: BTreeMap::new(),
            extra: Map::new(),
        }
    }

    pub fn result(&self, check: &str) -> Option<&Record> {
        self.checks.get(check).and_then(|c| c.result.as_ref())
    }
}

/// 先行調査の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpikeVerdict {
    Go,
    Conditional,
    NoGo,
}

impl SpikeVerdict {
    pub fn label(self) -> &'static str {
        match self {
            SpikeVerdict::Go => "可",
            SpikeVerdict::Conditional => "条件つき可",
            SpikeVerdict::NoGo => "不可",
        }
    }
}

/// 合格条件ごとの結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionResult {
    Met,
    Unmet,
    Untested,
}

/// 先行調査の結果の本体（`history` の要素と同じ形）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpikeRecord {
    pub result: SpikeVerdict,
    pub by: By,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub at: String,
    pub def_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub criteria: BTreeMap<String, CriterionResult>,
    #[serde(default)]
    pub evidence: Evidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#box: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `state/spikes/<id>.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpikeState {
    #[serde(default = "two")]
    pub daihon: u32,
    pub spike: String,
    #[serde(flatten)]
    pub current: SpikeRecord,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<SpikeRecord>,
}

/// 承認 1 件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub hash: String,
    pub at: String,
    pub by: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `state/approvals.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approvals {
    #[serde(default = "two")]
    pub daihon: u32,
    #[serde(default)]
    pub personas: BTreeMap<String, Approval>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Approvals {
    fn default() -> Self {
        Self { daihon: 2, personas: BTreeMap::new(), extra: Map::new() }
    }
}

/// 発見の出どころ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingFrom {
    Yakusha,
    Watcher,
    Spike,
    Human,
}

/// `state/findings/<id>.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    #[serde(default = "two")]
    pub daihon: u32,
    pub id: String,
    pub at: String,
    pub from: FindingFrom,
    /// `unreachable`・`friction` など（18.5）。`x-` で始まる独自の値も入る。
    pub kind: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spike: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rehearsal: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 発見の `kind` の値（18.5）。
pub const FINDING_KINDS: &[&str] = &[
    "unreachable",
    "disconnected",
    "unneeded",
    "friction",
    "steps-outdated",
    "virtual-gap",
    "spike-result",
    "stuck",
    "other",
];

/// 読み込んだ状態全体。
#[derive(Debug, Clone, Default, Serialize)]
pub struct State {
    pub scenarios: BTreeMap<String, ScenarioState>,
    pub spikes: BTreeMap<String, SpikeState>,
    pub approvals: Approvals,
    /// id の順。
    pub findings: Vec<Finding>,
    /// 修正ループの順番待ち（`state/fix-queue.json`。なければ空）。
    pub fix_queue: crate::fix_queue::FixQueue,
    /// CI の run の記録（`state/ci-runs.json`。なければ空）。
    pub ci_runs: crate::ci::CiRuns,
}

/// 状態の JSON を 18.1 の形（インデント 2、末尾に改行）で書き出す。
pub fn to_json_string<T: Serialize>(value: &T) -> String {
    let mut s = serde_json::to_string_pretty(value).expect("state serializes to JSON");
    s.push('\n');
    s
}
