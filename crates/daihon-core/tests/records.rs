//! 状態の書き込み・見せ方・差分・移行のテスト。examples を一時ディレクトリに写して使う。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use daihon_core::record::HISTORY_LIMIT;
use daihon_core::scaffold::{append_v1_steps, init_v2, migrate_v1, render_v1_scenario, NewV1Scenario};
use daihon_core::state::{CriterionResult, FindingFrom, GapSide};
use daihon_core::{
    By, CheckRecord, CheckStatus, CoreError, DiffKind, Evidence, Finding, MemSource, Mode, Outcome, Project, RecordState,
    Rehearsal, SpikeResultInput, SpikeStatus, SpikeVerdict, Status, Version, VirtualGap, diff, render_diff, status_report,
    worker_context, yakusha_context,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), &dest).unwrap();
        }
    }
}

fn temp_v2() -> (tempfile::TempDir, Project) {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&repo().join("examples/v2"), tmp.path());
    let p = Project::open(tmp.path()).unwrap();
    (tmp, p)
}

fn mem_from(root: &Path, rels: &[&str]) -> MemSource {
    let mut m = MemSource::default();
    fn walk(root: &Path, dir: &Path, m: &mut MemSource) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, m);
            } else if let Ok(t) = std::fs::read_to_string(&p) {
                m.insert(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), t);
            }
        }
    }
    for rel in rels {
        let p = root.join(rel);
        if p.is_dir() {
            walk(root, &p, &mut m);
        } else {
            m.insert(rel.to_string(), std::fs::read_to_string(p).unwrap());
        }
    }
    m
}

#[test]
fn record_check_v2_writes_json_with_history_and_rejects_bad_input() {
    let (tmp, mut p) = temp_v2();
    // by: script には script と exit_code が要る。
    let err = p.record_check("session-start", "s1-c3", CheckRecord::new(RecordState::Passed, By::Script)).unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err}");
    // manual を通せるのは human と legacy だけ。
    let err = p
        .record_check("done-notify", "s2-c2", CheckRecord::new(RecordState::Passed, By::Model).actor("claude").summary("見た"))
        .unwrap_err();
    assert!(err.to_string().contains("V2-STATE-MANUAL-PASS"), "{err}");
    // failed には summary が要る。
    assert!(p.record_check("session-start", "s1-c3", CheckRecord::new(RecordState::Failed, By::Human)).is_err());
    // 見送ったシナリオ・ないチェックは弾く。
    assert!(p.record_check("cloud-sync", "s1-c1", CheckRecord::new(RecordState::Passed, By::Human)).is_err());
    assert!(p.record_check("session-start", "nope", CheckRecord::new(RecordState::Passed, By::Human)).is_err());

    let ev = Evidence { script: Some(p.script_path("session-start", "s1-c3")), exit_code: Some(0), ..Default::default() };
    p.record_check("session-start", "s1-c3", CheckRecord::new(RecordState::Passed, By::Script).evidence(ev.clone())).unwrap();
    p.record_check("session-start", "s1-c3", CheckRecord::new(RecordState::Failed, By::Human).actor("owner").summary("並びが逆")).unwrap();

    let reread = Project::open(tmp.path()).unwrap();
    let st = &reread.script.state.scenarios["session-start"];
    let ce = &st.checks["s1-c3"];
    assert_eq!(ce.result.as_ref().unwrap().by, By::Human);
    assert_eq!(ce.history.len(), 1);
    assert_eq!(ce.history[0].evidence.exit_code, Some(0));
    // 既存の記録と、未知のキーは残る。
    assert_eq!(st.checks["s1-c1"].history.len(), 1);
    let r = status_report(&reread.script);
    assert_eq!(r.scenario("session-start").unwrap().status, Status::Failed);
    assert_eq!(p.script_path("session-start", "s1-c1"), "daihon/state/scripts/session-start/s1-c1.sh");
    assert!(reread.script_is_current("session-start", "s1-c1"));
    assert!(!reread.script_is_current("session-handoff", "s1-c1"));

    // 履歴は上限まで。
    let mut p = reread;
    for i in 0..(HISTORY_LIMIT + 3) {
        p.record_check("session-start", "s2-c1", CheckRecord::new(RecordState::Passed, By::Human).summary(format!("{i}"))).unwrap();
    }
    assert_eq!(p.script.state.scenarios["session-start"].checks["s2-c1"].history.len(), HISTORY_LIMIT);
}

