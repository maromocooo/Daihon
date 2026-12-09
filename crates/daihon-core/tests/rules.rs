//! 形式チェックの規則ごとのテスト（仕様 20 章）。小さな正しい台本を 1 か所ずつ壊して、指摘のコードを確かめる。

use std::collections::BTreeMap;

use daihon_core::{MemSource, Project, RULES, SPEC_MARKDOWN, Severity};

const SPEC: &str = "---\ndaihon: 2\nproject: demo\n---\n\n## 目的\n見本。\n";
const PERSONA: &str = "---\nid: p\nname: 人\n---\n\n## 人物像\nだれか。\n\n## 目的\nなにか。\n\n## 前提知識\n- 少し\n";
const LIST: &str = "# 一覧\n\n## シナリオ\n\n### 基本\n- `a` [P0] @p: A をする\n- `b` [P1] @p: B をする\n  - risk: os-permission\n  - after: spike:s, a\n\n## 見送り\n- `z`: Z をする\n  - reason: 要らない\n";
const DETAIL_A: &str = "---\nid: a\n---\n\n## 概要\nA の目的。\n\n## 要件\n- r1: A ができる\n\n## ステップ\n\n### Step 1: やる\n- [auto] c1: `a run` を実行する → `ok` と出る\n  - covers: r1\n";
const SPIKE: &str = "---\nid: s\ndeadline: 2099-12-31\n---\n\n## 問い\n権限を取れるか？\n\n## 合格条件\n- p1: 試す → 取れる\n";

