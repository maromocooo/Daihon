//! `daihon` CLI のうち、daihon-core を使う v2 の台本向けの処理（表示と記録）。

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use daihon_core::derive::{CheckStatus, ScenarioView, Status, StatusReport};
use daihon_core::state::{By, CriterionResult, Evidence, GapSide, RecordState, SpikeVerdict, VirtualGap};
use daihon_core::{
    CheckRecord, CoreConfig, Detected, FsSource, Mode, Project, Report, SpikeResultInput, Version,
    status_report,
};

/// ルートの台本が v2 なら読み込んで返す。
pub fn open_if_v2(root: &Path) -> Option<Project> {
    let src = FsSource::new(root);
    let cfg = CoreConfig::load(&src);
    match daihon_core::detect(&src, &cfg) {
        Detected::V2 { .. } => Project::open(root).ok(),
        _ => None,
    }
}

/// 形式チェックの結果を表示する。戻り値はエラーがないか。
pub fn print_report(project: &Project, report: &Report, as_json: bool) -> bool {
    if as_json {
        #[derive(serde::Serialize)]
        struct Out<'a> {
            version: Version,
            dir: &'a str,
            errors: usize,
            warnings: usize,
            issues: &'a [daihon_core::Issue],
        }
        let out = Out {
            version: project.version(),
            dir: &project.script.dir,
            errors: report.errors(),
            warnings: report.warnings(),
            issues: &report.issues,
        };
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else {
        for issue in &report.issues {
            println!("{issue}");
        }
        let label = match project.version() {
            Version::V2 => "v2",
            Version::V1 => "v1",
        };
        println!(
            "形式チェック（{label}・{}）: エラー {} 件、警告 {} 件",
            project.script.dir,
            report.errors(),
            report.warnings()
        );
    }
    report.is_ok()
}

fn mode_label(mode: Mode, reasons: &[String], foundation: bool) -> String {
    let mut s = match mode {
        Mode::Manual if reasons.is_empty() => "[manual]".to_string(),
        Mode::Manual => format!("[manual:{}]", reasons.join(",")),
        Mode::Auto => "[auto]".to_string(),
        Mode::Other => "[?]".to_string(),
    };
    if foundation {
        s.push_str(" [foundation]");
    }
    s
}

fn by_breakdown(v: &ScenarioView) -> String {
    if v.passed_by.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = v.passed_by.iter().map(|(by, n)| format!("{by} {n}")).collect();
    format!("（{}）", parts.join("・"))
}