#[test]
fn unknown_keys_survive_a_write() {
    let (tmp, mut p) = temp_v2();
    let path = tmp.path().join("daihon/state/scenarios/done-notify.json");
    let text = std::fs::read_to_string(&path).unwrap().replacen("\"daihon\": 2,", "\"daihon\": 2,\n  \"x-kantoku\": { \"note\": 1 },", 1);
    std::fs::write(&path, text).unwrap();
    p.reload().unwrap();
    p.mark_notified("done-notify", "passed", Some("2026-12-02T09:00:00+09:00".into())).unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("\"x-kantoku\""));
    assert!(after.contains("\"passed\": \"2026-12-02T09:00:00+09:00\""));
}

#[test]
fn human_pass_of_a_foundation_check_also_confirms_the_foundation_on_the_product() {
    let (tmp, mut p) = temp_v2();
    // 見本の done-notify の s1-c1 から、試作での土台確認の記録を外す。
    let path = tmp.path().join("daihon/state/scenarios/done-notify.json");
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["checks"].as_object_mut().unwrap().remove("s1-c1");
    std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    p.reload().unwrap();
    assert_eq!(status_report(&p.script).scenario("done-notify").unwrap().foundation_pending, vec!["s1-c1".to_string()]);

    // 落ちたと記録しても土台確認は付かない。
    p.record_check("done-notify", "s1-c1", CheckRecord::new(RecordState::Failed, By::Human).actor("owner").summary("出なかった"))
        .unwrap();
    assert!(p.script.state.scenarios["done-notify"].checks["s1-c1"].foundation.is_none());

    let mut rec = CheckRecord::new(RecordState::Passed, By::Human).actor("owner");
    rec.evidence.device = Some("macOS のノート PC".into());
    p.record_check("done-notify", "s1-c1", rec).unwrap();
    let reread = Project::open(tmp.path()).unwrap();
    let ce = &reread.script.state.scenarios["done-notify"].checks["s1-c1"];
    let f = ce.foundation.as_ref().expect("土台確認も記録される");
    assert_eq!((f.state, f.by), (RecordState::Passed, By::Human));
    assert_eq!(f.evidence.target.as_deref(), Some("product"));
    assert_eq!(f.evidence.device.as_deref(), Some("macOS のノート PC"));
    assert_eq!(ce.result.as_ref().unwrap().state, RecordState::Passed);
    assert!(status_report(&reread.script).scenario("done-notify").unwrap().foundation_pending.is_empty());
    let bad: Vec<_> = reread.report.issues.iter().filter(|i| i.path.as_deref().is_some_and(|p| p.contains("done-notify"))).collect();
    assert!(bad.is_empty(), "{bad:?}");

    // 今の定義で通った土台確認（試作で確かめたもの）は残す。
    let (_tmp2, mut p2) = temp_v2();
    p2.record_check("done-notify", "s1-c1", CheckRecord::new(RecordState::Passed, By::Human).actor("owner")).unwrap();
    let f2 = p2.script.state.scenarios["done-notify"].checks["s1-c1"].foundation.clone().unwrap();
    assert_eq!(f2.evidence.target.as_deref(), Some("prototypes/notify-permission/"));
}

