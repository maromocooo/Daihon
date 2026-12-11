//! 状態の導出（仕様 19 章）。中身と状態から毎回計算する。

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;

pub use crate::model::scenario::{ScenarioStatus, StepStatus};
use crate::script::{Check, Dependency, Mode, Priority, ScenarioEntry, Script, Version};
use crate::state::{By, Finding, Outcome, Record, RecordState, SpikeVerdict};

/// チェックの有効な状態（19.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// 記録がない、または検証待ちに戻された。
    Pending,
    Passed,
    Failed,
    /// 定義が変わった（検証待ち）。
    Stale,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            CheckStatus::Pending => "未検証",
            CheckStatus::Passed => "通過",
            CheckStatus::Failed => "失敗",
            CheckStatus::Stale => "検証待ち（定義が変わった）",
        }
    }
}

/// 19.1 の判定。
pub fn check_status(def: &Check, record: Option<&Record>) -> CheckStatus {
    match record {
        None => CheckStatus::Pending,
        Some(r) if r.def_hash != def.def_hash => CheckStatus::Stale,
        Some(r) => match r.state {
            RecordState::Passed => CheckStatus::Passed,
            RecordState::Failed => CheckStatus::Failed,
            RecordState::Pending => CheckStatus::Pending,
        },
    }
}

/// ステップとシナリオの導出に使う、チェック 1 つの要約（自動か、有効な状態）。
#[derive(Debug, Clone, Copy)]
pub struct CheckInput {
    pub auto: bool,
    pub status: CheckStatus,
}

fn is_passed(c: &CheckInput) -> bool {
    c.status == CheckStatus::Passed
}
fn is_pending(c: &CheckInput) -> bool {
    matches!(c.status, CheckStatus::Pending | CheckStatus::Stale)
}

/// 19.2・19.3 の導出。v1 の `Step::derived_status`・`Scenario::recompute_statuses`・`Scenario::derived_status` と同じ規則。
/// 戻り値は（ステップごとの状態、ステップごとの最初の失敗の位置、シナリオの状態）。
pub fn derive_statuses(steps: &[Vec<CheckInput>]) -> (Vec<StepStatus>, Vec<Option<usize>>, ScenarioStatus) {
    let step_auto_ok = |s: &Vec<CheckInput>| s.iter().filter(|c| c.auto).all(is_passed);
    let has_auto = |s: &Vec<CheckInput>| s.iter().any(|c| c.auto);
    let pending_manual = |s: &Vec<CheckInput>| s.iter().any(|c| !c.auto && is_pending(c));
    let mut statuses: Vec<StepStatus> = steps
        .iter()
        .map(|s| {
            if s.iter().any(|c| c.status == CheckStatus::Failed) {
                StepStatus::Failed
            } else if !s.is_empty() && s.iter().all(is_passed) {
                StepStatus::Passed
            } else if has_auto(s) && step_auto_ok(s) && pending_manual(s) {
                StepStatus::ReadyForManual
            } else if s.iter().any(is_passed) {
                StepStatus::InProgress
            } else {
                StepStatus::Pending
            }
        })
        .collect();
    let failed_at = steps.iter().map(|s| s.iter().position(|c| c.status == CheckStatus::Failed)).collect();
    let all_auto_ok = steps.iter().all(step_auto_ok);
    let any_auto = steps.iter().any(has_auto);
    let any_failed = statuses.contains(&StepStatus::Failed);
    if !any_failed && all_auto_ok && any_auto {
        for (st, s) in statuses.iter_mut().zip(steps) {
            if !has_auto(s) && pending_manual(s) {
                *st = StepStatus::ReadyForManual;
            }
        }
    }
    let scenario = if any_failed {
        ScenarioStatus::Failed
    } else if !statuses.is_empty() && statuses.iter().all(|s| *s == StepStatus::Passed) {
        ScenarioStatus::Passed
    } else if !statuses.is_empty()
        && all_auto_ok
        && steps.iter().any(pending_manual)
        && (any_auto || statuses.contains(&StepStatus::ReadyForManual))
    {
        ScenarioStatus::ReadyForManual
    } else if steps
        .iter()
        .zip(&statuses)
        .any(|(s, st)| s.iter().any(is_passed) || matches!(st, StepStatus::InProgress | StepStatus::ReadyForManual))
    {
        ScenarioStatus::InProgress
    } else {
        ScenarioStatus::Pending
    };
    (statuses, failed_at, scenario)
}