fn base() -> BTreeMap<String, String> {
    [
        ("daihon/spec.md", SPEC),
        ("daihon/personas/p.md", PERSONA),
        ("daihon/scenarios.md", LIST),
        ("daihon/scenarios/a.md", DETAIL_A),
        ("daihon/spikes/s.md", SPIKE),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn load(files: BTreeMap<String, String>) -> Project {
    Project::load(&MemSource::new(files)).expect("台本として読める")
}

fn codes_with(edits: &[(&str, Option<&str>)]) -> Vec<&'static str> {
    let mut files = base();
    for (k, v) in edits {
        match v {
            Some(v) => files.insert(k.to_string(), v.to_string()),
            None => files.remove(*k),
        };
    }
    let p = load(files);
    p.report.issues.iter().map(|i| i.code).collect()
}

fn replace(file: &str, from: &str, to: &str) -> String {
    let content = base()[file].clone();
    assert!(content.contains(from), "{file} に {from} がない");
    content.replace(from, to)
}

fn assert_code(edits: &[(&str, Option<&str>)], code: &str) {
    let codes = codes_with(edits);
    assert!(codes.contains(&code), "{code} が出るべき: {codes:?}");
}

#[test]
fn base_fixture_is_clean() {
    let p = load(base());
    assert!(p.report.issues.is_empty(), "{:#?}", p.report.issues);
}

#[test]
fn every_rule_is_documented_in_the_spec() {
    for r in RULES {
        assert!(SPEC_MARKDOWN.contains(&format!("`{}`", r.code)), "{} が仕様の 20 章にない", r.code);
    }
}

#[test]
fn layout_and_spec_errors() {
    assert_code(&[("daihon/spec.md", Some(&replace("daihon/spec.md", "daihon: 2", "daihon: 3")))], "V2-LAYOUT-VERSION");
    assert_code(&[("daihon/scenarios.md", None)], "V2-LAYOUT-MISSING");
    assert_code(&[("daihon/spec.md", Some(&replace("daihon/spec.md", "project: demo", "project: Demo_X")))], "V2-SPEC-FM");
    assert_code(&[("daihon/spec.md", Some(&replace("daihon/spec.md", "## 目的\n見本。", "## 背景\n見本。")))], "V2-SPEC-PURPOSE");
}

#[test]
fn persona_errors() {
    assert_code(&[("daihon/personas/p.md", Some(&replace("daihon/personas/p.md", "id: p", "id: q")))], "V2-PERSONA-FM");
    assert_code(&[("daihon/personas/p.md", Some(&replace("daihon/personas/p.md", "## 前提知識\n- 少し\n", "")))], "V2-PERSONA-SECTION");
}

#[test]
fn list_errors() {
    let l = "daihon/scenarios.md";
    assert_code(&[(l, Some(&replace(l, "## 見送り", "## その他\n\n## 見送り")))], "V2-LIST-SYNTAX");
    assert_code(&[(l, Some(&replace(l, "- `a` [P0] @p: A をする", "- a [P0] @p: A をする")))], "V2-LIST-ROW");
    assert_code(&[(l, Some(&replace(l, "  - after: spike:s, a", "  - after: spike:s, a\n  - owner: me")))], "V2-LIST-SUBLINE");
    assert_code(&[(l, Some(&replace(l, "- `b` [P1]", "- `a` [P1]")))], "V2-LIST-DUP-ID");
    assert_code(&[(l, Some(&replace(l, "- `b` [P1] @p", "- `s` [P1] @p")))], "V2-LIST-DUP-ID");
    assert_code(&[(l, Some(&replace(l, "@p: A", "@ghost: A")))], "V2-LIST-PERSONA");
    assert_code(&[(l, Some(&replace(l, "- `a` [P0] @p: A", "- `a` [P0]: A")))], "V2-LIST-PERSONA");
    assert_code(&[(l, Some(&replace(l, "  - reason: 要らない\n", "")))], "V2-LIST-REASON");
    assert_code(&[(l, Some(&replace(l, "risk: os-permission", "risk: lasers")))], "V2-LIST-RISK");
    assert_code(&[(l, Some(&replace(l, "after: spike:s, a", "after: spike:s, nope")))], "V2-LIST-AFTER");
    assert_code(&[(l, Some(&replace(l, "after: spike:s, a", "after: spike:s, b")))], "V2-LIST-AFTER");
    assert_code(&[(l, Some(&replace(l, "- `a` [P0] @p: A をする", "- `a` [P0] @p: A をする\n  - after: b")))], "V2-LIST-AFTER");
}

#[test]
fn detail_and_check_errors() {
    let d = "daihon/scenarios/a.md";
    assert_code(&[("daihon/scenarios/zz.md", Some(&DETAIL_A.replace("id: a", "id: zz")))], "V2-DETAIL-ORPHAN");
    assert_code(&[(d, Some(&replace(d, "id: a\n", "id: a\nstatus: pending\n")))], "V2-DETAIL-FM");
    assert_code(&[(d, Some(&replace(d, "id: a\n", "id: other\n")))], "V2-DETAIL-FM");
    assert_code(&[(d, Some(&replace(d, "## 概要\nA の目的。\n\n", "")))], "V2-DETAIL-SECTION");
    assert_code(&[(d, Some(&replace(d, "- r1: A ができる", "- r1: A ができる\n要件ではない行")))], "V2-DETAIL-REQ");
    assert_code(&[(d, Some(&replace(d, "### Step 1: やる\n", "### Step 1: やる\n- status: pending\n")))], "V2-DETAIL-STEP");
    assert_code(&[(d, Some(&replace(d, "### Step 1: やる", "### Step 2: やる")))], "V2-DETAIL-STEP");
    assert_code(&[(d, Some(&replace(d, "  - covers: r1", "  - covers: r1\n  - reason: だめ")))], "V2-DETAIL-STEP");
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [ ] [auto] c1:")))], "V2-CHECK-SYNTAX");
    assert_code(&[(d, Some(&replace(d, "`ok` と出る", "`ok と出る")))], "V2-CHECK-SYNTAX");
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [auto] r1:")))], "V2-CHECK-DUP-ID");
    assert_code(&[(d, Some(&replace(d, " → `ok` と出る", "して `ok` と出る")))], "V2-CHECK-ARROW");
    assert_code(&[(d, Some(&replace(d, " → `ok` と出る", " → `ok` → 終わる")))], "V2-CHECK-ARROW");
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [auto] [foundation] c1:")))], "V2-CHECK-MODE");
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [manual:smell] c1:")))], "V2-CHECK-MODE");
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [auto:visual] c1:")))], "V2-CHECK-MODE");
    assert_code(&[(d, Some(&replace(d, "covers: r1", "covers: r9")))], "V2-CHECK-COVERS");
}

#[test]
fn spike_and_triage_errors() {
    let s = "daihon/spikes/s.md";
    assert_code(&[(s, Some(&replace(s, "deadline: 2099-12-31\n", "")))], "V2-SPIKE-FM");
    assert_code(&[(s, Some(&replace(s, "権限を取れるか？", "権限を取れるか？\nもう 1 行")))], "V2-SPIKE-SECTION");
    assert_code(&[(s, Some(&replace(s, "- p1: 試す → 取れる\n", "")))], "V2-SPIKE-SECTION");
    assert_code(&[("daihon/triage.md", Some("- 仕分けではない\n"))], "V2-TRIAGE-ROW");
    assert_code(&[("daihon/triage.md", Some("- `f-1` [applied]: 足した\n"))], "V2-TRIAGE-REF");
    assert_code(&[("daihon/triage.md", Some("- `f-1` [applied] ghost: 足した\n"))], "V2-TRIAGE-REF");
}

const STATE_A: &str = r#"{
  "daihon": 2,
  "scenario": "a",
  "checks": {
    "c1": {
      "result": { "state": "passed", "by": "script", "at": "2026-12-02T01:00:00+09:00", "def_hash": "sha256:00", "evidence": { "script": "x.sh", "exit_code": 0 } }
    }
  }
}"#;

