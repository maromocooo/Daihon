//! ファイルをまたぐ形式チェック（仕様 20 章）。ファイルの中で完結するものは読み込み（`v2.rs`）で出す。

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::common::{char_len, is_rfc3339};
use crate::issue::Issue;
use crate::script::{Dependency, Mode, Script};
use crate::state::{By, CriterionResult, FINDING_KINDS, Record, RecordState, SpikeVerdict};
use crate::v2::is_known_or_custom;

pub(crate) fn validate_v2(script: &Script) -> Vec<Issue> {
    let mut out = Vec::new();
    let list_rel = script.rel("scenarios.md");
    let lp = Some(list_rel.as_str());

    // 一覧: id の重複、ペルソナ、依存、リスク、長さ。
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let spike_ids: HashSet<&str> = script.spikes.iter().map(|s| s.id.as_str()).collect();
    let persona_ids: HashSet<&str> = script.personas.iter().map(|p| p.id.as_str()).collect();
    for e in &script.scenarios {
        if seen.insert(e.id.as_str(), e.line.unwrap_or(0)).is_some() {
            out.push(Issue::new("V2-LIST-DUP-ID", lp, e.line, format!("シナリオの id `{}` が重複しています", e.id)));
        }
        if spike_ids.contains(e.id.as_str()) {
            out.push(Issue::new("V2-LIST-DUP-ID", lp, e.line, format!("シナリオの id `{}` が先行調査の id と重なっています", e.id)));
        }
        if !e.declined && e.personas.is_empty() {
            out.push(Issue::new(
                "V2-LIST-PERSONA",
                lp,
                e.line,
                format!("`{}` にペルソナがありません（どのペルソナが使うか書けないシナリオは見送りへ）", e.id),
            ));
        }
        let mut ps = HashSet::new();
        for pid in &e.personas {
            if !ps.insert(pid.as_str()) {
                out.push(Issue::new("V2-LIST-PERSONA", lp, e.line, format!("`{}` にペルソナ `@{pid}` が 2 回あります", e.id)));
            }
            if !persona_ids.contains(pid.as_str()) {
                out.push(Issue::new("V2-LIST-PERSONA", lp, e.line, format!("ペルソナ `@{pid}` の personas/{pid}.md がありません")));
            }
        }
        if e.declined && e.reason.is_none() {
            out.push(Issue::new("V2-LIST-REASON", lp, e.line, format!("見送った `{}` に `reason:` がありません", e.id)));
        }
        if char_len(&e.summary) > 80 {
            out.push(Issue::new("V2-LIST-LONG", lp, e.line, format!("`{}` の説明が 80 文字を超えています", e.id)));
        }
        for dep in &e.after {
            match dep {
                Dependency::Spike(id) if !spike_ids.contains(id.as_str()) => out.push(Issue::new(
                    "V2-LIST-AFTER",
                    lp,
                    e.line,
                    format!("依存先の先行調査 spikes/{id}.md がありません"),
                )),
                Dependency::Scenario(id) if id == &e.id => {
                    out.push(Issue::new("V2-LIST-AFTER", lp, e.line, format!("`{}` が自分自身に依存しています", e.id)))
                }
                Dependency::Scenario(id) => match script.scenario(id) {
                    None => out.push(Issue::new("V2-LIST-AFTER", lp, e.line, format!("依存先のシナリオ `{id}` が一覧にありません"))),
                    Some(t) if t.declined && !e.declined => out.push(Issue::new(
                        "V2-LIST-AFTER-DECLINED",
                        lp,
                        e.line,
                        format!("`{}` が見送ったシナリオ `{id}` に依存しています（満たされることがありません）", e.id),
                    )),
                    _ => {}
                },
                _ => {}
            }
        }
        if !e.declined && !e.risk.is_empty() && !e.after.iter().any(|d| matches!(d, Dependency::Spike(_))) {
            out.push(Issue::new(
                "V2-LIST-RISK-NOSPIKE",
                lp,
                e.line,
                format!("`{}` にリスクフラグ（{}）があるのに、先行調査への依存がありません", e.id, e.risk.join(", ")),
            ));
        }
        // 立て忘れたリスクフラグ。
        if let Some(d) = &e.detail {
            let has = |f: &str| e.risk.iter().any(|r| r == f);
            let reasons: HashSet<&str> = e.checks().flat_map(|c| c.reasons.iter().map(String::as_str)).collect();
            let mut implied = Vec::new();
            if reasons.contains("physical-input") && !has("input-device") {
                implied.push("input-device（[manual:physical-input] があるため）");
            }
            if reasons.contains("os-dialog") && !has("os-permission") {
                implied.push("os-permission（[manual:os-dialog] があるため）");
            }
            if d.hosts.len() >= 2 && !has("multi-machine") {
                implied.push("multi-machine（hosts が 2 つ以上あるため）");
            }
            for i in implied {
                out.push(Issue::new("V2-RISK-IMPLIED", lp, e.line, format!("`{}` にリスクフラグ {i} がありません", e.id)));
            }
            // 要件と covers。
            let req_ids: HashSet<&str> = d.requirements.iter().map(|r| r.id.as_str()).collect();
            let mut covered: HashSet<&str> = HashSet::new();
            for c in e.checks() {
                for r in &c.covers {
                    if req_ids.contains(r.as_str()) {
                        covered.insert(r.as_str());
                    } else {
                        out.push(Issue::new(
                            "V2-CHECK-COVERS",
                            Some(&d.path),
                            Some(c.line),
                            format!("チェック `{}` の covers が存在しない要件 `{r}` を指しています", c.id),
                        ));
                    }
                }
            }
            // 補助行 `title:`（15.6）: 人の確認に見出しが無ければ警告（ページは covers の最初の要件の文を見出しに使う）。
            for c in e.checks().filter(|c| c.mode == Mode::Manual && c.title.is_none()) {
                out.push(Issue::new(
                    "V2-CHECK-TITLE",
                    Some(&d.path),
                    Some(c.line),
                    format!(
                        "`{}` の人の確認 `{}` に見出し（`title:`）がありません（ページでは covers の最初の要件の文を見出しに使います）",
                        e.id, c.id
                    ),
                ));
            }
            // 補助行 `spike:`（15.6）: manual のチェックにだけ、存在する先行調査を指して書ける。
            for c in e.checks().filter(|c| !c.spikes.is_empty()) {
                let line = Some(if c.spike_line > 0 { c.spike_line } else { c.line });
                if c.mode != Mode::Manual {
                    out.push(Issue::new(
                        "V2-CHECK-SPIKE",
                        Some(&d.path),
                        line,
                        format!(
                            "`{}` の `{}` は自動のチェックです。`spike:` の補助行は人の確認（manual）のチェックにだけ書けます",
                            e.id, c.id
                        ),
                    ));
                    continue;
                }
                for s in &c.spikes {
                    if !spike_ids.contains(s.as_str()) {
                        out.push(Issue::new(
                            "V2-CHECK-SPIKE",
                            Some(&d.path),
                            line,
                            format!("`{}` の `{}` の `spike:` が、存在しない先行調査 `{s}` を指しています", e.id, c.id),
                        ));
                    }
                }
            }
            for r in &d.requirements {
                if !covered.contains(r.id.as_str()) {
                    out.push(Issue::new("V2-REQ-UNCOVERED", Some(&d.path), Some(r.line), format!("要件 `{}` を覆うチェックがありません", r.id)));
                }
            }
        }
    }
    if script.active_scenarios().next().is_none() && script.files.contains(&list_rel) {
        out.push(Issue::new("V2-LIST-EMPTY", lp, None, "稼働中のシナリオが 1 つもありません"));
    }
    // 依存の循環。
    for e in script.active_scenarios() {
        if has_cycle(script, &e.id) {
            out.push(Issue::new("V2-LIST-AFTER", lp, e.line, format!("`{}` の依存に循環があります", e.id)));
        }
    }

    // ペルソナ・先行調査が使われているか。
    let used_personas: HashSet<&str> = script.active_scenarios().flat_map(|e| e.personas.iter().map(String::as_str)).collect();
    for p in &script.personas {
        if !used_personas.contains(p.id.as_str()) {
            out.push(Issue::new("V2-PERSONA-UNUSED", Some(&p.path), None, format!("ペルソナ `{}` を使う稼働中のシナリオがありません", p.id)));
        }
    }
    let used_spikes: HashSet<&str> = script
        .active_scenarios()
        .flat_map(|e| e.after.iter())
        .filter_map(|d| match d {
            Dependency::Spike(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    for s in &script.spikes {
        if !used_spikes.contains(s.id.as_str()) {
            out.push(Issue::new("V2-SPIKE-UNUSED", Some(&s.path), None, format!("先行調査 `{}` に依存する稼働中のシナリオがありません", s.id)));
        }
    }

    // 仕分け。
    let triage_rel = script.rel("triage.md");
    let finding_ids: HashSet<&str> = script.state.findings.iter().map(|f| f.id.as_str()).collect();
    for t in &script.triage {
        for r in &t.refs {
            let ok = match r {
                Dependency::Scenario(id) => script.scenario(id).is_some(),
                Dependency::Spike(id) => spike_ids.contains(id.as_str()),
            };
            if !ok {
                out.push(Issue::new("V2-TRIAGE-REF", Some(&triage_rel), Some(t.line), format!("反映先 `{r}` が存在しません")));
            }
        }
        if !finding_ids.contains(t.finding.as_str()) {
            out.push(Issue::new("V2-TRIAGE-UNKNOWN", Some(&triage_rel), Some(t.line), format!("発見 `{}` のファイルがありません", t.finding)));
        }
    }

    validate_state(script, &mut out);
    out
}

fn has_cycle(script: &Script, start: &str) -> bool {
    let mut stack: Vec<&str> = vec![start];
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    while let Some(id) = stack.pop() {
        let Some(e) = script.scenario(id) else { continue };
        for d in &e.after {
            if let Dependency::Scenario(next) = d {
                if next == start {
                    return true;
                }
                if visited.insert(next.as_str()) {
                    stack.push(next.as_str());
                }
            }
        }
    }
    false
}

/// 記録 1 件の確認（読み込んだ状態と、書き込む前の両方で使う）。
pub(crate) fn record_problems(record: &Record, mode: Option<Mode>) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let ev = &record.evidence;
    match &record.at {
        Some(at) if !is_rfc3339(at) => out.push(("V2-STATE-RECORD", format!("`at`（{at}）は時差つきの RFC 3339 で書いてください"))),
        None if record.by != By::Legacy => out.push(("V2-STATE-RECORD", "`at` がありません".to_string())),
        _ => {}
    }
    if !record.def_hash.starts_with("sha256:") {
        out.push(("V2-STATE-RECORD", "`def_hash` は sha256:… で書いてください".to_string()));
    }
    let missing = |what: &str| ("V2-STATE-RECORD", format!("by: {} の記録には {what} が必要です", record.by));
    match record.by {
        By::Script => {
            if ev.script.is_none() {
                out.push(missing("evidence.script"));
            }
            if ev.exit_code.is_none() {
                out.push(missing("evidence.exit_code"));
            }
        }
        By::Judge => {
            if record.actor.is_none() {
                out.push(missing("actor"));
            }
            if record.state != RecordState::Pending && ev.probability.is_none() {
                out.push(missing("evidence.probability"));
            }
        }
        By::Model => {
            if record.actor.is_none() {
                out.push(missing("actor"));
            }
            if ev.summary.is_none() {
                out.push(missing("evidence.summary"));
            }
        }
        By::Yakusha => {
            if ev.rehearsal.is_none() {
                out.push(missing("evidence.rehearsal"));
            }
        }
        By::Legacy => {
            if ev.source.is_none() {
                out.push(missing("evidence.source"));
            }
        }
        By::Human => {}
        By::Ci => {
            for msg in crate::ci::ci_evidence_problems(record.by, ev) {
                out.push(("V2-STATE-RECORD", msg));
            }
        }
    }
    if let Some(p) = ev.probability
        && !(0.0..=1.0).contains(&p)
    {
        out.push(("V2-STATE-RECORD", "evidence.probability は 0 以上 1 以下です".to_string()));
    }
    if let Some(env) = &ev.env
        && env != "virtual"
        && env != "real"
    {
        out.push(("V2-STATE-RECORD", format!("evidence.env は virtual か real です（実際: {env}）")));
    }
    if record.state == RecordState::Failed && ev.summary.is_none() {
        out.push(("V2-STATE-RECORD", "failed の記録には evidence.summary（理由）が必要です".to_string()));
    }
    if mode == Some(Mode::Manual) && record.state == RecordState::Passed && !matches!(record.by, By::Human | By::Legacy) {
        out.push((
            "V2-STATE-MANUAL-PASS",
            format!("[manual] のチェックを passed にできるのは human と legacy だけです（実際: {}）", record.by),
        ));
    }
    out
}

/// 土台確認の記録の確認。
pub(crate) fn foundation_problems(record: &Record, is_foundation: bool) -> Vec<String> {
    let mut out = Vec::new();
    if !is_foundation {
        out.push("[foundation] でないチェックに土台確認の記録があります".to_string());
    }
    if record.by != By::Human {
        out.push(format!("土台確認の by は human です（実際: {}）", record.by));
    }
    if record.state == RecordState::Pending {
        out.push("土台確認の state は passed か failed です".to_string());
    }
    if record.evidence.target.is_none() {
        out.push("土台確認には evidence.target（何で確かめたか）が必要です".to_string());
    }
    out
}

fn validate_state(script: &Script, out: &mut Vec<Issue>) {
    let sdir = script.state_dir();
    for (sid, st) in &script.state.scenarios {
        let rel = format!("{sdir}/scenarios/{sid}.json");
        let p = Some(rel.as_str());
        let entry = script.scenario(sid);
        if entry.is_none() {
            out.push(Issue::new("V2-STATE-ORPHAN", p, None, format!("一覧にないシナリオ `{sid}` の状態です")));
        }
        for (cid, ce) in &st.checks {
            let check = entry.and_then(|e| e.check(cid));
            if entry.is_some() && check.is_none() {
                out.push(Issue::new("V2-STATE-ORPHAN", p, None, format!("中身にないチェック `{sid}/{cid}` の状態です")));
            }
            if ce.result.is_none() && ce.foundation.is_none() {
                out.push(Issue::new("V2-STATE-JSON", p, None, format!("`{cid}` に result も foundation もありません")));
            }
            for r in ce.result.iter().chain(ce.history.iter()) {
                for (code, msg) in record_problems(r, check.map(|c| c.mode)) {
                    out.push(Issue::new(code, p, None, format!("{cid}: {msg}")));
                }
            }
            if let Some(f) = &ce.foundation {
                for msg in foundation_problems(f, check.is_none_or(|c| c.foundation)) {
                    out.push(Issue::new("V2-STATE-FOUNDATION", p, None, format!("{cid}: {msg}")));
                }
                if let Some(at) = &f.at
                    && !is_rfc3339(at)
                {
                    out.push(Issue::new("V2-STATE-RECORD", p, None, format!("{cid}: 土台確認の `at` が RFC 3339 ではありません")));
                }
            }
            // 再実行用スクリプト。
            if let Some(r) = &ce.result
                && r.by == By::Script
                && let Some(path) = &r.evidence.script
            {
                check_script(script, path, &format!("{sid}/{cid}"), check.map(|c| c.def_hash.as_str()), p, out);
            }
        }
        for rh in &st.rehearsals {
            if !is_rfc3339(&rh.at) {
                out.push(Issue::new("V2-STATE-RECORD", p, None, format!("通し稽古 `{}` の at が RFC 3339 ではありません", rh.id)));
            }
            if entry.is_some_and(|e| !e.personas.contains(&rh.persona)) {
                out.push(Issue::new("V2-STATE-ORPHAN", p, None, format!("通し稽古 `{}` のペルソナ `{}` が一覧の行にありません", rh.id, rh.persona)));
            }
        }
        for g in &st.virtual_gaps {
            for side in [&g.virtual_side, &g.real] {
                if !is_rfc3339(&side.at) {
                    out.push(Issue::new("V2-STATE-RECORD", p, None, "仮想テストの穴の at が RFC 3339 ではありません"));
                }
            }
        }
        for (event, at) in &st.notified {
            if !is_rfc3339(at) {
                out.push(Issue::new("V2-STATE-RECORD", p, None, format!("notified.{event} が RFC 3339 ではありません")));
            }
        }
    }

    for (spid, st) in &script.state.spikes {
        let rel = format!("{sdir}/spikes/{spid}.json");
        let p = Some(rel.as_str());
        let def = script.spike(spid);
        if def.is_none() {
            out.push(Issue::new("V2-STATE-ORPHAN", p, None, format!("spikes/ にない先行調査 `{spid}` の結果です")));
        }
        let cur = &st.current;
        let mut bad = |msg: String| out.push(Issue::new("V2-STATE-SPIKE", p, None, msg));
        if !is_rfc3339(&cur.at) {
            bad("`at` が RFC 3339 ではありません".into());
        }
        if matches!(cur.by, By::Yakusha | By::Legacy) {
            bad(format!("先行調査の by に {} は使えません", cur.by));
        }
        if matches!(cur.by, By::Judge | By::Model) && cur.actor.is_none() {
            bad(format!("by: {} の結果には actor が必要です", cur.by));
        }
        if cur.evidence.summary.is_none() {
            bad("evidence.summary が必要です".into());
        }
        if cur.result == SpikeVerdict::Conditional && cur.conditions.as_deref().is_none_or(|c| c.trim().is_empty()) {
            bad("conditional の結果には conditions が必要です".into());
        }
        if cur.result == SpikeVerdict::Go && cur.criteria.values().any(|c| *c == CriterionResult::Unmet) {
            bad("go なのに unmet の合格条件があります".into());
        }
        if let Some(d) = def
            && d.def_hash == cur.def_hash
        {
            for cid in cur.criteria.keys() {
                if !d.criteria.iter().any(|c| &c.0 == cid) {
                    bad(format!("合格条件 `{cid}` は定義にありません"));
                }
            }
        }
        if cur.result == SpikeVerdict::NoGo && !cur.criteria.values().any(|c| *c == CriterionResult::Unmet) {
            out.push(Issue::new("V2-STATE-SPIKE-NOUNMET", p, None, "no_go なのに unmet の合格条件がありません"));
        }
        // by: ci の結果は、run の URL・commit・run_checked が根拠に要る（18.1）。
        for (i, r) in std::iter::once(cur).chain(st.history.iter()).enumerate() {
            let which = if i == 0 { format!("先行調査 {spid}") } else { format!("先行調査 {spid} の history[{}]", i - 1) };
            for msg in crate::ci::ci_evidence_problems(r.by, &r.evidence) {
                out.push(Issue::new("V2-STATE-RECORD", p, None, format!("{which}: {msg}")));
            }
        }
    }

    let ci_rel = format!("{sdir}/{}", crate::ci::CI_RUNS_FILE);
    for (i, run) in script.state.ci_runs.runs.iter().enumerate() {
        for msg in run.problems() {
            out.push(Issue::new("V2-STATE-RECORD", Some(&ci_rel), None, format!("runs[{i}]（{}）: {msg}", run.run_url)));
        }
    }

    let approvals_rel = format!("{sdir}/approvals.json");
    for (pid, a) in &script.state.approvals.personas {
        if script.persona(pid).is_none() {
            out.push(Issue::new("V2-STATE-ORPHAN", Some(&approvals_rel), None, format!("personas/ にないペルソナ `{pid}` の承認です")));
        }
        if !a.hash.starts_with("sha256:") || !is_rfc3339(&a.at) || a.by.trim().is_empty() {
            out.push(Issue::new("V2-STATE-APPROVAL", Some(&approvals_rel), None, format!("`{pid}` の承認は hash（sha256:…）・at（RFC 3339）・by が必要です")));
        }
    }

    for f in &script.state.findings {
        let rel = format!("{sdir}/findings/{}.json", f.id);
        let p = Some(rel.as_str());
        if !is_known_or_custom(&f.kind, FINDING_KINDS) {
            out.push(Issue::new("V2-STATE-FINDING", p, None, format!("未知の kind `{}` です", f.kind)));
        }
        if !is_rfc3339(&f.at) {
            out.push(Issue::new("V2-STATE-FINDING", p, None, "`at` が RFC 3339 ではありません"));
        }
        if f.summary.trim().is_empty() {
            out.push(Issue::new("V2-STATE-FINDING", p, None, "`summary` が空です"));
        }
        if let Some(sid) = &f.scenario
            && script.scenario(sid).is_none()
        {
            out.push(Issue::new("V2-STATE-ORPHAN", p, None, format!("発見が指すシナリオ `{sid}` が一覧にありません")));
        }
        if let Some(spid) = &f.spike
            && script.spike(spid).is_none()
        {
            out.push(Issue::new("V2-STATE-ORPHAN", p, None, format!("発見が指す先行調査 `{spid}` がありません")));
        }
    }
}

fn check_script(
    script: &Script,
    path: &str,
    check_ref: &str,
    current_hash: Option<&str>,
    p: Option<&str>,
    out: &mut Vec<Issue>,
) {
    let Some(header) = script.scripts.get(path) else {
        out.push(Issue::new("V2-STATE-SCRIPT", p, None, format!("{check_ref}: 再実行用スクリプト `{path}` がありません")));
        return;
    };
    match (&header.check_ref, &header.def_hash) {
        (Some(r), Some(h)) => {
            if r != check_ref {
                out.push(Issue::new("V2-STATE-SCRIPT", Some(path), None, format!("`# daihon-check: {r}` が記録のチェック `{check_ref}` と違います")));
            }
            if let Some(cur) = current_hash
                && cur != h
            {
                out.push(Issue::new(
                    "V2-STATE-SCRIPT",
                    Some(path),
                    None,
                    format!("スクリプトの def-hash が今のチェック定義と違います（{check_ref} の定義が変わったので作り直す）"),
                ));
            }
        }
        _ => out.push(Issue::new("V2-STATE-SCRIPT", Some(path), None, "先頭 10 行に `# daihon-check:` と `# def-hash:` の行がありません")),
    }
    if !header.executable {
        out.push(Issue::new("V2-STATE-SCRIPT", Some(path), None, "実行権限がありません"));
    }
}