/// シナリオの状態（19.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Undetailed,
    Declined,
    Pending,
    InProgress,
    ReadyForManual,
    Passed,
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Undetailed => "詳細なし",
            Status::Declined => "見送り",
            Status::Pending => "未検証",
            Status::InProgress => "作業中",
            Status::ReadyForManual => "人の確認待ち",
            Status::Passed => "通った",
            Status::Failed => "止まっている",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Undetailed => "undetailed",
            Status::Declined => "declined",
            Status::Pending => "pending",
            Status::InProgress => "in_progress",
            Status::ReadyForManual => "ready_for_manual",
            Status::Passed => "passed",
            Status::Failed => "failed",
        }
    }
}

impl From<ScenarioStatus> for Status {
    fn from(s: ScenarioStatus) -> Self {
        match s {
            ScenarioStatus::Pending => Status::Pending,
            ScenarioStatus::InProgress => Status::InProgress,
            ScenarioStatus::Passed => Status::Passed,
            ScenarioStatus::Failed => Status::Failed,
            ScenarioStatus::ReadyForManual => Status::ReadyForManual,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckView {
    pub id: String,
    pub mode: Mode,
    pub reasons: Vec<String>,
    pub is_foundation: bool,
    pub text: String,
    pub status: CheckStatus,
    /// 今の記録（古くなっていても出す）。根拠（by・スクリプトのパス・終了コード・確率など）を含む。
    pub record: Option<Record>,
    /// 土台確認の記録。
    pub foundation: Option<Record>,
    /// 以前の記録（古い順）。
    pub history: Vec<Record>,
    /// 土台確認済みか（`[foundation]` のチェックだけ）。
    pub foundation_confirmed: Option<bool>,
    /// 補助行 `spike:` でつながった先行調査（このチェックを人が通せば残りの条件が満たされる）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spikes: Vec<String>,
    /// 記録は「通った」だが、記録のときから変わった原本の場所のファイル（ルートからの相対パス）。
    /// 空でなければ状態は検証待ち（[`CheckStatus::Stale`]）になる（[`crate::originals`]）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_originals: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StepView {
    pub number: usize,
    pub title: String,
    pub status: StepStatus,
    pub failed_check: Option<String>,
    pub checks: Vec<CheckView>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub pending: usize,
    pub stale: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RehearsalView {
    pub id: String,
    pub at: String,
    pub persona: String,
    pub outcome: Outcome,
    pub summary: String,
    /// ペルソナかシナリオの目的が変わって古くなったか（19.7）。
    pub stale: bool,
}

/// シナリオ 1 本の導出結果。
#[derive(Debug, Clone, Serialize)]
pub struct ScenarioView {
    pub id: String,
    pub summary: String,
    pub priority: Option<Priority>,
    pub personas: Vec<String>,
    pub group: Option<String>,
    pub status: Status,
    pub reason: Option<String>,
    pub steps: Vec<StepView>,
    pub counts: Counts,
    /// 通過したチェックを、根拠（by）ごとに数えたもの。
    pub passed_by: BTreeMap<By, usize>,
    /// 定義が変わって検証待ちになったチェック。
    pub stale_checks: Vec<String>,
    /// 原本の場所のファイルが変わって検証待ちになったチェック（[`crate::originals`]）。
    pub originals_stale: Vec<String>,
    /// `originals_stale` の理由になった、変わった原本の場所のファイル（出てきた順・重なりなし）。
    pub changed_originals: Vec<String>,
    pub foundation_pending: Vec<String>,
    pub blocked_by: Vec<Dependency>,
    pub risk: Vec<String>,
    pub tags: Vec<String>,
    pub rehearsal: Option<RehearsalView>,
    /// 通し稽古を走らせる頃合いか（auto がすべて通り、通し稽古がない・古い）。
    pub rehearsal_due: bool,
    pub virtual_gaps: usize,
}

impl ScenarioView {
    /// 失敗しているチェックと、その記録。
    pub fn failures(&self) -> impl Iterator<Item = &CheckView> {
        self.steps.iter().flat_map(|s| s.checks.iter()).filter(|c| c.status == CheckStatus::Failed)
    }
}

/// 先行調査の状態（19.4）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpikeStatus {
    Open,
    Go,
    Conditional,
    NoGo,
}

impl SpikeStatus {
    pub fn label(self) -> &'static str {
        match self {
            SpikeStatus::Open => "未決",
            SpikeStatus::Go => "可",
            SpikeStatus::Conditional => "条件つき可",
            SpikeStatus::NoGo => "不可",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SpikeView {
    pub id: String,
    pub question: String,
    pub deadline: Option<String>,
    pub status: SpikeStatus,
    pub overdue: bool,
    /// 結果はあるが定義が変わって古くなった。
    pub stale: bool,
    pub conditions: Option<String>,
    pub r#box: Option<String>,
    /// この先行調査に依存する稼働中のシナリオ。
    pub scenarios: Vec<String>,
    /// 補助行 `spike:` でこの先行調査につながった、稼働中のシナリオの人の確認（15.6）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<SpikeLink>,
    /// 今の結果を付けたもの（結果が無ければ `None`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    /// 今の結果が `by: ci` のとき、その根拠を 1 行で見せる文（「CI の記録」・run の URL・commit の頭 7 文字・
    /// テストの数・「道具は run を確かめていない」。[`crate::ci::evidence_basis_text`]）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci_basis: Option<String>,
    /// ページの「あなたがやること」にこの先行調査の判断のカードが出るときの理由（出ないときは `None`。
    /// JSON では `null`）。決め方は [`spike_decision`] の 1 か所だけ。
    pub decision: Option<SpikeDecision>,
}

/// 先行調査が判断のカードになる理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpikeDecision {
    /// 不可
    NoGo,
    /// 条件つき可（人の確認 1 回で済むものは除く）
    Conditional,
    /// 結果が無く期限を過ぎた
    Overdue,
}

impl SpikeDecision {
    pub fn label(self) -> &'static str {
        match self {
            SpikeDecision::NoGo => "不可",
            SpikeDecision::Conditional => "条件つき可",
            SpikeDecision::Overdue => "期限切れ",
        }
    }
}

/// 先行調査が、ページの「あなたがやること」で判断のカードになるか（なるならその理由）。
/// ページのカードも `daihon status --json` の `decision` も、これ 1 つで決める。
/// - 今の結果（期限切れなら今の期限）にオーナーがもう選んでいれば `None`
/// - 条件つき可で、`spike:` でつながった人の確認がまだ（人の確認 1 回で済む）なら `None`
pub fn spike_decision(script: &Script, s: &SpikeView) -> Option<SpikeDecision> {
    if crate::choice::spike_answered(script, &s.id) {
        return None;
    }
    match s.status {
        SpikeStatus::NoGo => Some(SpikeDecision::NoGo),
        SpikeStatus::Conditional => match s.conditional_guide() {
            Some(ConditionalGuide::Waiting(_)) | None => None,
            Some(_) => Some(SpikeDecision::Conditional),
        },
        SpikeStatus::Open if s.overdue => Some(SpikeDecision::Overdue),
        _ => None,
    }
}

/// 先行調査の残りの条件を確かめる人の確認 1 つ（補助行 `spike:`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpikeLink {
    pub scenario: String,
    pub check: String,
    /// 今の定義で、人の記録で通っているときの、その日時（通っていなければ `None`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed_at: Option<String>,
}

/// 条件つき可の先行調査を、人にどう見せるか（19.4・15.6）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionalGuide<'a> {
    /// 人の確認につながっていない。「判断」に条件と、可に上げる手だてを出す。
    Unlinked,
    /// つながった人の確認がまだ。「判断」には出さず、その人の確認に「この 1 回で済むもの」として添える。
    Waiting(Vec<&'a SpikeLink>),
    /// つながった人の確認がもう人の記録で通っているのに、条件つき可のまま。
    /// 通った記録を根拠にした可に上げる手だてを 1 つだけ出す。
    Confirmed(&'a SpikeLink),
}

impl SpikeView {
    /// 条件つき可のときの見せ方。条件つき可でなければ `None`。
    pub fn conditional_guide(&self) -> Option<ConditionalGuide<'_>> {
        if self.status != SpikeStatus::Conditional {
            return None;
        }
        if self.links.is_empty() {
            return Some(ConditionalGuide::Unlinked);
        }
        match self.links.iter().find(|l| l.passed_at.is_some()) {
            Some(l) => Some(ConditionalGuide::Confirmed(l)),
            None => Some(ConditionalGuide::Waiting(self.links.iter().collect())),
        }
    }
}

/// つながった人の確認を通したことを根拠に、先行調査を可に上げるときの根拠の文。
pub fn linked_go_reason(scenario: &str, check: &str) -> String {
    format!("{scenario} の {check} を人が実機で通したので、残りの条件も満たされた")
}

/// 先行調査を可に上げる記録の打ち方（`daihon check spike <id> --go --reason <根拠>`）。
/// `reason` は 1 引数になるように単引用符で囲む。
pub fn spike_go_command(spike: &str, reason: &str) -> String {
    format!("daihon check spike {spike} --go --reason '{}'", reason.replace('\'', "'\\''"))
}

/// ペルソナの承認（19.6）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Approved,
    Unapproved,
    Changed,
}

impl ApprovalStatus {
    pub fn label(self) -> &'static str {
        match self {
            ApprovalStatus::Approved => "承認済み",
            ApprovalStatus::Unapproved => "未承認",
            ApprovalStatus::Changed => "承認後に変更あり",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PersonaView {
    pub id: String,
    pub name: String,
    pub approval: ApprovalStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct FindingView {
    pub id: String,
    pub kind: String,
    pub summary: String,
    pub scenario: Option<String>,
    pub spike: Option<String>,
}

/// `daihon status --json` の中身。
#[derive(Debug, Clone, Serialize)]
pub struct StatusReport {
    pub version: Version,
    pub dir: String,
    pub title: String,
    pub project: Option<String>,
    pub personas: Vec<PersonaView>,
    /// 一覧の順（稼働中のあとに見送り）。
    pub scenarios: Vec<ScenarioView>,
    pub spikes: Vec<SpikeView>,
    /// 未仕分けの発見。
    pub untriaged: Vec<FindingView>,
    /// CI の run の記録（`state/ci-runs.json`）の、リポジトリとワークフローの組ごとの最新の 1 件。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ci_runs: Vec<crate::ci::CiRun>,
}

impl StatusReport {
    pub fn scenario(&self, id: &str) -> Option<&ScenarioView> {
        self.scenarios.iter().find(|s| s.id == id)
    }
}

/// ペルソナの承認の状態。
pub fn approval_status(script: &Script, persona: &str) -> ApprovalStatus {
    let Some(p) = script.persona(persona) else { return ApprovalStatus::Unapproved };
    match script.state.approvals.personas.get(persona) {
        None => ApprovalStatus::Unapproved,
        Some(a) if a.hash == p.hash => ApprovalStatus::Approved,
        Some(_) => ApprovalStatus::Changed,
    }
}

/// 先行調査の状態。
pub fn spike_status(script: &Script, id: &str) -> SpikeStatus {
    let (Some(def), Some(st)) = (script.spike(id), script.state.spikes.get(id)) else { return SpikeStatus::Open };
    if st.current.def_hash != def.def_hash {
        return SpikeStatus::Open;
    }
    match st.current.result {
        SpikeVerdict::Go => SpikeStatus::Go,
        SpikeVerdict::Conditional => SpikeStatus::Conditional,
        SpikeVerdict::NoGo => SpikeStatus::NoGo,
    }
}

/// 未仕分けの発見（`state/findings/` にあって `triage.md` にないもの）。
pub fn untriaged_findings(script: &Script) -> Vec<&Finding> {
    script
        .state
        .findings
        .iter()
        .filter(|f| !script.triage.iter().any(|t| t.finding == f.id))
        .collect()
}

fn base_view(script: &Script, e: &ScenarioEntry) -> ScenarioView {
    let st = script.state.scenarios.get(&e.id);
    let mut view = ScenarioView {
        id: e.id.clone(),
        summary: e.summary.clone(),
        priority: e.priority,
        personas: e.personas.clone(),
        group: e.group.clone(),
        status: Status::Pending,
        reason: e.reason.clone(),
        steps: Vec::new(),
        counts: Counts::default(),
        passed_by: BTreeMap::new(),
        stale_checks: Vec::new(),
        originals_stale: Vec::new(),
        changed_originals: Vec::new(),
        foundation_pending: Vec::new(),
        blocked_by: Vec::new(),
        risk: e.risk.clone(),
        tags: e.tags.clone(),
        rehearsal: None,
        rehearsal_due: false,
        virtual_gaps: st.map_or(0, |s| s.virtual_gaps.len()),
    };
    if let Some(latest) = st.and_then(|s| s.rehearsals.last()) {
        let persona_hash = script.persona(&latest.persona).map(|p| p.hash.clone());
        view.rehearsal = Some(RehearsalView {
            id: latest.id.clone(),
            at: latest.at.clone(),
            persona: latest.persona.clone(),
            outcome: latest.outcome,
            summary: latest.summary.clone(),
            stale: persona_hash.as_deref() != Some(latest.persona_hash.as_str()) || latest.purpose_hash != e.purpose_hash(),
        });
    }
    if e.declined {
        view.status = Status::Declined;
        return view;
    }
    let Some(detail) = &e.detail else {
        view.status = Status::Undetailed;
        return view;
    };
    let mut inputs: Vec<Vec<CheckInput>> = Vec::new();
    for step in &detail.steps {
        let mut checks = Vec::new();
        let mut input = Vec::new();
        for c in &step.checks {
            let entry = st.and_then(|s| s.checks.get(&c.id));
            let record = entry.and_then(|x| x.result.as_ref());
            let status = check_status(c, record);
            // 原本の場所のファイルが記録のときから変わった「通った」は、検証待ちとして見せる。
            let changed_originals = match (status, record, script.originals_now.as_ref()) {
                (CheckStatus::Passed, Some(r), Some(now)) => now.changed_for(r),
                _ => Vec::new(),
            };
            let status = if changed_originals.is_empty() { status } else { CheckStatus::Stale };
            view.counts.total += 1;
            match status {
                CheckStatus::Passed => {
                    view.counts.passed += 1;
                    if let Some(r) = record {
                        *view.passed_by.entry(r.by).or_default() += 1;
                    }
                }
                CheckStatus::Failed => view.counts.failed += 1,
                CheckStatus::Pending => view.counts.pending += 1,
                CheckStatus::Stale if !changed_originals.is_empty() => {
                    view.counts.stale += 1;
                    view.originals_stale.push(c.id.clone());
                    for f in &changed_originals {
                        if !view.changed_originals.contains(f) {
                            view.changed_originals.push(f.clone());
                        }
                    }
                }
                CheckStatus::Stale => {
                    view.counts.stale += 1;
                    view.stale_checks.push(c.id.clone());
                }
            }
            let foundation_confirmed = c.foundation.then(|| {
                entry
                    .and_then(|x| x.foundation.as_ref())
                    .is_some_and(|f| f.state == RecordState::Passed && f.def_hash == c.def_hash)
            });
            if foundation_confirmed == Some(false) {
                view.foundation_pending.push(c.id.clone());
            }
            input.push(CheckInput { auto: c.mode.counts_as_auto(), status });
            checks.push(CheckView {
                id: c.id.clone(),
                mode: c.mode,
                reasons: c.reasons.clone(),
                is_foundation: c.foundation,
                text: c.text.clone(),
                status,
                record: record.cloned(),
                foundation: entry.and_then(|x| x.foundation.clone()),
                history: entry.map(|x| x.history.clone()).unwrap_or_default(),
                foundation_confirmed,
                spikes: c.spikes.clone(),
                changed_originals,
            });
        }
        inputs.push(input);
        view.steps.push(StepView {
            number: step.number,
            title: step.title.clone(),
            status: StepStatus::Pending,
            failed_check: None,
            checks,
        });
    }
    let (step_statuses, failed_at, scenario) = derive_statuses(&inputs);
    for ((sv, st), fa) in view.steps.iter_mut().zip(step_statuses).zip(failed_at) {
        sv.status = st;
        sv.failed_check = fa.map(|i| sv.checks[i].id.clone());
    }
    view.status = scenario.into();
    view
}

/// 補助行 `spike:` で先行調査 `spike` につながった、稼働中のシナリオの人の確認。
fn spike_links(script: &Script, spike: &str) -> Vec<SpikeLink> {
    let mut out = Vec::new();
    for e in script.active_scenarios() {
        let st = script.state.scenarios.get(&e.id);
        for c in e.checks().filter(|c| c.mode == Mode::Manual && c.spikes.iter().any(|s| s == spike)) {
            let rec = st.and_then(|s| s.checks.get(&c.id)).and_then(|x| x.result.as_ref());
            let passed_at = rec
                .filter(|r| r.by == By::Human && check_status(c, Some(r)) == CheckStatus::Passed)
                .map(|r| r.at.clone().unwrap_or_default());
            out.push(SpikeLink { scenario: e.id.clone(), check: c.id.clone(), passed_at });
        }
    }
    out
}

/// 導出した状態の一覧。`today` は先行調査の期限切れの判定に使う。
pub fn status_report_at(script: &Script, today: NaiveDate) -> StatusReport {
    let mut scenarios: Vec<ScenarioView> = script.scenarios.iter().map(|e| base_view(script, e)).collect();
    let statuses: BTreeMap<String, Status> = scenarios.iter().map(|s| (s.id.clone(), s.status)).collect();
    for (view, e) in scenarios.iter_mut().zip(&script.scenarios) {
        if e.declined {
            continue;
        }
        view.blocked_by = e
            .after
            .iter()
            .filter(|d| match d {
                Dependency::Scenario(id) => !matches!(statuses.get(id), Some(Status::Passed | Status::ReadyForManual)),
                Dependency::Spike(id) => !matches!(spike_status(script, id), SpikeStatus::Go | SpikeStatus::Conditional),
            })
            .cloned()
            .collect();
        let auto_done = matches!(view.status, Status::Passed | Status::ReadyForManual);
        view.rehearsal_due = script.version == Version::V2
            && !e.personas.is_empty()
            && auto_done
            && view.rehearsal.as_ref().is_none_or(|r| r.stale);
    }
    let spikes = script
        .spikes
        .iter()
        .map(|s| {
            let status = spike_status(script, &s.id);
            let st = script.state.spikes.get(&s.id);
            let overdue = status == SpikeStatus::Open
                && s.deadline
                    .as_deref()
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                    .is_some_and(|d| today > d);
            let mut view = SpikeView {
                id: s.id.clone(),
                question: s.question.clone(),
                deadline: s.deadline.clone(),
                status,
                overdue,
                stale: st.is_some_and(|x| x.current.def_hash != s.def_hash),
                conditions: st.and_then(|x| x.current.conditions.clone()).filter(|_| status != SpikeStatus::Open),
                r#box: st.and_then(|x| x.current.r#box.clone()),
                scenarios: script
                    .active_scenarios()
                    .filter(|e| e.after.contains(&Dependency::Spike(s.id.clone())))
                    .map(|e| e.id.clone())
                    .collect(),
                links: spike_links(script, &s.id),
                by: st.map(|x| x.current.by),
                ci_basis: st
                    .filter(|x| x.current.by == By::Ci)
                    .map(|x| crate::ci::evidence_basis_text(&x.current.evidence)),
                decision: None,
            };
            view.decision = spike_decision(script, &view);
            view
        })
        .collect();
    StatusReport {
        version: script.version,
        dir: script.dir.clone(),
        title: script.title(),
        project: script.spec.as_ref().map(|s| s.project.clone()),
        personas: script
            .personas
            .iter()
            .map(|p| PersonaView { id: p.id.clone(), name: p.name.clone(), approval: approval_status(script, &p.id) })
            .collect(),
        scenarios,
        spikes,
        untriaged: untriaged_findings(script)
            .into_iter()
            .map(|f| FindingView {
                id: f.id.clone(),
                kind: f.kind.clone(),
                summary: f.summary.clone(),
                scenario: f.scenario.clone(),
                spike: f.spike.clone(),
            })
            .collect(),
        ci_runs: script.state.ci_runs.latest().into_iter().cloned().collect(),
    }
}

/// 今日の日付で導出する。
pub fn status_report(script: &Script) -> StatusReport {
    status_report_at(script, chrono::Local::now().date_naive())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scenario::{CheckItem, CheckState, FrontMatter, Scenario, Step, VerifyMode};

    fn v1_scenario(steps: &[Vec<(bool, CheckState)>]) -> Scenario {
        Scenario {
            front_matter: FrontMatter {
                id: "x".into(),
                title: "x".into(),
                kind: Default::default(),
                parent: None,
                attach_step: None,
                priority: Priority::P0,
                status: ScenarioStatus::Pending,
                last_checked_at: None,
                last_checked_by: None,
                notified_pass_at: None,
                tags: vec![],
                hosts: vec![],
            },
            overview: "x".into(),
            steps: steps
                .iter()
                .enumerate()
                .map(|(i, cs)| Step {
                    number: i + 1,
                    title: "s".into(),
                    status: StepStatus::Pending,
                    failed_check: None,
                    summary: None,
                    checks: cs
                        .iter()
                        .enumerate()
                        .map(|(j, (auto, st))| CheckItem {
                            id: format!("s{i}-c{j}"),
                            mode: if *auto { VerifyMode::Auto } else { VerifyMode::Manual },
                            state: *st,
                            description: "d".into(),
                            reason: None,
                            line: 0,
                        })
                        .collect(),
                    line: 0,
                    status_line: None,
                    failed_check_line: None,
                })
                .collect(),
            raw_front_matter: String::new(),
            raw_before_steps: String::new(),
            raw_after_steps: String::new(),
        }
    }

    /// v1 の実装と同じ規則であることを、小さな組み合わせをすべて試して確かめる。
    #[test]
    fn derivation_matches_v1_implementation_exhaustively() {
        let options: Vec<(bool, CheckState)> = [true, false]
            .into_iter()
            .flat_map(|a| [CheckState::Pending, CheckState::Passed, CheckState::Failed].map(|s| (a, s)))
            .collect();
        let mut step_shapes: Vec<Vec<(bool, CheckState)>> = Vec::new();
        for a in &options {
            step_shapes.push(vec![*a]);
            for b in &options {
                step_shapes.push(vec![*a, *b]);
            }
        }
        let mut cases: Vec<Vec<Vec<(bool, CheckState)>>> = step_shapes.iter().map(|s| vec![s.clone()]).collect();
        for s1 in &step_shapes {
            for s2 in &step_shapes {
                cases.push(vec![s1.clone(), s2.clone()]);
            }
        }
        for case in cases {
            let mut v1 = v1_scenario(&case);
            v1.recompute_statuses();
            let inputs: Vec<Vec<CheckInput>> = case
                .iter()
                .map(|s| {
                    s.iter()
                        .map(|(auto, st)| CheckInput {
                            auto: *auto,
                            status: match st {
                                CheckState::Pending => CheckStatus::Pending,
                                CheckState::Passed => CheckStatus::Passed,
                                CheckState::Failed => CheckStatus::Failed,
                            },
                        })
                        .collect()
                })
                .collect();
            let (steps, failed, scenario) = derive_statuses(&inputs);
            assert_eq!(scenario, v1.front_matter.status, "{case:?}");
            for (i, s) in v1.steps.iter().enumerate() {
                assert_eq!(steps[i], s.status, "{case:?}");
                assert_eq!(failed[i].map(|j| s.checks[j].id.clone()), s.failed_check, "{case:?}");
            }
        }
    }
}