#[test]
fn state_errors() {
    let st = "daihon/state/scenarios/a.json";
    assert_code(&[(st, Some("{ not json"))], "V2-STATE-JSON");
    assert_code(&[(st, Some(&STATE_A.replace("\"daihon\": 2", "\"daihon\": 1")))], "V2-STATE-JSON");
    assert_code(&[(st, Some(&STATE_A.replace(", \"exit_code\": 0", "")))], "V2-STATE-RECORD");
    assert_code(&[(st, Some(&STATE_A.replace("\"state\": \"passed\"", "\"state\": \"failed\"")))], "V2-STATE-RECORD");
    assert_code(&[(st, Some(&STATE_A.replace("\"by\": \"script\"", "\"by\": \"robot\"")))], "V2-STATE-JSON");
    let manual = replace("daihon/scenarios/a.md", "- [auto] c1:", "- [manual:visual] c1:");
    assert_code(&[("daihon/scenarios/a.md", Some(&manual)), (st, Some(STATE_A))], "V2-STATE-MANUAL-PASS");
    let foundation = STATE_A.replace(
        "\"result\":",
        "\"foundation\": { \"state\": \"passed\", \"by\": \"human\", \"at\": \"2026-12-02T01:00:00+09:00\", \"def_hash\": \"sha256:00\", \"evidence\": { \"target\": \"product\" } },\n      \"result\":",
    );
    assert_code(&[(st, Some(&foundation))], "V2-STATE-FOUNDATION");
    let spike = r#"{ "daihon": 2, "spike": "s", "result": "conditional", "by": "model", "actor": "m", "at": "2026-12-02T01:00:00+09:00", "def_hash": "sha256:00", "evidence": { "summary": "試した" } }"#;
    assert_code(&[("daihon/state/spikes/s.json", Some(spike))], "V2-STATE-SPIKE");
    let nogo = spike.replace("\"conditional\"", "\"no_go\"");
    assert_code(&[("daihon/state/spikes/s.json", Some(&nogo))], "V2-STATE-SPIKE-NOUNMET");
    let approvals = r#"{ "daihon": 2, "personas": { "p": { "hash": "md5:1", "at": "2026-12-02T01:00:00+09:00", "by": "owner" } } }"#;
    assert_code(&[("daihon/state/approvals.json", Some(approvals))], "V2-STATE-APPROVAL");
    let finding = r#"{ "daihon": 2, "id": "f-1", "at": "2026-12-02T01:00:00+09:00", "from": "yakusha", "kind": "boom", "summary": "s" }"#;
    assert_code(&[("daihon/state/findings/f-1.json", Some(finding))], "V2-STATE-FINDING");
    assert_code(&[("daihon/state/findings/f-1.json", Some(&finding.replace("\"from\": \"yakusha\"", "\"from\": \"alien\"")))], "V2-STATE-FINDING");
}