#[test]
fn foundation_spike_approval_finding_rehearsal_gap() {
    let (tmp, mut p) = temp_v2();
    // 土台確認は [foundation] のチェックだけ、target が要る。
    assert!(p.record_foundation("hotkey-resume", "s1-c2", RecordState::Passed, None, None, Evidence::default()).is_err());
    assert!(p.record_foundation("hotkey-resume", "s2-c2", RecordState::Passed, None, None, Evidence::default()).is_err());
    let ev = Evidence { target: Some("prototypes/global-hotkey/".into()), ..Default::default() };
    p.record_foundation("hotkey-resume", "s2-c2", RecordState::Passed, None, None, ev).unwrap();
    let r = status_report(&p.script);
    assert!(r.scenario("hotkey-resume").unwrap().foundation_pending.is_empty());
    assert_eq!(r.scenario("hotkey-resume").unwrap().status, Status::Pending, "土台確認はチェックを通さない");

    // 先行調査。
    let mut criteria = BTreeMap::new();
    criteria.insert("p1".to_string(), CriterionResult::Met);
    criteria.insert("p3".to_string(), CriterionResult::Unmet);
    let bad = SpikeResultInput {
        result: SpikeVerdict::Go,
        by: By::Model,
        actor: Some("claude".into()),
        at: None,
        conditions: None,
        criteria: criteria.clone(),
        evidence: Evidence { summary: Some("試した".into()), ..Default::default() },
        r#box: Some("prototypes/global-hotkey/".into()),
    };
    assert!(p.record_spike("global-hotkey", bad.clone()).is_err(), "go なのに unmet");
    let ok = SpikeResultInput { result: SpikeVerdict::Conditional, conditions: Some("X11 だけ".into()), ..bad };
    p.record_spike("global-hotkey", ok).unwrap();
    let r = status_report(&p.script);
    assert_eq!(r.spikes.iter().find(|s| s.id == "global-hotkey").unwrap().status, SpikeStatus::Conditional);
    assert!(r.scenario("hotkey-resume").unwrap().blocked_by.is_empty());

    // 承認。
    p.approve_persona("two-machine-dev", "owner", None).unwrap();
    assert_eq!(
        status_report(&p.script).personas[1].approval,
        daihon_core::ApprovalStatus::Approved
    );

    // 発見（書き換えない）。
    let finding = Finding {
        daihon: 2,
        id: "f-test-1".into(),
        at: String::new(),
        from: FindingFrom::Yakusha,
        kind: "unreachable".into(),
        summary: "辿り着けない".into(),
        detail: None,
        suggestion: None,
        scenario: Some("done-notify".into()),
        check: None,
        spike: None,
        persona: Some("solo-dev".into()),
        rehearsal: None,
        extra: Default::default(),
    };
    let rel = p.add_finding(finding.clone()).unwrap();
    assert!(tmp.path().join(&rel).is_file());
    assert!(p.add_finding(finding.clone()).is_err());
    assert!(p.add_finding(Finding { id: "f-test-2".into(), kind: "boom".into(), ..finding }).is_err());
    assert_eq!(daihon_core::untriaged_findings(&p.script).len(), 2);

    // 通し稽古（ハッシュは今の中身から埋まる）。
    let rh = Rehearsal {
        id: "rh-test".into(),
        at: String::new(),
        persona: "solo-dev".into(),
        actor: Some("claude".into()),
        persona_hash: String::new(),
        purpose_hash: String::new(),
        outcome: Outcome::Reached,
        summary: "辿り着いた".into(),
        findings: vec![],
        transcript: None,
        extra: Default::default(),
    };
    assert!(p.add_rehearsal("done-notify", Rehearsal { persona: "two-machine-dev".into(), ..rh.clone() }).is_err());
    p.add_rehearsal("done-notify", rh).unwrap();
    let r = status_report(&p.script);
    let dn = r.scenario("done-notify").unwrap();
    assert!(!dn.rehearsal.as_ref().unwrap().stale);
    assert!(!dn.rehearsal_due);

    // 仮想テストの穴。
    let side = |check: &str, by| GapSide { check: check.into(), by, at: "2026-12-02T05:00:00+09:00".into(), summary: None, extra: Default::default() };
    let gap = VirtualGap { at: "2026-12-02T05:00:00+09:00".into(), virtual_side: side("s1-c2", By::Script), real: side("s1-c1", By::Human), finding: None, extra: Default::default() };
    p.add_virtual_gap("done-notify", gap.clone()).unwrap();
    assert!(p.add_virtual_gap("done-notify", VirtualGap { real: side("nope", By::Human), ..gap }).is_err());
    assert_eq!(status_report(&p.script).scenario("done-notify").unwrap().virtual_gaps, 1);

    // 書いたあとも形式チェックは通る（警告は見本の 2 件のまま）。
    let reread = Project::open(tmp.path()).unwrap();
    assert_eq!(reread.report.errors(), 0, "{:#?}", reread.report.issues);
}

#[test]
fn v1_project_uses_the_same_api_and_writes_back_into_markdown() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&repo().join("examples/scenarios"), &tmp.path().join("scenarios"));
    let mut p = Project::open(tmp.path()).unwrap();
    assert_eq!(p.version(), Version::V1);
    assert_eq!(p.report.errors(), 0, "{:#?}", p.report.issues);
    let r = status_report(&p.script);
    assert_eq!(r.scenario("rio-herdr-cross-machine").unwrap().status, Status::Failed);
    let legacy = &p.script.state.scenarios["rio-herdr-cross-machine"].checks["s2-c2"].result.as_ref().unwrap();
    assert_eq!(legacy.by, By::Legacy);
    assert_eq!(legacy.actor.as_deref(), Some("codex"));

    // v2 だけの操作は断る。
    assert!(matches!(
        p.approve_persona("x", "owner", None),
        Err(CoreError::Unsupported(_))
    ));

    let path = tmp.path().join("scenarios/01-rio-herdr-cross-machine.md");
    let before = std::fs::read_to_string(&path).unwrap();
    p.record_check("rio-herdr-cross-machine", "s2-c2", CheckRecord::new(RecordState::Passed, By::Script).evidence(Evidence {
        script: Some("x.sh".into()),
        exit_code: Some(0),
        ..Default::default()
    }))
    .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("- [x] [auto] s2-c2:"));
    assert!(!after.contains("reason: Ubuntu"));
    assert!(!after.contains("failed_check: s2-c2"));
    assert!(after.contains("last_checked_by: script"));
    // 概要は 1 文字も変わらない。
    let overview = |t: &str| t.split("## 概要").nth(1).unwrap().split("## ステップ").next().unwrap().to_string();
    assert_eq!(overview(&before), overview(&after));
    // 書き戻したあとも v1 の厳密な形式チェックが通る。
    assert!(daihon_core::model::validate_file(&path).is_ok(), "{after}");
    assert_eq!(status_report(&p.script).scenario("rio-herdr-cross-machine").unwrap().status, Status::InProgress);
}

