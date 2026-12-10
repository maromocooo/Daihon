//! 状態の書き込み（仕様 18 章）。v2 は `state/` の JSON、v1 は本文への最小差分の書き戻し（6 章）。
//!
//! 受け付ける前に、`by` ごとの必須の根拠や「manual を通せるのは human と legacy だけ」などを確かめる。

use std::collections::BTreeMap;

use serde_json::Map;

use crate::common::{atomic_write, is_kebab_id, is_rfc3339, join_rel, now_rfc3339};
use crate::derive::{CheckInput, CheckStatus, derive_statuses};
use crate::project::{CoreError, CoreResult, Project};
use crate::script::{Mode, ScenarioEntry, Version};
use crate::state::{
    Approval, By, CriterionResult, Evidence, FINDING_KINDS, Finding, Record, RecordState, Rehearsal,
    ScenarioState, SpikeRecord, SpikeState, SpikeVerdict, VirtualGap, to_json_string,
};
use crate::v2::is_known_or_custom;
use crate::validate::{foundation_problems, record_problems};

/// 履歴に残す件数の上限。
pub const HISTORY_LIMIT: usize = 20;

/// チェックの結果の記録の入力。
#[derive(Debug, Clone)]
pub struct CheckRecord {
    pub state: RecordState,
    pub by: By,
    pub actor: Option<String>,
    /// 省略時は今の日時。
    pub at: Option<String>,
    pub evidence: Evidence,
}

impl CheckRecord {
    pub fn new(state: RecordState, by: By) -> Self {
        Self { state, by, actor: None, at: None, evidence: Evidence::default() }
    }

    pub fn actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = Some(actor.into());
        self
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.evidence.summary = Some(summary.into());
        self
    }

    pub fn evidence(mut self, evidence: Evidence) -> Self {
        self.evidence = evidence;
        self
    }

    pub fn at(mut self, at: impl Into<String>) -> Self {
        self.at = Some(at.into());
        self
    }
}

/// 先行調査の結果の入力。
#[derive(Debug, Clone)]
pub struct SpikeResultInput {
    pub result: SpikeVerdict,
    pub by: By,
    pub actor: Option<String>,
    pub at: Option<String>,
    pub conditions: Option<String>,
    pub criteria: BTreeMap<String, CriterionResult>,
    pub evidence: Evidence,
    pub r#box: Option<String>,
}

fn invalid(msg: impl Into<String>) -> CoreError {
    CoreError::Invalid(msg.into())
}

fn io(err: std::io::Error, what: &str) -> CoreError {
    CoreError::Io(format!("{what}: {err}"))
}