/// オーナー向けの状態の表示（ペルソナ＋シナリオ 1 行＋進み具合＋誰が何を根拠に）。
pub fn render_status(r: &StatusReport) -> String {
    let mut out = String::new();
    let version = match r.version {
        Version::V2 => "v2",
        Version::V1 => "v1",
    };
    match &r.project {
        Some(p) if *p != r.title => out.push_str(&format!("{}（{p}）  台本 {version}: {}/\n", r.title, r.dir)),
        _ => out.push_str(&format!("{}  台本 {version}: {}/\n", r.title, r.dir)),
    }
    out.push_str("\nシナリオ\n");
    let mut declined = Vec::new();
    let mut human: Vec<String> = Vec::new();
    for v in &r.scenarios {
        if v.status == Status::Declined {
            declined.push(format!("{}  {} — 理由: {}", v.id, v.summary, v.reason.clone().unwrap_or_default()));
            continue;
        }
        let prio = v.priority.map(|p| format!("[{p}] ")).unwrap_or_default();
        let personas = v.personas.iter().map(|p| format!("@{p}")).collect::<Vec<_>>().join(" ");
        let waiting = if v.blocked_by.is_empty() { String::new() } else { format!("  依存待ち: {}", join(&v.blocked_by)) };
        let personas = if personas.is_empty() { String::new() } else { format!("  {personas}") };
        out.push_str(&format!("  {prio}{}  {}{personas}  {}{waiting}\n", v.id, v.status.label(), v.summary));
        if v.status == Status::Undetailed {
            continue;
        }
        let mut facts = vec![format!("チェック {}/{} 通過{}", v.counts.passed, v.counts.total, by_breakdown(v))];
        if v.counts.failed > 0 {
            facts.push(format!("失敗 {}", v.counts.failed));
        }
        if v.counts.pending > 0 {
            facts.push(format!("未検証 {}", v.counts.pending));
        }
        if !v.stale_checks.is_empty() {
            facts.push(format!("検証待ち（定義が変わった）: {}", v.stale_checks.join(", ")));
        }
        if !v.originals_stale.is_empty() {
            facts.push(format!(
                "検証待ち（原本の場所のファイルが変わった: {}）: {}",
                v.changed_originals.join(", "),
                v.originals_stale.join(", ")
            ));
        }
        if !v.risk.is_empty() {
            facts.push(format!("リスク: {}", v.risk.join(", ")));
        }
        if v.virtual_gaps > 0 {
            facts.push(format!("仮想テストの穴 {}", v.virtual_gaps));
        }
        match &v.rehearsal {
            Some(rh) => facts.push(format!(
                "通し稽古: {}{}",
                match rh.outcome {
                    daihon_core::Outcome::Reached => "辿り着けた",
                    daihon_core::Outcome::NotReached => "辿り着けなかった",
                    daihon_core::Outcome::Aborted => "中断",
                },
                if rh.stale { "（古い）" } else { "" }
            )),
            None if v.rehearsal_due => facts.push("通し稽古: 頃合い（まだ走らせていない）".into()),
            None => {}
        }
        out.push_str(&format!("      {}\n", facts.join(" ／ ")));
        for c in v.failures() {
            let rec = c.record.as_ref();
            let who = rec
                .map(|r| match &r.actor {
                    Some(a) => format!("{}・{a}", r.by),
                    None => r.by.to_string(),
                })
                .unwrap_or_default();
            let why = rec.and_then(|r| r.evidence.summary.clone()).unwrap_or_default();
            out.push_str(&format!("      止まっている: {}（{who}）{why}\n", c.id));
        }
        for step in &v.steps {
            for c in &step.checks {
                let pending = matches!(c.status, CheckStatus::Pending | CheckStatus::Stale);
                if c.mode == Mode::Manual && pending && v.status == Status::ReadyForManual {
                    let f = match c.foundation_confirmed {
                        Some(true) => "（土台確認済み）",
                        _ => "",
                    };
                    human.push(format!("  {}/{} {}{f} {}", v.id, c.id, mode_label(c.mode, &c.reasons, false), c.text));
                } else if c.foundation_confirmed == Some(false) {
                    human.push(format!("  {}/{} {} 土台確認待ち: {}", v.id, c.id, mode_label(c.mode, &c.reasons, true), c.text));
                }
            }
        }
    }
    if !declined.is_empty() {
        out.push_str("\n見送り\n");
        for d in &declined {
            out.push_str(&format!("  {d}\n"));
        }
    }
    if !r.personas.is_empty() {
        out.push_str("\nペルソナ\n");
        for p in &r.personas {
            let hint = match p.approval {
                daihon_core::ApprovalStatus::Approved => String::new(),
                _ => format!("（承認するとき: daihon approve persona {}）", p.id),
            };
            out.push_str(&format!("  @{}  {}  — {}{hint}\n", p.id, p.name, p.approval.label()));
        }
    }

    if !r.spikes.is_empty() {
        out.push_str("\n先行調査\n");
        for s in &r.spikes {
            let mut line = format!("  {}  {}", s.id, s.status.label());
            if let Some(c) = &s.conditions {
                line.push_str(&format!("（条件: {c}）"));
            }
            if s.status == daihon_core::SpikeStatus::Open {
                if let Some(d) = &s.deadline {
                    line.push_str(&format!("  期限 {d}"));
                }
                if s.overdue {
                    line.push_str("  期限切れ（続行・別方式・範囲を縮める を決める）");
                }
            }
            if s.stale {
                line.push_str("  結果は古い（問いか合格条件が変わった）");
            }
            if let Some(ci) = &s.ci_basis {
                line.push_str(&format!("  {ci}"));
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    if !r.ci_runs.is_empty() {
        out.push_str(&format!("\n{}（組ごとの最新。全部は daihon ci list --all）\n", daihon_core::ci::CI_LABEL));
        for run in &r.ci_runs {
            out.push_str(&format!("  {}  {}  {}\n", run.repo, run.workflow, run.basis_text()));
        }
    }
    if !human.is_empty() {
        out.push_str("\n人の確認（daihon check <シナリオ> <チェック> --pass|--fail、土台確認は --foundation）\n");
        for h in human {
            out.push_str(&h);
            out.push('\n');
        }
    }
    if !r.untriaged.is_empty() {
        out.push_str("\n未仕分けの発見（Sakka が triage.md に仕分ける）\n");
        for f in &r.untriaged {
            out.push_str(&format!("  {}  {}  {}\n", f.id, f.kind, f.summary));
        }
    }
    out
}

fn join<T: ToString>(v: &[T]) -> String {
    v.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

/// `daihon status`（v2・v1 とも daihon-core の導出で表示する）。
pub fn print_status(project: &Project, as_json: bool) {
    let r = status_report(&project.script);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
    } else {
        print!("{}", render_status(&r));
        if project.report.errors() > 0 {
            println!("\n形式エラーが {} 件あります（daihon validate で確認）", project.report.errors());
        }
    }
}

/// `daihon check` の v2 版の入力。
#[derive(Debug, Clone, Default)]
pub struct CheckArgs {
    pub scenario: String,
    pub check: String,
    pub pass: bool,
    pub fail: bool,
    pub reset: bool,
    pub reason: Option<String>,
    pub actor: Option<String>,
    pub device: Option<String>,
    pub foundation: bool,
    pub target: Option<String>,
    pub gap: Option<String>,
    pub go: bool,
    pub conditional: Option<String>,
    pub no_go: bool,
    /// 先行調査で満たせなかった合格条件の id（`--no-go`・`--conditional` のとき）
    pub unmet: Vec<String>,
    pub r#box: Option<String>,
    /// 先行調査の結果を CI の記録（by: ci）として残すときの run の URL。
    pub ci_run: Option<String>,
    /// `ci_run` の commit。
    pub commit: Option<String>,
    /// `ci_run` のテストの数（`<通過>,<失敗>`）。
    pub tests: Option<String>,
}

/// `daihon check`（v2）。人が実機で確かめた結果を記録する（`--ci-run` のときは、先行調査の結果を CI の記録として残す）。
pub fn run_check(project: &mut Project, a: &CheckArgs) -> Result<String> {
    let actor = a.actor.clone().unwrap_or_else(|| "owner".to_string());
    let spike_mode = a.go || a.no_go || a.conditional.is_some();
    if a.ci_run.is_none() && (a.commit.is_some() || a.tests.is_some()) {
        bail!("--commit・--tests は --ci-run と一緒に使います");
    }
    if let Some(run_url) = &a.ci_run {
        if !spike_mode || a.scenario != "spike" {
            bail!("--ci-run は先行調査の結果だけで使えます（`daihon check spike <spike-id> --go|--conditional <条件>|--no-go --reason <根拠> --ci-run <URL> --commit <commit> [--tests <通過>,<失敗>]`）");
        }
        if a.go && !a.unmet.is_empty() {
            bail!("--unmet は --no-go か --conditional と一緒に使います（可なのに満たせなかった合格条件は書けません）");
        }
        let summary = a.reason.clone().ok_or_else(|| anyhow!("--reason <根拠> を指定してください"))?;
        let commit = a.commit.clone().ok_or_else(|| anyhow!("--commit <commit> を指定してください"))?;
        let evidence = daihon_core::ci::ci_evidence(&summary, run_url, &commit, a.tests.as_deref()).map_err(|m| anyhow!(m))?;
        let result = if a.go {
            SpikeVerdict::Go
        } else if a.no_go {
            SpikeVerdict::NoGo
        } else {
            SpikeVerdict::Conditional
        };
        let ci_actor = daihon_core::human_log::agent_mark().or_else(|| a.actor.clone()).unwrap_or_else(|| "owner".to_string());
        project.record_spike(
            &a.check,
            SpikeResultInput {
                result,
                by: By::Ci,
                actor: Some(ci_actor),
                at: None,
                conditions: a.conditional.clone(),
                criteria: a.unmet.iter().map(|id| (id.trim().to_string(), CriterionResult::Unmet)).collect(),
                evidence: evidence.clone(),
                r#box: a.r#box.clone(),
            },
        )?;
        return Ok(format!(
            "先行調査 {} の結果を CI の記録として残しました: {}（{}）",
            a.check,
            result.label(),
            daihon_core::ci::evidence_basis_text(&evidence)
        ));
    }
    if spike_mode {
        if a.scenario != "spike" {
            bail!("先行調査の結果は `daihon check spike <spike-id> --go|--conditional <条件>|--no-go --reason <根拠> [--unmet <合格条件 id,…>]` で記録します");
        }
        if a.go && !a.unmet.is_empty() {
            bail!("--unmet は --no-go か --conditional と一緒に使います（可なのに満たせなかった合格条件は書けません）");
        }
        let result = if a.go {
            SpikeVerdict::Go
        } else if a.no_go {
            SpikeVerdict::NoGo
        } else {
            SpikeVerdict::Conditional
        };
        let summary = a.reason.clone().ok_or_else(|| anyhow!("--reason <根拠> を指定してください"))?;
        project.record_spike(
            &a.check,
            SpikeResultInput {
                result,
                by: By::Human,
                actor: Some(actor),
                at: None,
                conditions: a.conditional.clone(),
                criteria: a.unmet.iter().map(|id| (id.trim().to_string(), CriterionResult::Unmet)).collect(),
                evidence: Evidence { summary: Some(summary), device: a.device.clone(), env: Some("real".into()), ..Default::default() },
                r#box: a.r#box.clone(),
            },
        )?;
        let unmet = if a.unmet.is_empty() { String::new() } else { format!("（満たせなかった合格条件: {}）", a.unmet.join(", ")) };
        return Ok(format!("先行調査 {} の結果を記録しました: {}{unmet}", a.check, result.label()));
    }
    let state = if a.pass {
        RecordState::Passed
    } else if a.fail {
        RecordState::Failed
    } else if a.reset {
        RecordState::Pending
    } else {
        bail!("--pass / --fail / --reset のいずれかを指定してください");
    };
    if !a.unmet.is_empty() {
        bail!("--unmet は先行調査の結果（`daihon check spike <spike-id> --no-go|--conditional …`）だけで使えます");
    }
    let evidence = Evidence { summary: a.reason.clone(), device: a.device.clone(), ..Default::default() };
    if a.foundation {
        let ev = Evidence { target: Some(a.target.clone().unwrap_or_else(|| "product".into())), ..evidence };
        project.record_foundation(&a.scenario, &a.check, state, Some(actor), None, ev)?;
        return Ok(format!("土台確認を記録しました: {}/{} -> {state:?}", a.scenario, a.check));
    }
    project.record_check(
        &a.scenario,
        &a.check,
        CheckRecord { state, by: By::Human, actor: Some(actor), at: None, evidence },
    )?;
    if let Some(virtual_check) = &a.gap {
        if state != RecordState::Failed {
            bail!("--gap は --fail と一緒に使います（仮想で通ったのに実機で落ちた記録）");
        }
        let st = project.script.state.scenarios.get(&a.scenario).cloned().unwrap_or_else(|| daihon_core::state::ScenarioState::new(&a.scenario));
        let vrec = st
            .result(virtual_check)
            .filter(|r| r.state == RecordState::Passed)
            .ok_or_else(|| anyhow!("{}/{virtual_check} は通過の記録がありません", a.scenario))?
            .clone();
        let real = st.result(&a.check).cloned().ok_or_else(|| anyhow!("記録したばかりの結果が見つかりません"))?;
        let now = real.at.clone().unwrap_or_default();
        project.add_virtual_gap(
            &a.scenario,
            VirtualGap {
                at: now.clone(),
                virtual_side: GapSide {
                    check: virtual_check.clone(),
                    by: vrec.by,
                    at: vrec.at.unwrap_or_else(|| now.clone()),
                    summary: None,
                    extra: Default::default(),
                },
                real: GapSide { check: a.check.clone(), by: By::Human, at: now, summary: a.reason.clone(), extra: Default::default() },
                finding: None,
                extra: Default::default(),
            },
        )?;
    }
    let r = status_report(&project.script);
    let status = r.scenario(&a.scenario).map(|v| v.status.label()).unwrap_or("");
    Ok(format!("記録しました: {}/{} -> {state:?}（シナリオの状態: {status}）", a.scenario, a.check))
}

/// `daihon ci list` の出力（人が読む 1 件 1 行、または JSON の配列）。
pub fn render_ci_runs(runs: &[&daihon_core::ci::CiRun], as_json: bool) -> String {
    if as_json {
        let mut s = serde_json::to_string_pretty(runs).unwrap_or_else(|_| "[]".into());
        s.push('\n');
        return s;
    }
    if runs.is_empty() {
        return format!("{}はまだありません（daihon ci record で足せます）\n", daihon_core::ci::CI_LABEL);
    }
    let mut out = String::new();
    for r in runs {
        let who = r.actor.as_deref().map(|a| format!("・{a}")).unwrap_or_default();
        out.push_str(&format!("{}  {}  {}  （{}{who}・{}）\n", r.repo, r.workflow, r.basis_text(), r.by, r.at));
    }
    out
}

/// `.daihon.toml` の雛形に `script_dir` の行を足す。
pub fn with_script_dir(config_toml: &str, script_dir: &str) -> String {
    let line = format!("script_dir = \"{script_dir}\"");
    match config_toml.find("scenarios_dir") {
        Some(pos) => {
            let mut out = config_toml.to_string();
            out.insert_str(pos, &format!("{line}\n"));
            out
        }
        None => format!("{line}\n{config_toml}"),
    }
}