#[test]
fn v1_lenient_reading_matches_kantoku_features() {
    let mut m = MemSource::default();
    m.insert(
        "scenarios/01-k.md",
        "---\nid: k\ntitle: Kantoku: 寛容\npriority: P0\nstatus: in_progress\nkantoku_plan_id: \"plan-9\"\ntags:\n  - kantoku-auto\n---\n\n## Summary\n寛容に読む。\n\n## ステップ\n\n### Step 1：全角\n- status: in_progress\n\n- [X] [auto] s1-c1: 大文字\n- [~] [manual] s1-c2: 飛ばし\n- [ ] s1-c3: 区分なし\n",
    );
    let p = Project::load(&m).unwrap();
    let e = p.script.scenario("k").unwrap();
    let legacy = e.legacy.as_ref().unwrap();
    assert_eq!(e.summary, "Kantoku: 寛容", "YAML として読めない front matter も行ごとに読む");
    assert_eq!(legacy.front_matter["kantoku_plan_id"], "plan-9");
    assert_eq!(e.detail.as_ref().unwrap().overview, "寛容に読む。");
    let checks: Vec<(String, Mode)> = e.checks().map(|c| (c.id.clone(), c.mode)).collect();
    assert_eq!(checks.len(), 3);
    assert_eq!(checks[2].1, Mode::Other);
    assert_eq!(legacy.markers["s1-c2"], "~");
    let view = status_report(&p.script);
    let v = view.scenario("k").unwrap();
    assert_eq!(v.steps[0].checks[0].status, CheckStatus::Passed);
    assert_eq!(v.steps[0].checks[1].status, CheckStatus::Pending);
    assert!(p.report.issues.iter().filter(|i| i.code == "V1-LENIENT").count() >= 4, "{:#?}", p.report.issues);
}

#[test]
fn contexts_for_worker_and_yakusha() {
    let (_tmp, p) = temp_v2();
    let w = worker_context(&p.script, "session-handoff").unwrap();
    let md = w.render_markdown();
    assert!(md.contains("r2: 引き継いだ記録は"));
    assert!(md.contains("失敗の理由: 実機の 2 台では"));
    assert!(md.contains("依存待ち: session-start"));

    let y = yakusha_context(&p.script, "session-start", None).unwrap();
    let ymd = y.render_markdown();
    assert_eq!(y.persona, "solo-dev");
    assert!(ymd.contains("作業セッションを作り、一覧で確かめる"));
    assert!(ymd.contains("どのセッションが新しいかも"));
    assert!(!ymd.contains("sample-cli init"), "手順を見せない");
    assert!(!ymd.contains("r1"), "要件を見せない");
    assert!(yakusha_context(&p.script, "session-start", Some("two-machine-dev")).is_err());
    assert_eq!(daihon_core::next_actionable(&p.script).as_deref(), Some("session-start"));
}

#[test]
fn list_level_diff() {
    let (tmp, _) = temp_v2();
    let old = mem_from(tmp.path(), &[".daihon.toml", "daihon"]);
    let mut new = old.clone();
    let list = new.files["daihon/scenarios.md"].clone();
    new.insert(
        "daihon/scenarios.md",
        list.replace("- `session-archive` [P3]", "- `session-archive` [P2]")
            .replace("### 知らせと呼び出し\n", "### 知らせと呼び出し\n- `quiet-hours` [P3] @solo-dev: 夜は通知を止める\n")
            .replace("  - tags: experimental\n", "  - tags: experimental\n- `cloud-sync-old` [P3] @two-machine-dev: 古い案\n")
            .replace(
                "## 見送り\n- `cloud-sync` [P2] @two-machine-dev: セッションをクラウドに同期して、どのマシンからでも開く\n  - reason: アカウントの登録と外部サービスへの送信が要り、spec.md の制約に反する。2 台のあいだは session-handoff で足りる\n",
                "## 見送り\n",
            )
            .replace("## 見送り\n", "## 見送り\n- `hotkey-resume`: 先にやめる\n  - reason: 先行調査の期限が来た\n")
            .replace("- `hotkey-resume` [P2] @solo-dev: キーボードショートカット 1 つで、直前のセッションの状態を呼び出す\n  - risk: input-device, os-permission, no-prior-art\n  - after: spike:global-hotkey\n  - tags: experimental\n", ""),
    );
    let detail = new.files["daihon/scenarios/session-start.md"].clone();
    new.insert("daihon/scenarios/session-start.md", detail.replace("- [auto] s2-c1:", "- [auto] s2-c9:"));
    let a = Project::load(&old).unwrap();
    let b = Project::load(&new).unwrap();
    let d = diff(&a.script, &b.script);
    let kinds: Vec<(DiffKind, &str)> = d.iter().map(|e| (e.kind, e.id.as_str())).collect();
    assert!(kinds.contains(&(DiffKind::Added, "quiet-hours")), "{kinds:?}");
    assert!(kinds.contains(&(DiffKind::Changed, "session-archive")), "{kinds:?}");
    assert!(kinds.contains(&(DiffKind::Declined, "hotkey-resume")), "{kinds:?}");
    assert!(kinds.contains(&(DiffKind::Removed, "cloud-sync")), "{kinds:?}");
    assert!(kinds.contains(&(DiffKind::StepsChanged, "session-start")), "{kinds:?}");
    let text = render_diff(&d);
    assert!(text.contains("+ quiet-hours [P3] @solo-dev: 夜は通知を止める"), "{text}");
    assert!(text.contains("~ session-archive: 優先度 P3 → P2"), "{text}");
    assert!(text.contains("- hotkey-resume → 見送り: 先行調査の期限が来た"), "{text}");
    assert!(text.contains("チェック追加 s2-c9、チェック削除 s2-c1"), "{text}");
    assert!(diff(&a.script, &a.script).is_empty());
}