fn first_problem(problems: Vec<(&'static str, String)>) -> CoreResult<()> {
    match problems.into_iter().next() {
        Some((code, msg)) => Err(invalid(format!("[{code}] {msg}"))),
        None => Ok(()),
    }
}

impl Project {
    fn require_v2(&self, what: &str) -> CoreResult<()> {
        if self.script.version == Version::V2 {
            Ok(())
        } else {
            Err(CoreError::Unsupported(format!("{what} は v2 の台本だけで使えます")))
        }
    }

    fn require_root(&self) -> CoreResult<()> {
        if self.root.as_os_str().is_empty() {
            Err(CoreError::Unsupported("メモリから読んだ台本には書き込めません".into()))
        } else {
            Ok(())
        }
    }

    fn active_entry(&self, scenario: &str) -> CoreResult<&ScenarioEntry> {
        let e = self.script.scenario(scenario).ok_or_else(|| invalid(format!("シナリオ `{scenario}` がありません")))?;
        if e.declined {
            return Err(invalid(format!("`{scenario}` は見送ったシナリオです（検証しない）")));
        }
        Ok(e)
    }

    /// 人の記録を書いたあとのファイルを、人の記録の控え（[`crate::human_log`]）に足す。
    fn note_human(&self, rel: &str) {
        crate::human_log::note_human_write(&self.abs(rel));
    }

    /// 人の記録を付けた時点で Kantoku（見張り・修正ループ）が同じリポジトリで動いていたら、手元に控える
    /// （[`crate::statelock::note_agent_time`]。ページの「前回見たときからの変更」で印を付ける）。
    fn note_agent_time(&self, kind: &str, scenario: Option<&str>, check: Option<&str>, persona: Option<&str>, at: &str) {
        crate::statelock::note_agent_time(
            &self.root,
            crate::statelock::AgentTimeRecord {
                kind: kind.to_string(),
                scenario: scenario.map(str::to_string),
                check: check.map(str::to_string),
                persona: persona.map(str::to_string),
                at: at.to_string(),
                agent: String::new(),
            },
        );
    }

    fn scenario_state_rel(&self, scenario: &str) -> String {
        format!("{}/scenarios/{scenario}.json", self.script.state_dir())
    }

    fn write_scenario_state(&mut self, st: ScenarioState) -> CoreResult<()> {
        let rel = self.scenario_state_rel(&st.scenario);
        atomic_write(&self.abs(&rel), &to_json_string(&st)).map_err(|e| io(e, &rel))?;
        self.script.state.scenarios.insert(st.scenario.clone(), st);
        Ok(())
    }

    /// 書き込む前のシナリオの状態。ディスクから読み直す（読み込んだあとにほかの書き手、
    /// たとえば見張りのあいだに人が打った `daihon check` が付けた記録を消さないため）。
    /// 読めないときは読み込んだときの中身を使う。
    fn scenario_state(&self, scenario: &str) -> ScenarioState {
        let cached = || self.script.state.scenarios.get(scenario).cloned().unwrap_or_else(|| ScenarioState::new(scenario));
        if self.root.as_os_str().is_empty() || self.script.version != Version::V2 {
            return cached();
        }
        let path = self.abs(&self.scenario_state_rel(scenario));
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<ScenarioState>(&text) {
                Ok(st) if st.scenario == scenario => st,
                _ => cached(),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // ファイルがない（まだ記録がない）。読み込んだときに中身があったならそれを使う。
                cached()
            }
            Err(_) => cached(),
        }
    }

    /// チェックの結果を記録する。v2 では `state/scenarios/<id>.json`、v1 では本文に書き戻す。
    pub fn record_check(&mut self, scenario: &str, check: &str, input: CheckRecord) -> CoreResult<()> {
        self.require_root()?;
        let entry = self.active_entry(scenario)?;
        let def = entry.check(check).ok_or_else(|| invalid(format!("チェック `{scenario}/{check}` がありません")))?;
        if self.script.version == Version::V2 && input.by == By::Legacy {
            return Err(invalid("by: legacy は v1 からの読み込みと移行だけが使います"));
        }
        let record = Record {
            state: input.state,
            by: input.by,
            actor: input.actor,
            at: Some(input.at.unwrap_or_else(now_rfc3339)),
            def_hash: def.def_hash.clone(),
            evidence: input.evidence,
            extra: Map::new(),
        };
        first_problem(record_problems(&record, Some(def.mode)))?;
        if self.script.version == Version::V1 {
            return self.write_back_v1(scenario, check, &record);
        }
        let mut st = self.scenario_state(scenario);
        let ce = st.checks.entry(check.to_string()).or_default();
        if let Some(mut old) = ce.result.take() {
            // 原本の場所の指紋は今の記録でだけ使う（以前の記録には残さない）。
            old.evidence.extra.remove(crate::originals::EVIDENCE_KEY);
            ce.history.push(old);
            let overflow = ce.history.len().saturating_sub(HISTORY_LIMIT);
            ce.history.drain(..overflow);
        }
        let human = record.by == By::Human;
        // 土台の印のある人の確認を、人が製品で通したときは、土台確認も製品で済んだことにする
        // （同じ操作を土台確認としてもう一度頼まない）。今の定義で通った土台確認があれば残す。
        // 逆向き（土台確認だけ）ではチェックは通ったにならない。
        if human && record.state == RecordState::Passed && def.foundation {
            let confirmed = ce
                .foundation
                .as_ref()
                .is_some_and(|f| f.state == RecordState::Passed && f.def_hash == def.def_hash);
            if !confirmed {
                ce.foundation = Some(foundation_from_check(&record));
            }
        }
        let passed_by_human = human && record.state == RecordState::Passed;
        let (actor, device) = (record.actor.clone(), record.evidence.device.clone());
        let recorded_at = record.at.clone().unwrap_or_default();
        ce.result = Some(record);
        let linked = def.spikes.clone();
        self.write_scenario_state(st)?;
        if human {
            self.note_human(&self.scenario_state_rel(scenario));
            self.note_agent_time("check", Some(scenario), Some(check), None, &recorded_at);
        }
        // 補助行 `spike:` でつながった条件つき可の先行調査は、人がこのチェックを通したら、
        // 同じ記録で人の記録の可に上げる（15.6）。落ちたと記録したときは変えない。
        if passed_by_human {
            for spike in linked {
                if crate::derive::spike_status(&self.script, &spike) != crate::derive::SpikeStatus::Conditional {
                    continue;
                }
                let box_dir = self.script.state.spikes.get(&spike).and_then(|s| s.current.r#box.clone());
                self.record_spike(
                    &spike,
                    SpikeResultInput {
                        result: SpikeVerdict::Go,
                        by: By::Human,
                        actor: actor.clone().or_else(|| Some("owner".into())),
                        at: None,
                        conditions: None,
                        criteria: BTreeMap::new(),
                        evidence: Evidence {
                            summary: Some(crate::derive::linked_go_reason(scenario, check)),
                            device: device.clone(),
                            env: Some("real".into()),
                            ..Default::default()
                        },
                        r#box: box_dir,
                    },
                )?;
            }
        }
        Ok(())
    }

    /// 条件つき可の先行調査を、人の根拠つきで可に上げる（`daihon check spike <id> --go --reason <根拠>` と同じ記録）。
    /// ページの「可に上げる」のボタンが使う。根拠が空なら断る。
    pub fn record_spike_go(&mut self, spike: &str, reason: &str, actor: Option<String>) -> CoreResult<()> {
        if reason.trim().is_empty() {
            return Err(invalid("可に上げる根拠（reason）を 1 行書いてください"));
        }
        self.record_spike(
            spike,
            SpikeResultInput {
                result: SpikeVerdict::Go,
                by: By::Human,
                actor: actor.or_else(|| Some("owner".into())),
                at: None,
                conditions: None,
                criteria: BTreeMap::new(),
                evidence: Evidence { summary: Some(reason.trim().to_string()), env: Some("real".into()), ..Default::default() },
                r#box: None,
            },
        )
    }

    /// 土台確認を記録する（`[foundation]` のチェックだけ。by は human）。
    pub fn record_foundation(
        &mut self,
        scenario: &str,
        check: &str,
        state: RecordState,
        actor: Option<String>,
        at: Option<String>,
        evidence: Evidence,
    ) -> CoreResult<()> {
        self.require_v2("土台確認")?;
        self.require_root()?;
        let entry = self.active_entry(scenario)?;
        let def = entry.check(check).ok_or_else(|| invalid(format!("チェック `{scenario}/{check}` がありません")))?;
        let record = Record {
            state,
            by: By::Human,
            actor: actor.or_else(|| Some("owner".into())),
            at: Some(at.unwrap_or_else(now_rfc3339)),
            def_hash: def.def_hash.clone(),
            evidence,
            extra: Map::new(),
        };
        if let Some(msg) = foundation_problems(&record, def.foundation).into_iter().next() {
            return Err(invalid(msg));
        }
        if state == RecordState::Failed && record.evidence.summary.is_none() {
            return Err(invalid("failed の土台確認には evidence.summary（理由）が必要です"));
        }
        let recorded_at = record.at.clone().unwrap_or_default();
        let mut st = self.scenario_state(scenario);
        st.checks.entry(check.to_string()).or_default().foundation = Some(record);
        self.write_scenario_state(st)?;
        self.note_human(&self.scenario_state_rel(scenario));
        self.note_agent_time("foundation", Some(scenario), Some(check), None, &recorded_at);
        Ok(())
    }

    /// 先行調査の結果を記録する。
    pub fn record_spike(&mut self, spike: &str, input: SpikeResultInput) -> CoreResult<()> {
        self.require_v2("先行調査の結果")?;
        self.require_root()?;
        let def = self.script.spike(spike).ok_or_else(|| invalid(format!("先行調査 `{spike}` がありません")))?;
        if matches!(input.by, By::Yakusha | By::Legacy) {
            return Err(invalid(format!("先行調査の by に {} は使えません", input.by)));
        }
        if matches!(input.by, By::Judge | By::Model) && input.actor.is_none() {
            return Err(invalid(format!("by: {} の結果には actor が必要です", input.by)));
        }
        if input.evidence.summary.as_deref().is_none_or(|s| s.trim().is_empty()) {
            return Err(invalid("先行調査の結果には evidence.summary（根拠）が必要です"));
        }
        if input.result == SpikeVerdict::Conditional && input.conditions.as_deref().is_none_or(|c| c.trim().is_empty()) {
            return Err(invalid("conditional の結果には conditions（どんな条件なら可か）が必要です"));
        }
        if let Some(msg) = crate::ci::ci_evidence_problems(input.by, &input.evidence).into_iter().next() {
            return Err(invalid(format!("[V2-STATE-RECORD] {msg}")));
        }
        if input.result == SpikeVerdict::Go && input.criteria.values().any(|c| *c == CriterionResult::Unmet) {
            return Err(invalid("go なのに unmet の合格条件があります"));
        }
        if let Some(bad) = input.criteria.keys().find(|k| !def.criteria.iter().any(|c| &c.0 == *k)) {
            return Err(invalid(format!("合格条件 `{bad}` は定義にありません")));
        }
        let at = input.at.unwrap_or_else(now_rfc3339);
        if !is_rfc3339(&at) {
            return Err(invalid("at は時差つきの RFC 3339 で書いてください"));
        }
        let current = SpikeRecord {
            result: input.result,
            by: input.by,
            actor: input.actor,
            at,
            def_hash: def.def_hash.clone(),
            conditions: input.conditions,
            criteria: input.criteria,
            evidence: input.evidence,
            r#box: input.r#box,
            extra: Map::new(),
        };
        let st = match self.script.state.spikes.get(spike).cloned() {
            Some(mut old) => {
                old.history.push(old.current.clone());
                let overflow = old.history.len().saturating_sub(HISTORY_LIMIT);
                old.history.drain(..overflow);
                old.current = current;
                old
            }
            None => SpikeState { daihon: 2, spike: spike.to_string(), current, history: Vec::new() },
        };
        let human = st.current.by == By::Human;
        let rel = format!("{}/spikes/{spike}.json", self.script.state_dir());
        atomic_write(&self.abs(&rel), &to_json_string(&st)).map_err(|e| io(e, &rel))?;
        self.script.state.spikes.insert(spike.to_string(), st);
        if human {
            self.note_human(&rel);
        }
        Ok(())
    }

    /// ペルソナを承認する（人だけが使う）。
    pub fn approve_persona(&mut self, persona: &str, by: &str, at: Option<String>) -> CoreResult<()> {
        self.require_v2("ペルソナの承認")?;
        self.require_root()?;
        let p = self.script.persona(persona).ok_or_else(|| invalid(format!("ペルソナ `{persona}` がありません")))?;
        if by.trim().is_empty() {
            return Err(invalid("承認した人（by）が空です"));
        }
        let mut approvals = self.script.state.approvals.clone();
        let recorded_at = at.unwrap_or_else(now_rfc3339);
        approvals.personas.insert(
            persona.to_string(),
            Approval { hash: p.hash.clone(), at: recorded_at.clone(), by: by.to_string(), extra: Map::new() },
        );
        let rel = format!("{}/approvals.json", self.script.state_dir());
        atomic_write(&self.abs(&rel), &to_json_string(&approvals)).map_err(|e| io(e, &rel))?;
        self.script.state.approvals = approvals;
        self.note_human(&rel);
        self.note_agent_time("approve", None, None, Some(persona), &recorded_at);
        Ok(())
    }

    /// 発見を置く（Kantoku だけが使う。一度置いた発見は書き換えない）。戻り値はルートからの相対パス。
    pub fn add_finding(&mut self, mut finding: Finding) -> CoreResult<String> {
        self.require_v2("発見")?;
        self.require_root()?;
        if !is_kebab_id(&finding.id) {
            return Err(invalid(format!("発見の id `{}` は kebab-case で書いてください", finding.id)));
        }
        if !is_known_or_custom(&finding.kind, FINDING_KINDS) {
            return Err(invalid(format!("未知の kind `{}` です", finding.kind)));
        }
        if finding.summary.trim().is_empty() {
            return Err(invalid("summary が空です"));
        }
        if finding.at.is_empty() {
            finding.at = now_rfc3339();
        }
        if let Some(sid) = &finding.scenario
            && self.script.scenario(sid).is_none()
        {
            return Err(invalid(format!("シナリオ `{sid}` がありません")));
        }
        finding.daihon = 2;
        let rel = format!("{}/findings/{}.json", self.script.state_dir(), finding.id);
        if self.abs(&rel).exists() {
            return Err(invalid(format!("発見 `{}` はもうあります（書き換えない。新しい id で置く）", finding.id)));
        }
        atomic_write(&self.abs(&rel), &to_json_string(&finding)).map_err(|e| io(e, &rel))?;
        if finding.from == crate::state::FindingFrom::Human {
            self.note_human(&rel);
        }
        self.script.state.findings.push(finding);
        self.script.state.findings.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(rel)
    }

    /// シナリオを修正ループの順番待ちに入れる（Kantoku だけが使う）。`checks` は
    /// 修正ループの前から落ちていた自動のチェック。いま落ちていないものは入れない。
    /// 同じシナリオは 2 度入らない（チェックが増えたら足し、入った日時はそのまま）。
    /// 書く前に、もう有効でない件（どのチェックも落ちていない）を落とす。
    pub fn enqueue_fix(&mut self, scenario: &str, checks: &[String], at: Option<String>) -> CoreResult<crate::fix_queue::Enqueued> {
        use crate::fix_queue::{Enqueued, FixQueueEntry, failing_auto_checks, pruned};
        self.require_v2("修正ループの順番待ち")?;
        self.require_root()?;
        self.active_entry(scenario)?;
        let failing: Vec<String> = failing_auto_checks(&self.script, scenario).into_iter().map(|(id, _)| id).collect();
        let checks: Vec<String> = failing.iter().filter(|id| checks.contains(id)).cloned().collect();
        if checks.is_empty() {
            return Err(invalid(format!("`{scenario}` に、順番待ちに入れる落ちた自動のチェックがありません")));
        }
        let mut q = pruned(&self.script);
        let outcome = match q.entries.iter_mut().find(|e| e.scenario == scenario) {
            Some(e) => {
                let added: Vec<String> = checks.iter().filter(|c| !e.checks.contains(c)).cloned().collect();
                e.checks.extend(added.iter().cloned());
                Enqueued::Already { scenario: scenario.to_string(), checks: e.checks.clone(), at: e.at.clone(), added_checks: added }
            }
            None => {
                let at = at.unwrap_or_else(now_rfc3339);
                if !is_rfc3339(&at) {
                    return Err(invalid(format!("入った日時 `{at}` が RFC 3339 ではありません")));
                }
                q.entries.push(FixQueueEntry {
                    scenario: scenario.to_string(),
                    checks: checks.clone(),
                    at: at.clone(),
                    reason: crate::fix_queue::FixReason::Failing,
                    extra: Map::new(),
                });
                Enqueued::Added { scenario: scenario.to_string(), checks, at }
            }
        };
        self.write_fix_queue(q)?;
        Ok(outcome)
    }

    /// シナリオを「作る」（`reason` が `build`）として修正ループの順番待ちに入れる（Kantoku だけが使う）。
    /// 落ちたチェックが無くても入り、作り終わる（通った・人の確認待ち）か外すまで残る。
    /// 見送ったシナリオ・一覧に無いシナリオ・もう作り終わったシナリオは入れない。
    /// もう入っているシナリオは 2 度入らない（理由も日時もそのまま。`Already` を返す）。
    /// ほかの入れられる条件（詳細・依存・ペルソナの承認など）は呼ぶ側で確かめる。
    pub fn enqueue_build(&mut self, scenario: &str, at: Option<String>) -> CoreResult<crate::fix_queue::Enqueued> {
        use crate::fix_queue::{Enqueued, FixQueueEntry, FixReason, build_unfinished, pruned};
        self.require_v2("修正ループの順番待ち")?;
        self.require_root()?;
        self.active_entry(scenario)?;
        let mut q = pruned(&self.script);
        if let Some(e) = q.entries.iter().find(|e| e.scenario == scenario) {
            return Ok(Enqueued::Already {
                scenario: scenario.to_string(),
                checks: e.checks.clone(),
                at: e.at.clone(),
                added_checks: Vec::new(),
            });
        }
        let report = crate::derive::status_report(&self.script);
        if let Some(v) = report.scenario(scenario)
            && !build_unfinished(v.status)
        {
            return Err(invalid(format!("`{scenario}` はもう作り終わっています（{}）", v.status.label())));
        }
        let at = at.unwrap_or_else(now_rfc3339);
        if !is_rfc3339(&at) {
            return Err(invalid(format!("入った日時 `{at}` が RFC 3339 ではありません")));
        }
        q.entries.push(FixQueueEntry {
            scenario: scenario.to_string(),
            checks: Vec::new(),
            at: at.clone(),
            reason: FixReason::Build,
            extra: Map::new(),
        });
        self.write_fix_queue(q)?;
        Ok(Enqueued::Added { scenario: scenario.to_string(), checks: Vec::new(), at })
    }

    /// シナリオを修正ループの順番待ちから外す（理由によらない。Kantoku だけが使う）。
    /// 入っていなければ（もう有効でない件も含む）エラー。外したあと、もう有効でない件も落とす。
    pub fn dequeue_fix(&mut self, scenario: &str) -> CoreResult<()> {
        self.require_v2("修正ループの順番待ち")?;
        self.require_root()?;
        let mut q = crate::fix_queue::pruned(&self.script);
        let before = q.entries.len();
        q.entries.retain(|e| e.scenario != scenario);
        if q.entries.len() == before {
            return Err(invalid(format!("`{scenario}` は修正ループの順番待ちに入っていません")));
        }
        self.write_fix_queue(q)
    }

    /// 修正ループの順番待ちから、もう有効でない件（`failing` は入れたチェックがどれも落ちていない、
    /// `build` は通った・人の確認待ち、どちらも見送った、一覧にない）を落とす（Kantoku だけが使う）。中身が変わったときだけ書く。
    /// 戻り値は順番待ちから消えたシナリオ。
    pub fn prune_fix_queue(&mut self) -> CoreResult<Vec<String>> {
        if self.script.version != Version::V2 || self.root.as_os_str().is_empty() {
            return Ok(Vec::new());
        }
        let q = crate::fix_queue::pruned(&self.script);
        if q == self.script.state.fix_queue {
            return Ok(Vec::new());
        }
        let removed: Vec<String> = self
            .script
            .state
            .fix_queue
            .entries
            .iter()
            .filter(|e| !q.entries.iter().any(|k| k.scenario == e.scenario))
            .map(|e| e.scenario.clone())
            .collect();
        self.write_fix_queue(q)?;
        Ok(removed)
    }

    /// 順番待ちを書く。空ならファイルを消す（空のときは何も出さない）。
    fn write_fix_queue(&mut self, q: crate::fix_queue::FixQueue) -> CoreResult<()> {
        let rel = format!("{}/fix-queue.json", self.script.state_dir());
        let path = self.abs(&rel);
        if q.entries.is_empty() {
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| io(e, &rel))?;
            }
        } else {
            atomic_write(&path, &to_json_string(&q)).map_err(|e| io(e, &rel))?;
        }
        self.script.state.fix_queue = q;
        Ok(())
    }

    /// 通し稽古を記録する。`persona_hash`・`purpose_hash` が空なら今の中身から計算する。
    pub fn add_rehearsal(&mut self, scenario: &str, mut rehearsal: Rehearsal) -> CoreResult<()> {
        self.require_v2("通し稽古")?;
        self.require_root()?;
        let entry = self.active_entry(scenario)?;
        if !entry.personas.contains(&rehearsal.persona) {
            return Err(invalid(format!("ペルソナ `{}` は `{scenario}` の行にありません", rehearsal.persona)));
        }
        let persona = self
            .script
            .persona(&rehearsal.persona)
            .ok_or_else(|| invalid(format!("ペルソナ `{}` がありません", rehearsal.persona)))?;
        if rehearsal.persona_hash.is_empty() {
            rehearsal.persona_hash = persona.hash.clone();
        }
        if rehearsal.purpose_hash.is_empty() {
            rehearsal.purpose_hash = entry.purpose_hash();
        }
        if rehearsal.at.is_empty() {
            rehearsal.at = now_rfc3339();
        }
        if rehearsal.summary.trim().is_empty() {
            return Err(invalid("通し稽古の summary が空です"));
        }
        let mut st = self.scenario_state(scenario);
        if st.rehearsals.iter().any(|r| r.id == rehearsal.id) {
            return Err(invalid(format!("通し稽古 `{}` はもうあります", rehearsal.id)));
        }
        st.rehearsals.push(rehearsal);
        self.write_scenario_state(st)
    }

    /// 仮想テストの穴を記録する。
    pub fn add_virtual_gap(&mut self, scenario: &str, gap: VirtualGap) -> CoreResult<()> {
        self.require_v2("仮想テストの穴")?;
        self.require_root()?;
        let entry = self.active_entry(scenario)?;
        for side in [&gap.virtual_side, &gap.real] {
            if entry.check(&side.check).is_none() {
                return Err(invalid(format!("チェック `{scenario}/{}` がありません", side.check)));
            }
            if !is_rfc3339(&side.at) {
                return Err(invalid("at は時差つきの RFC 3339 で書いてください"));
            }
        }
        let mut st = self.scenario_state(scenario);
        st.virtual_gaps.push(gap);
        self.write_scenario_state(st)
    }

    /// 通知済みの記録。v1 では `notified_pass_at` に書く。
    pub fn mark_notified(&mut self, scenario: &str, event: &str, at: Option<String>) -> CoreResult<()> {
        self.require_root()?;
        self.active_entry(scenario)?;
        let at = at.unwrap_or_else(now_rfc3339);
        if self.script.version == Version::V1 {
            let path = self.v1_path(scenario)?;
            let text = std::fs::read_to_string(&path).map_err(|e| io(e, &path.display().to_string()))?;
            let updated = set_front_matter(&text, &[("notified_pass_at", at.as_str())]);
            atomic_write(&path, &updated).map_err(|e| io(e, &path.display().to_string()))?;
            return self.reload();
        }
        let mut st = self.scenario_state(scenario);
        st.notified.insert(event.to_string(), at);
        self.write_scenario_state(st)
    }

    /// 再実行用スクリプトの置き場所（ルートからの相対パス、18.6）。
    pub fn script_path(&self, scenario: &str, check: &str) -> String {
        join_rel(&self.script.state_dir(), &format!("scripts/{scenario}/{check}.sh"))
    }

    /// 再実行用スクリプトが今の定義で使えるか（見出し行の def-hash が今の定義ハッシュと一致するか）。
    pub fn script_is_current(&self, scenario: &str, check: &str) -> bool {
        let Some(def) = self.script.scenario(scenario).and_then(|e| e.check(check)) else { return false };
        let path = self.abs(&self.script_path(scenario, check));
        let Ok(text) = std::fs::read_to_string(path) else { return false };
        text.lines()
            .take(10)
            .any(|l| l.strip_prefix("# def-hash:").map(str::trim) == Some(def.def_hash.as_str()))
    }

    fn v1_path(&self, scenario: &str) -> CoreResult<std::path::PathBuf> {
        let e = self.script.scenario(scenario).ok_or_else(|| invalid(format!("シナリオ `{scenario}` がありません")))?;
        let rel = e.legacy.as_ref().map(|l| l.path.clone()).ok_or_else(|| invalid("v1 のファイルの場所が分かりません"))?;
        Ok(self.abs(&rel))
    }

    /// v1 の本文への書き戻し。触る必要のない行は 1 文字も変えない。
    fn write_back_v1(&mut self, scenario: &str, check: &str, record: &Record) -> CoreResult<()> {
        let path = self.v1_path(scenario)?;
        let text = std::fs::read_to_string(&path).map_err(|e| io(e, &path.display().to_string()))?;
        let marker = match record.state {
            RecordState::Passed => "x",
            RecordState::Failed => "!",
            RecordState::Pending => " ",
        };
        let reason = match record.state {
            RecordState::Failed => record.evidence.summary.clone(),
            _ => None,
        };
        let updated = v1_set_check(&text, check, marker, reason.as_deref())
            .ok_or_else(|| invalid(format!("チェック `{scenario}/{check}` の行が見つかりません")))?;
        let updated = v1_recompute(&updated);
        let by = match record.by {
            By::Human => "manual".to_string(),
            other => record.actor.clone().unwrap_or_else(|| other.as_str().to_string()),
        };
        let at = record.at.clone().unwrap_or_else(now_rfc3339);
        let updated = set_front_matter(&updated, &[("last_checked_at", at.as_str()), ("last_checked_by", by.as_str())]);
        atomic_write(&path, &updated).map_err(|e| io(e, &path.display().to_string()))?;
        self.reload()
    }
}

