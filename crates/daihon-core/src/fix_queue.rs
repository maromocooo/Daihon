//! 修正ループの順番待ち（`state/fix-queue.json`）。
//!
//! 修正ループの最後の台本全体の見張り直しで「修正ループの前から落ちていた自動の
//! チェック」が見つかると、Kantoku がそのシナリオをここに入れる。シナリオを
//! 指定しない次の修正ループは、一番古いものから選ぶ。
//!
//! * 書くのは Kantoku だけ（[`crate::Project::enqueue_fix`]・[`crate::Project::prune_fix_queue`]）。
//! * 同じシナリオは 2 度入らない（入っているシナリオに落ちたチェックが増えたら、
//!   チェックだけ足して入った日時はそのまま）。
//! * 入れたチェックがどれも落ちていなくなる（見張りで通る、定義が変わって記録が
//!   古くなる、シナリオを見送る、一覧から消える）と、そのシナリオは順番待ちから消える。
//!   タスクを作っただけでは消えない。読み手は [`fix_queue`] で、いま有効なものだけを見る。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::derive::{CheckStatus, Status, status_report};
use crate::script::Script;
use crate::state::Record;

fn two() -> u32 {
    2
}

/// 順番待ちの 1 件（ファイルに残す形）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixQueueEntry {
    pub scenario: String,
    /// 入れたときに落ちていた自動のチェック（id）。
    pub checks: Vec<String>,
    /// 入った日時（RFC 3339）。
    pub at: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `state/fix-queue.json`。`entries` は入った順。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixQueue {
    #[serde(default = "two")]
    pub daihon: u32,
    #[serde(default)]
    pub entries: Vec<FixQueueEntry>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for FixQueue {
    fn default() -> Self {
        Self { daihon: 2, entries: Vec::new(), extra: Map::new() }
    }
}

/// 順番待ちのシナリオで、まだ落ちているチェック 1 つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueuedCheck {
    pub id: String,
    /// 落ちた理由の 1 行。
    pub reason: String,
}

/// いま有効な順番待ちの 1 件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueuedScenario {
    pub scenario: String,
    /// シナリオの 1 行の説明。
    pub summary: String,
    /// 入った日時（RFC 3339）。
    pub at: String,
    /// まだ落ちているチェック（入れたチェックのうち）。
    pub checks: Vec<QueuedCheck>,
}

/// [`crate::Project::enqueue_fix`] の結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Enqueued {
    /// 新しく入れた。
    Added { scenario: String, checks: Vec<String>, at: String },
    /// もう入っていた（足したチェックがあれば `added_checks`）。
    Already { scenario: String, checks: Vec<String>, at: String, added_checks: Vec<String> },
}

/// 記録から落ちた理由の 1 行（要約、ログの最後の行、終了コードの順）。
pub fn failure_reason(record: Option<&Record>) -> String {
    let ev = record.map(|r| &r.evidence);
    let raw = ev
        .and_then(|e| e.summary.clone().filter(|s| !s.trim().is_empty()))
        .or_else(|| {
            ev.and_then(|e| e.log.as_deref())
                .and_then(|l| l.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(str::to_string))
        })
        .or_else(|| ev.and_then(|e| e.exit_code).map(|c| format!("終了コード {c}")))
        .unwrap_or_else(|| "理由の記録なし".into());
    one_line(&raw, 300)
}

fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut t: String = flat.chars().take(max).collect();
        t.push('…');
        t
    }
}

/// いま落ちている自動のチェックの id（見送りのシナリオ・一覧にないシナリオは空）。
pub fn failing_auto_checks(script: &Script, scenario: &str) -> Vec<(String, String)> {
    let report = status_report(script);
    let Some(v) = report.scenario(scenario) else { return Vec::new() };
    if v.status == Status::Declined {
        return Vec::new();
    }
    v.steps
        .iter()
        .flat_map(|s| &s.checks)
        .filter(|c| c.mode.counts_as_auto() && c.status == CheckStatus::Failed)
        .map(|c| (c.id.clone(), failure_reason(c.record.as_ref())))
        .collect()
}

/// いま有効な順番待ち（入った順）。入れたチェックがどれも落ちていないシナリオは除く。
pub fn fix_queue(script: &Script) -> Vec<QueuedScenario> {
    let report = status_report(script);
    let mut out: Vec<QueuedScenario> = Vec::new();
    for e in &script.state.fix_queue.entries {
        if out.iter().any(|q| q.scenario == e.scenario) {
            continue;
        }
        let Some(v) = report.scenario(&e.scenario) else { continue };
        if v.status == Status::Declined {
            continue;
        }
        let checks: Vec<QueuedCheck> = v
            .steps
            .iter()
            .flat_map(|s| &s.checks)
            .filter(|c| e.checks.contains(&c.id) && c.mode.counts_as_auto() && c.status == CheckStatus::Failed)
            .map(|c| QueuedCheck { id: c.id.clone(), reason: failure_reason(c.record.as_ref()) })
            .collect();
        if checks.is_empty() {
            continue;
        }
        out.push(QueuedScenario { scenario: e.scenario.clone(), summary: v.summary.clone(), at: e.at.clone(), checks });
    }
    out
}

/// いま有効なものだけを残したファイルの中身（[`fix_queue`] と同じ規則。チェックもまだ落ちているものだけ）。
pub(crate) fn pruned(script: &Script) -> FixQueue {
    let live = fix_queue(script);
    let mut q = script.state.fix_queue.clone();
    q.entries = live
        .iter()
        .filter_map(|l| {
            script.state.fix_queue.entries.iter().find(|e| e.scenario == l.scenario).map(|e| FixQueueEntry {
                checks: l.checks.iter().map(|c| c.id.clone()).collect(),
                ..e.clone()
            })
        })
        .collect();
    q
}