#[test]
fn migrate_examples_scenarios_to_v2() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&repo().join("examples/scenarios"), &tmp.path().join("scenarios"));
    let v1 = Project::open(tmp.path()).unwrap();
    let src = daihon_core::FsSource::new(tmp.path());
    let plan = migrate_v1(&src, &v1.script, "daihon", "sample", "2026-12-02T09:00:00+09:00").unwrap();
    daihon_core::scaffold::write_scaffold(tmp.path(), &plan, false).unwrap();
    assert!(daihon_core::scaffold::write_scaffold(tmp.path(), &plan, false).is_err(), "上書きしない");
    let v2 = Project::open(tmp.path()).unwrap();
    assert_eq!(v2.version(), Version::V2);
    let errors: Vec<&str> = v2.report.issues.iter().filter(|i| i.is_error()).map(|i| i.code).collect();
    assert!(errors.iter().all(|c| *c == "V2-CHECK-ARROW"), "{:#?}", v2.report.issues);
    assert!(v2.report.count("V2-LAYOUT-V1-LEFTOVER") == 1);
    assert!(v2.report.count("V2-CONTENT-TODO") >= 1);
    // 状態は引き継がれ、古くなっていない。
    let r = status_report(&v2.script);
    assert_eq!(r.scenario("rio-herdr-cross-machine").unwrap().status, Status::Failed);
    assert!(r.scenario("rio-herdr-cross-machine").unwrap().stale_checks.is_empty());
    assert_eq!(
        v2.script.scenario("rio-herdr-reconnect-latency").unwrap().after,
        vec![daihon_core::Dependency::Scenario("rio-herdr-cross-machine".into())]
    );
    assert!(v2.script.scenario("rio-herdr-reconnect-latency").unwrap().tags.contains(&"togaki".to_string()));
}

#[test]
fn scaffolds_for_init_and_v1_generation() {
    let s = init_v2("docs/daihon", "my-app", Some("My App")).unwrap();
    let mut m = MemSource::default();
    m.insert(".daihon.toml", "script_dir = \"docs/daihon\"\n");
    for (k, v) in &s.files {
        m.insert(k.clone(), v.clone());
    }
    let p = Project::load(&m).unwrap();
    assert_eq!(p.report.errors(), 0, "{:#?}", p.report.issues);
    assert_eq!(p.script.title(), "My App");

    let n = NewV1Scenario {
        id: "plan-x".into(),
        title: "要望: \"引用\" を含む".into(),
        parent: Some("root".into()),
        priority: None,
        extra: vec![("kantoku_plan_id".into(), "plan-1".into())],
        tags: vec!["kantoku-auto".into()],
        overview: "> ユーザーの要望".into(),
        steps: vec![("やる".into(), vec![(Mode::Auto, "s1-c1".into(), "`x` を実行する → 0 で終わる".into())])],
    };
    let text = render_v1_scenario(&n);
    let parsed = daihon_core::model::validate_str(&text, None).expect("v1 として正しい");
    assert_eq!(parsed.front_matter.title, "要望: \"引用\" を含む");
    let empty = "---\nid: e\ntitle: e\npriority: P1\nstatus: pending\n---\n\n## 概要\ne\n";
    let appended = append_v1_steps(empty, &[("できること".into(), vec![(Mode::Manual, "s1-c1".into(), "見る".into())])]).unwrap();
    assert!(appended.starts_with(empty));
    assert!(daihon_core::model::validate_str(&appended, None).is_ok(), "{appended}");
    assert!(append_v1_steps(&appended, &[]).is_err());
}