/// 人の確認を製品で通した記録から、土台確認の記録を作る（`evidence.target` は `product`）。
fn foundation_from_check(record: &Record) -> Record {
    Record {
        state: RecordState::Passed,
        by: By::Human,
        actor: record.actor.clone().or_else(|| Some("owner".into())),
        at: record.at.clone(),
        def_hash: record.def_hash.clone(),
        evidence: Evidence {
            target: Some("product".into()),
            device: record.evidence.device.clone(),
            summary: Some("製品で人の確認を通したので、土台の確認も済んだ".into()),
            ..Default::default()
        },
        extra: Map::new(),
    }
}

fn split_keep_newline(text: &str) -> (Vec<String>, bool) {
    let trailing = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    (body.split('\n').map(str::to_string).collect(), trailing)
}

fn join_lines(lines: &[String], trailing: bool) -> String {
    let mut out = lines.join("\n");
    if trailing {
        out.push('\n');
    }
    out
}

/// v1 のチェック行の状態記号を置き換え、直後の `reason` 行を差し替える。
pub(crate) fn v1_set_check(text: &str, check: &str, marker: &str, reason: Option<&str>) -> Option<String> {
    let (lines, trailing) = split_keep_newline(text);
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 1);
    let mut found = false;
    let mut i = 0;
    let mut in_steps = false;
    while i < lines.len() {
        let line = &lines[i];
        if line.starts_with("### Step ") {
            in_steps = true;
        } else if line.starts_with("## ") {
            in_steps = false;
        }
        let matches = !found
            && in_steps
            && crate::legacy::parse_v1_check(line).is_some_and(|(_, _, id, _, _)| id == check);
        if matches {
            found = true;
            let close = line[3..].find(']').map(|c| c + 3)?;
            out.push(format!("- [{marker}]{}", &line[close + 1..]));
            if i + 1 < lines.len() && lines[i + 1].trim_start().starts_with("- reason:") && lines[i + 1].starts_with([' ', '\t']) {
                i += 1;
            }
            if let Some(r) = reason.map(str::trim).filter(|r| !r.is_empty()) {
                out.push(format!("  - reason: {r}"));
            }
        } else {
            out.push(line.clone());
        }
        i += 1;
    }
    found.then(|| join_lines(&out, trailing))
}