#[test]
fn warnings() {
    let d = "daihon/scenarios/a.md";
    let l = "daihon/scenarios.md";
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [manual] c1:")))], "V2-CHECK-MANUAL-REASON");
    assert_code(&[(d, Some(&replace(d, "`ok` と出る", "自動テストで確認できる")))], "V2-CHECK-TESTONLY");
    assert_code(&[(d, Some(&replace(d, "  - covers: r1\n", "")))], "V2-REQ-UNCOVERED");
    assert_code(&[(d, Some(&replace(d, "A の目的。", "`a run` を打つ。")))], "V2-DETAIL-OVERVIEW-CODE");
    assert_code(&[(d, Some(&replace(d, "- [auto] c1:", "- [manual:physical-input] c1:")))], "V2-RISK-IMPLIED");
    assert_code(&[(d, Some(&replace(d, "id: a\n", "id: a\nhosts:\n  - one\n  - two\n")))], "V2-RISK-IMPLIED");
    assert_code(&[(l, Some(&replace(l, "after: spike:s, a", "after: a")))], "V2-LIST-RISK-NOSPIKE");
    assert_code(&[(l, Some(&replace(l, "after: spike:s, a", "after: a")))], "V2-SPIKE-UNUSED");
    assert_code(&[("daihon/personas/q.md", Some(&PERSONA.replace("id: p", "id: q")))], "V2-PERSONA-UNUSED");
    assert_code(&[("daihon/spikes/s.md", Some(&replace("daihon/spikes/s.md", "権限を取れるか？", "権限を取る")))], "V2-SPIKE-QUESTION");
    assert_code(&[(l, Some(&replace(l, "A をする", &"あ".repeat(81))))], "V2-LIST-LONG");
    assert_code(&[(l, Some(&replace(l, "after: spike:s, a", "after: spike:s, z")))], "V2-LIST-AFTER-DECLINED");
    assert_code(&[(l, Some("## シナリオ\n\n## 見送り\n- `z`: Z\n  - reason: r\n"))], "V2-LIST-EMPTY");
    assert_code(&[("daihon/state/scenarios/ghost.json", Some(r#"{ "daihon": 2, "scenario": "ghost" }"#))], "V2-STATE-ORPHAN");
    assert_code(&[("daihon/state/scenarios/a.json", Some(STATE_A))], "V2-STATE-SCRIPT");
    assert_code(&[("daihon/spec.md", Some(&replace("daihon/spec.md", "見本。", "TODO(sakka): 書く")))], "V2-CONTENT-TODO");
    assert_code(&[("daihon/notes.txt", Some("x"))], "V2-LAYOUT-UNKNOWN");
    assert_code(&[("scenarios/01-old.md", Some("---\nid: old\n---\n"))], "V2-LAYOUT-V1-LEFTOVER");
    assert_code(&[("daihon/triage.md", Some("- `f-9` [declined]: 対象外\n"))], "V2-TRIAGE-UNKNOWN");
    for r in RULES.iter().filter(|r| r.severity == Severity::Warning) {
        assert!(r.code.starts_with("V2-") || r.code == "V1-LENIENT");
    }
}

#[test]
fn v1_rules() {
    let mut files = BTreeMap::new();
    files.insert(
        "scenarios/01-x.md".to_string(),
        "---\nid: x\ntitle: x\npriority: P0\nstatus: passed\n---\n\n## 概要\nx\n\n## ステップ\n\n### Step 1: a\n- status: pending\n\n- [-] [auto] s1-c1: ok\n".to_string(),
    );
    let p = load(files);
    let codes: Vec<&str> = p.report.issues.iter().map(|i| i.code).collect();
    assert!(codes.contains(&"V1-LENIENT"), "{codes:?}");
    assert!(codes.contains(&"V1-FORMAT"), "{codes:?}");
}

/// 補助行 `title:`・`steps:`・`ok:`（15.6）と、定義ハッシュ（11.7）・形式チェック（20 章）。
#[test]
fn check_title_steps_ok_sublines() {
    let manual = "- [auto] c1: `a run` を実行する → `ok` と出る\n  - covers: r1\n- [manual:visual] c2: 画面を見る → 字が読める\n  - covers: r1\n";
    let with = |extra: &str| -> Project {
        let detail = DETAIL_A.replace("- [auto] c1: `a run` を実行する → `ok` と出る\n  - covers: r1\n", &format!("{manual}{extra}"));
        let mut files = base();
        files.insert("daihon/scenarios/a.md".into(), detail);
        load(files)
    };
    let hash = |p: &Project, id: &str| p.script.scenario("a").unwrap().check(id).unwrap().def_hash.clone();
    let codes = |p: &Project| p.report.issues.iter().map(|i| i.code).collect::<Vec<_>>();

    // 見出しの無い人の確認は警告
    let plain = with("");
    assert_eq!(codes(&plain), vec!["V2-CHECK-TITLE"]);
    assert!(plain.report.issues[0].message.contains("c2"));
    // 見出しを足しても、どちらのハッシュも変わらない
    let titled = with("  - title: 字が読める大きさで出る\n");
    assert!(codes(&titled).is_empty(), "{:?}", titled.report.issues);
    assert_eq!(hash(&titled, "c2"), hash(&plain, "c2"));
    assert_eq!(titled.script.scenario("a").unwrap().check("c2").unwrap().title.as_deref(), Some("字が読める大きさで出る"));
    // 人の確認の steps・ok はハッシュに入る（自動の確認のハッシュは変わらない）
    let steps = with("  - title: 字が読める\n  - steps: 開く, 見る\n  - ok: 読める\n");
    assert!(codes(&steps).is_empty(), "{:?}", steps.report.issues);
    let c2 = steps.script.scenario("a").unwrap().check("c2").unwrap().clone();
    assert_eq!(c2.steps, vec!["開く".to_string(), "見る".to_string()]);
    assert_eq!(c2.ok.as_deref(), Some("読める"));
    assert_ne!(hash(&steps, "c2"), hash(&plain, "c2"));
    assert_eq!(hash(&steps, "c1"), hash(&plain, "c1"));
    // steps が 4 手はエラー
    assert!(codes(&with("  - title: t\n  - steps: a, b, c, d\n")).contains(&"V2-CHECK-STEPS"));
    // 自動の確認に steps・ok を書くとエラー（見出しは書ける）
    let auto = DETAIL_A.replace("  - covers: r1\n", "  - covers: r1\n  - title: 動く\n  - steps: 打つ\n  - ok: 出る\n");
    let mut files = base();
    files.insert("daihon/scenarios/a.md".into(), auto);
    let p = load(files);
    let errs: Vec<&daihon_core::Issue> = p.report.issues.iter().filter(|i| i.severity == Severity::Error).collect();
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert!(errs.iter().all(|i| i.code == "V2-CHECK-STEPS" && i.message.contains("c1")));
    assert!(errs[0].message.contains("steps") && errs[1].message.contains("ok"));
}