#[test]
fn fix_queue_adds_once_lists_in_order_and_drops_when_checks_stop_failing() {
    use daihon_core::{Enqueued, fix_queue};
    let (tmp, mut p) = temp_v2();
    let script_ev = |p: &Project, check: &str, code: i64| Evidence {
        script: Some(p.script_path("session-start", check)),
        exit_code: Some(code),
        summary: (code != 0).then(|| "出力の行に demo がない".to_string()),
        ..Default::default()
    };
    // 落ちていないチェックは入れられない。
    assert!(p.enqueue_fix("session-start", &["s1-c2".into()], None).is_err());
    let ev = script_ev(&p, "s1-c2", 1);
    p.record_check("session-start", "s1-c2", CheckRecord::new(RecordState::Failed, By::Script).evidence(ev)).unwrap();
    let first = p.enqueue_fix("session-start", &["s1-c2".into()], Some("2026-12-03T10:00:00+09:00".into())).unwrap();
    assert!(matches!(first, Enqueued::Added { .. }), "{first:?}");
    // 同じシナリオは 2 度入らない（入った日時はそのまま）。
    let again = p.enqueue_fix("session-start", &["s1-c2".into()], Some("2026-12-03T11:00:00+09:00".into())).unwrap();
    assert!(matches!(&again, Enqueued::Already { at, added_checks, .. } if at == "2026-12-03T10:00:00+09:00" && added_checks.is_empty()), "{again:?}");

    let reread = Project::open(tmp.path()).unwrap();
    assert_eq!(reread.report.errors(), 0, "{:#?}", reread.report.issues);
    let q = fix_queue(&reread.script);
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].scenario, "session-start");
    assert_eq!(q[0].at, "2026-12-03T10:00:00+09:00");
    assert_eq!(q[0].checks[0].id, "s1-c2");
    assert_eq!(q[0].checks[0].reason, "出力の行に demo がない");
    let html = daihon_core::render_page(&reread.script, daihon_core::Base::Script(&reread.script), &daihon_core::PageMeta::new("HEAD", "x"));
    assert!(html.contains("修正ループの順番待ち <b>1</b> 件"));

    // 見張りで通ると、順番待ちから消える（読み手にも、ファイルからも）。
    let ev = script_ev(&p, "s1-c2", 0);
    p.record_check("session-start", "s1-c2", CheckRecord::new(RecordState::Passed, By::Script).evidence(ev)).unwrap();
    assert!(fix_queue(&p.script).is_empty());
    assert_eq!(p.prune_fix_queue().unwrap(), vec!["session-start".to_string()]);
    assert!(!tmp.path().join("daihon/state/fix-queue.json").exists());
    let reread = Project::open(tmp.path()).unwrap();
    let html = daihon_core::render_page(&reread.script, daihon_core::Base::Script(&reread.script), &daihon_core::PageMeta::new("HEAD", "x"));
    assert!(!html.contains("順番待ち"));
}

#[test]
fn record_check_keeps_records_written_by_another_writer_after_open() {
    // 見張りが台本を読み込んだあと、ほかの書き手（人の `daihon check`）が同じシナリオに記録を付けても、
    // 見張りの記録で消さない（書く前にディスクから読み直す）。
    let (tmp, mut watcher) = temp_v2();
    let mut human = Project::open(tmp.path()).unwrap();
    human
        .record_check("done-notify", "s2-c2", CheckRecord::new(RecordState::Failed, By::Human).summary("本文の文字が小さい"))
        .unwrap();
    let ev = Evidence { script: Some(watcher.script_path("done-notify", "s1-c2")), exit_code: Some(0), ..Default::default() };
    watcher.record_check("done-notify", "s1-c2", CheckRecord::new(RecordState::Passed, By::Script).evidence(ev)).unwrap();
    let fresh = Project::open(tmp.path()).unwrap();
    let st = &fresh.script.state.scenarios["done-notify"];
    let h = st.checks["s2-c2"].result.as_ref().expect("人の記録が残る");
    assert_eq!(h.by, By::Human);
    assert_eq!(h.state, RecordState::Failed);
    assert_eq!(st.checks["s1-c2"].result.as_ref().unwrap().by, By::Script);
}