/// v1 のステップの `status`・`failed_check` と front matter の `status` を、チェックの記号から導出し直す。
pub(crate) fn v1_recompute(text: &str) -> String {
    let (mut lines, trailing) = split_keep_newline(text);
    // ステップごとにチェックを集める。
    struct StepLines {
        status_line: Option<usize>,
        failed_line: Option<usize>,
        heading: usize,
        checks: Vec<(String, Mode, String)>,
    }
    let mut steps: Vec<StepLines> = Vec::new();
    let mut attributing = true;
    let mut in_fence = false;
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if in_fence {
            continue;
        }
        if line.starts_with("## ") {
            attributing = line.trim() == "## ステップ";
            continue;
        }
        if line.starts_with("### Step ") {
            steps.push(StepLines { status_line: None, failed_line: None, heading: i, checks: Vec::new() });
            attributing = true;
            continue;
        }
        if !attributing {
            continue;
        }
        let Some(step) = steps.last_mut() else { continue };
        if line.starts_with("- status:") && step.checks.is_empty() {
            step.status_line = Some(i);
        } else if line.starts_with("- failed_check:") && step.checks.is_empty() {
            step.failed_line = Some(i);
        } else if let Some((marker, mode, id, _, _)) = crate::legacy::parse_v1_check(line) {
            step.checks.push((marker, mode, id));
        }
    }
    let inputs: Vec<Vec<CheckInput>> = steps
        .iter()
        .map(|s| {
            s.checks
                .iter()
                .map(|(m, mode, _)| CheckInput {
                    auto: mode.counts_as_auto(),
                    status: match crate::legacy::marker_state(m) {
                        Some(RecordState::Passed) => CheckStatus::Passed,
                        Some(RecordState::Failed) => CheckStatus::Failed,
                        _ => CheckStatus::Pending,
                    },
                })
                .collect()
        })
        .collect();
    let (statuses, failed_at, scenario) = derive_statuses(&inputs);
    // 後ろから書き換える（行番号がずれないように）。
    for (idx, step) in steps.iter().enumerate().rev() {
        let status = statuses[idx].to_string();
        let failed = failed_at[idx].map(|j| step.checks[j].2.clone());
        match (step.failed_line, &failed) {
            (Some(l), Some(f)) => {
                if lines[l] != format!("- failed_check: {f}") {
                    lines[l] = format!("- failed_check: {f}");
                }
            }
            (Some(l), None) => {
                lines.remove(l);
            }
            (None, Some(f)) => {
                let at = step.status_line.map_or(step.heading + 1, |s| s + 1);
                lines.insert(at, format!("- failed_check: {f}"));
            }
            (None, None) => {}
        }
        if let Some(l) = step.status_line {
            let want = format!("- status: {status}");
            if lines[l].trim_end() != want {
                lines[l] = want;
            }
        }
    }
    let text = join_lines(&lines, trailing);
    set_front_matter(&text, &[("status", &scenario.to_string())])
}

/// front matter の `key: value` の行だけを置き換える（なければ閉じの `---` の前に足す）。
pub(crate) fn set_front_matter(text: &str, pairs: &[(&str, &str)]) -> String {
    let (mut lines, trailing) = split_keep_newline(text);
    if lines.first().map(|l| l.trim()) != Some("---") {
        return text.to_string();
    }
    let Some(end) = lines.iter().skip(1).position(|l| l.trim() == "---").map(|i| i + 1) else {
        return text.to_string();
    };
    let mut insert_at = end;
    for (key, value) in pairs {
        let prefix = format!("{key}:");
        let want = format!("{key}: {value}");
        match lines[1..insert_at].iter().position(|l| l.starts_with(&prefix)) {
            Some(pos) => {
                if lines[pos + 1] != want {
                    lines[pos + 1] = want;
                }
            }
            None => {
                lines.insert(insert_at, want);
                insert_at += 1;
            }
        }
    }
    join_lines(&lines, trailing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &str = "---\nid: demo\ntitle: \"デモ: 引用\"\npriority: P1\nstatus: pending\nlast_checked_at: null\nkantoku_plan_id: \"plan-1\"\n---\n\n## 概要\n本文。\n\n## ステップ\n\n### Step 1: 最初\n- status: pending\n\n- [ ] [auto] s1-c1: 一つ目\n- [-] [manual] s1-c2: 飛ばした\n- [X] [auto] s1-c3: 大文字\n\n## メモ\n- [ ] これはチェックではない\n";

    #[test]
    fn v1_write_back_changes_only_needed_lines() {
        let t = v1_set_check(V1, "s1-c1", "!", Some("動かない")).unwrap();
        let t = v1_recompute(&t);
        let t = set_front_matter(&t, &[("last_checked_at", "2026-12-02T10:00:00+09:00"), ("last_checked_by", "manual")]);
        assert!(t.contains("- [!] [auto] s1-c1: 一つ目\n  - reason: 動かない\n"));
        assert!(t.contains("- [-] [manual] s1-c2: 飛ばした"));
        assert!(t.contains("- [X] [auto] s1-c3: 大文字"));
        assert!(t.contains("- status: failed\n- failed_check: s1-c1\n"));
        assert!(t.contains("\nstatus: failed\n"));
        assert!(t.contains("title: \"デモ: 引用\"\n"));
        assert!(t.contains("kantoku_plan_id: \"plan-1\"\n"));
        assert!(t.contains("last_checked_by: manual\n---"));
        assert!(t.ends_with("## メモ\n- [ ] これはチェックではない\n"));
        // 通過に戻すと failed_check の行は消え、reason も消える。
        let t2 = v1_recompute(&v1_set_check(&t, "s1-c1", "x", None).unwrap());
        assert!(!t2.contains("failed_check"));
        assert!(!t2.contains("reason"));
        assert!(t2.contains("- [x] [auto] s1-c1: 一つ目\n- [-]"));
    }
}