/// 見本の done-notify の s1-c1 から土台確認を外し、補助行 `spike: notify-permission` を足す。
fn link_s1_c1_to_notify_permission(root: &Path, drop_foundation: bool) {
    if drop_foundation {
        let path = root.join("daihon/state/scenarios/done-notify.json");
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["checks"].as_object_mut().unwrap().remove("s1-c1");
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }
    let md = root.join("daihon/scenarios/done-notify.md");
    let text = std::fs::read_to_string(&md).unwrap();
    let text = text.replacen("  - covers: r1\n", "  - covers: r1\n  - spike: notify-permission\n", 1);
    std::fs::write(&md, text).unwrap();
}

fn page_text(root: &Path) -> String {
    let html = daihon_core::page_from_root(root, None).unwrap();
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

#[test]
fn unlinked_conditional_spike_shows_how_to_raise_it_and_the_button_records_go() {
    let (tmp, _p) = temp_v2();
    let text = page_text(tmp.path());
    assert!(text.contains("daihon check spike notify-permission --go --reason '<根拠>'"), "{text}");
    assert!(text.contains("sakka consult --spike notify-permission"));

    // 根拠が空なら断って、状態を変えない。
    let path = tmp.path().join("daihon/state/spikes/notify-permission.json");
    let before = std::fs::read_to_string(&path).unwrap();
    let mut p = Project::open(tmp.path()).unwrap();
    assert!(p.record_spike_go("notify-permission", "  ", None).is_err());
    assert_eq!(before, std::fs::read_to_string(&path).unwrap());

    let fields: Vec<(String, String)> = [("do", "spike-go"), ("spike", "notify-permission"), ("reason", "2 つの端末アプリで出た")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let action = daihon_core::RecordAction::from_form(&fields).unwrap();
    daihon_core::apply_record(tmp.path(), &action).unwrap();
    let st = Project::open(tmp.path()).unwrap().script.state.spikes["notify-permission"].clone();
    assert_eq!((st.current.result, st.current.by), (SpikeVerdict::Go, By::Human));
    assert_eq!(st.current.evidence.summary.as_deref(), Some("2 つの端末アプリで出た"));
    assert_eq!(st.history.last().unwrap().result, SpikeVerdict::Conditional);
    let after = page_text(tmp.path());
    let i = after.find("notify-permission · 条件つき可").map(|i| after[i.saturating_sub(300)..].chars().take(200).collect::<String>());
    assert!(i.is_none(), "{i:?}");
}

#[test]
fn spike_subline_links_a_manual_check_and_a_human_pass_raises_the_spike() {
    let (tmp, _p) = temp_v2();
    link_s1_c1_to_notify_permission(tmp.path(), true);
    let mut p = Project::open(tmp.path()).unwrap();
    assert_eq!(p.report.errors(), 0, "{:?}", p.report.issues);
    let def = p.script.scenario("done-notify").unwrap().check("s1-c1").unwrap().clone();
    assert_eq!(def.spikes, vec!["notify-permission".to_string()]);

    // つながった人の確認がまだのあいだは、「判断」に出さず、人の確認のカードに添える。
    let text = page_text(tmp.path());
    assert!(text.contains("この 1 回で済むもの"), "{text}");
    assert!(!text.contains("sakka consult --spike notify-permission"), "{text}");

    // 落ちたと記録しても先行調査は変えない。
    let path = tmp.path().join("daihon/state/spikes/notify-permission.json");
    let before = std::fs::read_to_string(&path).unwrap();
    p.record_check("done-notify", "s1-c1", CheckRecord::new(RecordState::Failed, By::Human).actor("owner").summary("出なかった"))
        .unwrap();
    assert_eq!(before, std::fs::read_to_string(&path).unwrap());

    p.record_check("done-notify", "s1-c1", CheckRecord::new(RecordState::Passed, By::Human).actor("owner")).unwrap();
    let st = Project::open(tmp.path()).unwrap().script.state.spikes["notify-permission"].clone();
    assert_eq!((st.current.result, st.current.by), (SpikeVerdict::Go, By::Human));
    let summary = st.current.evidence.summary.clone().unwrap();
    assert!(summary.contains("done-notify") && summary.contains("s1-c1"), "{summary}");
    assert_eq!(st.history.last().unwrap().result, SpikeVerdict::Conditional);
}

#[test]
fn spike_linked_after_the_check_passed_offers_one_go_command_with_that_record() {
    let (tmp, mut p) = temp_v2();
    p.record_check("done-notify", "s1-c1", CheckRecord::new(RecordState::Passed, By::Human).actor("owner")).unwrap();
    link_s1_c1_to_notify_permission(tmp.path(), false);
    let p = Project::open(tmp.path()).unwrap();
    assert_eq!(p.script.state.spikes["notify-permission"].current.result, SpikeVerdict::Conditional);
    let text = page_text(tmp.path());
    let reason = daihon_core::derive::linked_go_reason("done-notify", "s1-c1");
    let cmd = daihon_core::derive::spike_go_command("notify-permission", &reason);
    assert_eq!(text.matches(&cmd).count(), 1, "{text}");
    assert!(!text.contains("sakka consult --spike notify-permission"));
}

#[test]
fn spike_subline_errors_on_auto_checks_and_unknown_spikes_and_is_not_hashed() {
    let (tmp, p) = temp_v2();
    let hash = p.script.scenario("done-notify").unwrap().check("s1-c1").unwrap().def_hash.clone();
    link_s1_c1_to_notify_permission(tmp.path(), false);
    let md = tmp.path().join("daihon/scenarios/done-notify.md");
    let text = std::fs::read_to_string(&md).unwrap();
    let text = text
        .replacen("`demo が終わりました` が 1 行増える\n  - covers: r1\n", "`demo が終わりました` が 1 行増える\n  - covers: r1\n  - spike: notify-permission\n", 1)
        .replacen("読める大きさで出ている\n  - covers: r1\n", "読める大きさで出ている\n  - covers: r1\n  - spike: no-such-spike\n", 1);
    std::fs::write(&md, text).unwrap();
    let p = Project::open(tmp.path()).unwrap();
    assert_eq!(p.script.scenario("done-notify").unwrap().check("s1-c1").unwrap().def_hash, hash);
    let spike_errors: Vec<_> = p.report.issues.iter().filter(|i| i.code == "V2-CHECK-SPIKE").collect();
    assert_eq!(spike_errors.len(), 2, "{spike_errors:?}");
    assert!(spike_errors.iter().any(|i| i.message.contains("s1-c2") && i.message.contains("自動")));
    assert!(spike_errors.iter().any(|i| i.message.contains("s2-c2") && i.message.contains("no-such-spike")));
}

#[test]
fn fix_queue_build_entries_stay_until_built_and_old_files_read_as_failing() {
    use daihon_core::{Enqueued, FixReason, fix_queue};
    let (tmp, mut p) = temp_v2();
    let qpath = tmp.path().join("daihon/state/fix-queue.json");

    // 作るの項目は、落ちたチェックが無くても入り、数えられる。
    let first = p.enqueue_build("session-start", Some("2026-12-06T10:00:00+09:00".into())).unwrap();
    assert!(matches!(first, Enqueued::Added { .. }), "{first:?}");
    let again = p.enqueue_build("session-start", Some("2026-12-06T11:00:00+09:00".into())).unwrap();
    assert!(matches!(&again, Enqueued::Already { at, .. } if at == "2026-12-06T10:00:00+09:00"), "{again:?}");
    let text = std::fs::read_to_string(&qpath).unwrap();
    assert!(text.contains("\"reason\": \"build\""), "{text}");

    let reread = Project::open(tmp.path()).unwrap();
    assert_eq!(reread.report.errors(), 0, "{:#?}", reread.report.issues);
    let q = fix_queue(&reread.script);
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].reason, FixReason::Build);
    assert!(q[0].checks.is_empty());
    let html = daihon_core::render_page(&reread.script, daihon_core::Base::Script(&reread.script), &daihon_core::PageMeta::new("HEAD", "x"));
    assert!(html.contains("修正ループの順番待ち <b>1</b> 件"));

    // 見張りのあとの片づけでも消えない。
    assert!(p.prune_fix_queue().unwrap().is_empty());
    assert!(qpath.exists());

    // 外す口で外せる。入っていなければエラー。
    p.dequeue_fix("session-start").unwrap();
    assert!(!qpath.exists());
    assert!(p.dequeue_fix("session-start").is_err());

    // 作り終わったシナリオ・見送ったシナリオは入らない。作り終わると外れる。
    assert!(p.enqueue_build("done-notify", None).is_err());
    assert!(p.enqueue_build("cloud-sync", None).is_err());
    std::fs::write(
        &qpath,
        r#"{"daihon":2,"entries":[{"scenario":"done-notify","checks":[],"at":"2026-12-06T10:00:00+09:00","reason":"build"},{"scenario":"session-handoff","checks":["s2-c1"],"at":"2026-12-06T10:00:00+09:00"}]}"#,
    )
    .unwrap();
    let mut p = Project::open(tmp.path()).unwrap();
    assert_eq!(p.report.errors(), 0, "{:#?}", p.report.issues);
    let q = fix_queue(&p.script);
    // reason の無い項目は failing として読む。
    assert!(q.iter().all(|e| e.scenario != "done-notify"), "{q:?}");
    if let Some(h) = q.iter().find(|e| e.scenario == "session-handoff") {
        assert_eq!(h.reason, FixReason::Failing);
    }
    assert!(p.prune_fix_queue().unwrap().contains(&"done-notify".to_string()));
    if qpath.exists() {
        let text = std::fs::read_to_string(&qpath).unwrap();
        assert!(!text.contains("reason"), "{text}");
    }
}
