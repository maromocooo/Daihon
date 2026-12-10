//! v2 の台本ディレクトリの読み込み（仕様 12〜18 章）。ファイルの中で完結する形式の指摘もここで出す。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::Value;

use crate::common::{
    ArrowError, check_def_hash, check_def_hash_with, is_date, is_kebab_id, is_local_id, join_rel, persona_hash, spike_def_hash, split_arrow,
    strip_code_spans,
};
use crate::config::CoreConfig;
use crate::issue::Issue;
use crate::md::{dedent, fm_str, fm_str_list, parse_subline, sections, split_doc, split_list};
use crate::script::{
    ChangeNote, Check, Dependency, Detail, Disposition, Mode, Persona, Priority, Requirement, ScenarioEntry, Script, Spec, Spike,
    Step, TriageEntry, Version,
};
use crate::source::ScriptSource;
use crate::state::{Approvals, Finding, ScenarioState, SpikeState, State};

/// リスクフラグ（14.4）。
pub const RISK_FLAGS: &[&str] = &[
    "os-permission",
    "input-device",
    "real-device",
    "multi-machine",
    "third-party-app",
    "numeric-target",
    "no-prior-art",
];

/// 人が要る理由（15.6）。
/// 人の確認の補助行 `steps:` に書けるすることの数の上限（15.6）。
pub const MAX_CHECK_STEPS: usize = 3;

pub const HUMAN_REASONS: &[&str] = &["physical-input", "os-dialog", "feel", "visual"];

/// ペルソナの必須の見出し（13 章）。
pub const PERSONA_REQUIRED_SECTIONS: &[&str] = &["人物像", "目的", "前提知識"];

/// 詳細ファイルの front matter に書いてはいけないキー（15.2）。
pub const FORBIDDEN_DETAIL_KEYS: &[&str] = &[
    "title",
    "priority",
    "status",
    "last_checked_at",
    "last_checked_by",
    "notified_pass_at",
    "kind",
    "parent",
    "attach_step",
];

pub(crate) fn is_known_or_custom(value: &str, known: &[&str]) -> bool {
    known.contains(&value) || (value.starts_with("x-") && value.len() > 2)
}

/// 再実行用スクリプトの見出し行。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptHeader {
    pub check_ref: Option<String>,
    pub def_hash: Option<String>,
    pub executable: bool,
}

pub(crate) struct LoadedV2 {
    pub script: Script,
    pub issues: Vec<Issue>,
}

fn md_files(src: &dyn ScriptSource, dir: &str) -> Vec<(String, String)> {
    src.list(dir)
        .into_iter()
        .filter(|n| n.ends_with(".md") && n != "README.md" && !n.starts_with('.'))
        .map(|n| {
            let stem = n.trim_end_matches(".md").to_string();
            (join_rel(dir, &n), stem)
        })
        .filter(|(rel, _)| src.is_file(rel))
        .collect()
}

fn collect_files(src: &dyn ScriptSource, dir: &str, out: &mut BTreeSet<String>) {
    for name in src.list(dir) {
        if name.starts_with('.') {
            continue;
        }
        let rel = join_rel(dir, &name);
        if src.is_dir(&rel) {
            collect_files(src, &rel, out);
        } else {
            out.insert(rel);
        }
    }
}

pub(crate) fn load(src: &dyn ScriptSource, dir: &str, cfg: &CoreConfig) -> LoadedV2 {
    let mut issues = Vec::new();
    let mut files = BTreeSet::new();
    collect_files(src, dir, &mut files);

    let spec = parse_spec(src, dir, &mut issues);
    let personas = parse_personas(src, dir, &mut issues);
    let mut scenarios = parse_list(src, dir, &mut issues);

    for (rel, stem) in md_files(src, &join_rel(dir, "scenarios")) {
        let Some(text) = src.read(&rel) else { continue };
        let Some((id, detail)) = parse_detail(&text, &rel, &stem, &mut issues) else { continue };
        match scenarios.iter_mut().find(|s| s.id == id) {
            Some(entry) if entry.detail.is_none() => entry.detail = Some(detail),
            Some(_) => {}
            None => issues.push(Issue::new(
                "V2-DETAIL-ORPHAN",
                Some(&rel),
                None,
                format!("一覧（scenarios.md）にない id `{id}` の詳細ファイルです"),
            )),
        }
    }

    let spikes = md_files(src, &join_rel(dir, "spikes"))
        .into_iter()
        .filter_map(|(rel, stem)| src.read(&rel).map(|t| parse_spike(&t, &rel, &stem, &mut issues)))
        .collect();
    let triage = parse_triage(src, dir, &mut issues);
    let (state, scripts) = load_state(src, dir, &mut issues);

    check_unknown_files(&files, dir, &mut issues);
    check_todo(src, &files, dir, &mut issues);
    if cfg.scenarios_dir != dir {
        let leftovers = md_files(src, &cfg.scenarios_dir);
        if !leftovers.is_empty() {
            issues.push(Issue::new(
                "V2-LAYOUT-V1-LEFTOVER",
                Some(&cfg.scenarios_dir),
                None,
                format!(
                    "v2 の台本があるのに、v1 の置き場所に .md が {} 件残っています（v1 側は読みません。移行を確かめたら消してください）",
                    leftovers.len()
                ),
            ));
        }
    }

    LoadedV2 {
        script: Script {
            version: Version::V2,
            dir: dir.to_string(),
            spec,
            personas,
            scenarios,
            spikes,
            triage,
            state,
            files,
            scripts,
            originals_now: None,
        },
        issues,
    }
}

// ---------------------------------------------------------------------------
// spec.md

fn parse_spec(src: &dyn ScriptSource, dir: &str, issues: &mut Vec<Issue>) -> Option<Spec> {
    let rel = join_rel(dir, "spec.md");
    let text = src.read(&rel)?;
    let doc = split_doc(&text);
    let p = Some(rel.as_str());
    let empty = serde_json::Map::new();
    let fm = match (&doc.front_matter, doc.has_front_matter) {
        (Some(fm), _) => fm,
        (None, true) => {
            issues.push(Issue::new(
                "V2-LAYOUT-VERSION",
                p,
                Some(1),
                format!("front matter を読めません: {}", doc.yaml_error.clone().unwrap_or_default()),
            ));
            &empty
        }
        (None, false) => {
            issues.push(Issue::new("V2-LAYOUT-VERSION", p, Some(1), "front matter（daihon: 2）がありません"));
            &empty
        }
    };
    let daihon = fm.get("daihon").and_then(Value::as_i64);
    match (fm.get("daihon"), daihon) {
        (_, Some(2)) => {}
        (_, Some(n)) if n > 2 => issues.push(Issue::new(
            "V2-LAYOUT-VERSION",
            p,
            Some(2),
            format!("daihon: {n} はこの版の daihon-core では読めません（2 まで）"),
        )),
        (None, _) if doc.front_matter.is_some() => {
            issues.push(Issue::new("V2-LAYOUT-VERSION", p, Some(2), "front matter に `daihon: 2` がありません"))
        }
        (Some(_), _) => issues.push(Issue::new("V2-LAYOUT-VERSION", p, Some(2), "`daihon` は整数 2 である必要があります")),
        _ => {}
    }
    let project = fm_str(fm, "project").unwrap_or_default();
    if doc.front_matter.is_some() && !is_kebab_id(&project) {
        issues.push(Issue::new(
            "V2-SPEC-FM",
            p,
            Some(2),
            format!("`project` は kebab-case の id である必要があります（実際: `{project}`）"),
        ));
    }
    let title = match fm.get("title") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(_) => {
            issues.push(Issue::new("V2-SPEC-FM", p, Some(2), "`title` は非空の文字列である必要があります"));
            None
        }
    };
    let (_, secs) = sections(&doc.body);
    let purpose = secs.iter().find(|s| s.title == "目的").map(|s| s.text()).unwrap_or_default();
    if purpose.is_empty() {
        issues.push(Issue::new("V2-SPEC-PURPOSE", p, None, "`## 目的` がない、または空です"));
    }
    let body = doc.body.iter().map(|(_, l)| *l).collect::<Vec<_>>().join("\n");
    Some(Spec { path: rel, daihon, project, title, purpose, body })
}

// ---------------------------------------------------------------------------
// personas/

fn parse_personas(src: &dyn ScriptSource, dir: &str, issues: &mut Vec<Issue>) -> Vec<Persona> {
    let mut out = Vec::new();
    for (rel, stem) in md_files(src, &join_rel(dir, "personas")) {
        let Some(text) = src.read(&rel) else { continue };
        let doc = split_doc(&text);
        let p = Some(rel.as_str());
        let fm = doc.front_matter.clone().unwrap_or_default();
        if doc.front_matter.is_none() {
            issues.push(Issue::new("V2-PERSONA-FM", p, Some(1), "front matter（id・name）がありません"));
        }
        let id = fm_str(&fm, "id").unwrap_or_default();
        if id != stem || !is_kebab_id(&id) {
            issues.push(Issue::new(
                "V2-PERSONA-FM",
                p,
                Some(2),
                format!("`id` は kebab-case で、ファイル名と同じ `{stem}` である必要があります（実際: `{id}`）"),
            ));
        }
        let name = fm_str(&fm, "name").unwrap_or_default();
        if name.trim().is_empty() {
            issues.push(Issue::new("V2-PERSONA-FM", p, Some(2), "`name`（表示名）がありません"));
        }
        let (_, secs) = sections(&doc.body);
        let mut map = BTreeMap::new();
        for s in &secs {
            map.entry(s.title.clone()).or_insert_with(|| s.text());
        }
        for req in PERSONA_REQUIRED_SECTIONS {
            if map.get(*req).is_none_or(|t| t.is_empty()) {
                issues.push(Issue::new("V2-PERSONA-SECTION", p, None, format!("`## {req}` がない、または空です")));
            }
        }
        out.push(Persona {
            id: if id.is_empty() { stem } else { id },
            name,
            path: rel,
            hash: persona_hash(&text),
            raw: text,
            sections: map,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// scenarios.md

struct Row {
    id: String,
    priority: Option<Priority>,
    personas: Vec<String>,
    summary: String,
}

fn parse_row(line: &str) -> Result<Row, String> {
    let rest = line
        .strip_prefix("- `")
        .ok_or_else(|| "行は ``- `<scenario-id>` [<優先度>] @<ペルソナ>: <説明>`` の形で書いてください".to_string())?;
    let (id, mut rest) = rest.split_once('`').ok_or_else(|| "id を閉じる `` ` `` がありません".to_string())?;
    if !is_kebab_id(id) {
        return Err(format!("シナリオの id `{id}` は kebab-case で書いてください"));
    }
    let mut priority = None;
    if let Some(r) = rest.strip_prefix(" [") {
        let (p, r2) = r.split_once(']').ok_or_else(|| "優先度を閉じる `]` がありません".to_string())?;
        priority = Some(p.parse::<Priority>().map_err(|_| format!("優先度 `[{p}]` は P0〜P3 で書いてください"))?);
        rest = r2;
    }
    let mut personas = Vec::new();
    while let Some(r) = rest.strip_prefix(" @") {
        let end = r.find([' ', ':']).unwrap_or(r.len());
        let pid = &r[..end];
        if !is_kebab_id(pid) {
            return Err(format!("ペルソナ `@{pid}` は kebab-case の id で書いてください"));
        }
        personas.push(pid.to_string());
        rest = &r[end..];
    }
    let summary = rest
        .strip_prefix(": ")
        .ok_or_else(|| "`: <説明>` がありません（要素の間は半角空白 1 つ、区切りは半角の `: `）".to_string())?
        .trim();
    if summary.is_empty() {
        return Err("説明が空です".into());
    }
    Ok(Row { id: id.to_string(), priority, personas, summary: summary.to_string() })
}

fn parse_list(src: &dyn ScriptSource, dir: &str, issues: &mut Vec<Issue>) -> Vec<ScenarioEntry> {
    let rel = join_rel(dir, "scenarios.md");
    let p = Some(rel.as_str());
    let Some(text) = src.read(&rel) else {
        issues.push(Issue::new("V2-LAYOUT-MISSING", p, None, "scenarios.md（シナリオ一覧）がありません"));
        return Vec::new();
    };
    let doc = split_doc(&text);
    if doc.has_front_matter {
        issues.push(Issue::new("V2-LIST-SYNTAX", p, Some(1), "scenarios.md には front matter を置きません"));
    }
    let (_, secs) = sections(&doc.body);
    let mut out: Vec<ScenarioEntry> = Vec::new();
    let mut seen_sections = HashSet::new();
    let mut saw_active = false;
    for sec in &secs {
        let declined = match sec.title.as_str() {
            "シナリオ" => false,
            "見送り" => true,
            "メモ" => continue,
            other => {
                issues.push(Issue::new(
                    "V2-LIST-SYNTAX",
                    p,
                    Some(sec.line),
                    format!("`## {other}` は置けません（`## シナリオ`・`## 見送り`・`## メモ` だけ）"),
                ));
                continue;
            }
        };
        if !seen_sections.insert(sec.title.clone()) {
            issues.push(Issue::new("V2-LIST-SYNTAX", p, Some(sec.line), format!("`## {}` が重複しています", sec.title)));
        }
        saw_active |= !declined;
        let mut group: Option<String> = None;
        let mut current: Option<usize> = None;
        let mut seen_keys: HashSet<String> = HashSet::new();
        for &(no, line) in &sec.lines {
            let line = line.trim_end();
            if line.trim().is_empty() {
                continue;
            }
            if let Some(g) = line.strip_prefix("### ") {
                if g.trim().is_empty() {
                    issues.push(Issue::new("V2-LIST-SYNTAX", p, Some(no), "グループ見出しの名前が空です"));
                }
                group = Some(g.trim().to_string());
                current = None;
                continue;
            }
            let (indented, rest) = dedent(line);
            if indented {
                let Some(idx) = current else {
                    issues.push(Issue::new("V2-LIST-SYNTAX", p, Some(no), "補助行の前に行がありません"));
                    continue;
                };
                let Some((key, value)) = parse_subline(rest) else {
                    issues.push(Issue::new("V2-LIST-SUBLINE", p, Some(no), format!("補助行は `  - <key>: <value>` の形で書いてください: {rest}")));
                    continue;
                };
                if !seen_keys.insert(key.to_string()) {
                    issues.push(Issue::new("V2-LIST-SUBLINE", p, Some(no), format!("`{key}` が 1 つの行に 2 回あります")));
                    continue;
                }
                let entry = &mut out[idx];
                let allowed = match key {
                    "risk" | "tags" => true,
                    "after" => !declined,
                    "reason" => declined,
                    _ => false,
                };
                if !allowed {
                    let msg = match key {
                        "after" => "見送りの行には `after:` を書けません".to_string(),
                        "reason" => "稼働中の行には `reason:` を書けません（見送るなら `## 見送り` へ移す）".to_string(),
                        _ => format!("未知の補助行 `{key}` です（risk・after・tags・reason）"),
                    };
                    issues.push(Issue::new("V2-LIST-SUBLINE", p, Some(no), msg));
                    continue;
                }
                if key == "reason" {
                    if value.is_empty() {
                        issues.push(Issue::new("V2-LIST-SUBLINE", p, Some(no), "`reason:` が空です"));
                    } else {
                        entry.reason = Some(value.to_string());
                    }
                    continue;
                }
                let Ok(items) = split_list(value) else {
                    issues.push(Issue::new("V2-LIST-SUBLINE", p, Some(no), format!("`{key}:` の値が空、または空の要素があります")));
                    continue;
                };
                match key {
                    "risk" => {
                        for f in &items {
                            if !is_known_or_custom(f, RISK_FLAGS) {
                                issues.push(Issue::new(
                                    "V2-LIST-RISK",
                                    p,
                                    Some(no),
                                    format!("未知のリスクフラグ `{f}` です（独自のものは `x-` で始める）"),
                                ));
                            }
                        }
                        entry.risk = items;
                    }
                    "after" => entry.after = items.iter().map(|s| Dependency::parse(s)).collect(),
                    _ => entry.tags = items,
                }
                continue;
            }
            match parse_row(line) {
                Ok(row) => {
                    seen_keys.clear();
                    current = Some(out.len());
                    out.push(ScenarioEntry {
                        id: row.id,
                        summary: row.summary,
                        priority: row.priority,
                        personas: row.personas,
                        declined,
                        reason: None,
                        risk: Vec::new(),
                        after: Vec::new(),
                        tags: Vec::new(),
                        group: group.clone(),
                        line: Some(no),
                        detail: None,
                        legacy: None,
                    });
                    if !declined && row.priority.is_none() {
                        issues.push(Issue::new("V2-LIST-ROW", p, Some(no), "稼働中の行には優先度（[P0]〜[P3]）が必要です"));
                    }
                }
                Err(msg) => {
                    current = None;
                    let code = if line.starts_with("- ") { "V2-LIST-ROW" } else { "V2-LIST-SYNTAX" };
                    let msg = if code == "V2-LIST-SYNTAX" {
                        format!("`## {}` の中に書けない行です: {line}", sec.title)
                    } else {
                        msg
                    };
                    issues.push(Issue::new(code, p, Some(no), msg));
                }
            }
        }
    }
    if !saw_active {
        issues.push(Issue::new("V2-LAYOUT-MISSING", p, None, "`## シナリオ` がありません"));
    }
    // 稼働中を先に、見送りを後に（それぞれ書かれた順）。
    out.sort_by_key(|e| e.declined);
    out
}

// ---------------------------------------------------------------------------
// scenarios/<id>.md

const TESTONLY_JA: &[&[&[&str]]] = &[
    &[&["テスト"], &["で", "により", "によって", "が", "を通して"], &["", "自動"], &["検証", "確認"], &["でき", "され"], &["る"]],
    &[&["自動", "単体", "結合", "統合", "E2E", "e2e", "ユニット"], &["テスト"], &["", "が", "は"], &["通る", "パスする", "ある", "存在する"]],
    &[&["ログ"], &["で", "により", "によって", "から"], &["検証", "確認"], &["でき", "され"], &["る"]],
    &[&["検証", "確認"], &["でき", "され"], &["ることを"], &["検証", "確認"], &["する"]],
];

fn expand(parts: &[&[&str]]) -> Vec<String> {
    let mut acc = vec![String::new()];
    for alts in parts {
        acc = acc.iter().flat_map(|prefix| alts.iter().map(move |a| format!("{prefix}{a}"))).collect();
    }
    acc
}

fn contains_word(hay: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = hay[start..].find(needle) {
        let at = start + pos;
        let before_ok = hay[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after_ok = hay[at + needle.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = at + needle.len().max(1);
    }
    false
}

/// テストがあることだけを確かめる文か（15.6 の正規表現と同じ判定）。
pub fn is_test_only(text: &str) -> bool {
    let body = strip_code_spans(text);
    if TESTONLY_JA.iter().any(|parts| expand(parts).iter().any(|s| body.contains(s.as_str()))) {
        return true;
    }
    let lower = body.to_lowercase();
    let english: Vec<String> = expand(&[&["test", "tests"], &[" "], &["pass", "passes", "exist", "exists"]])
        .into_iter()
        .chain(expand(&[
            &["verified by "],
            &["", "a ", "an "],
            &["", "automated ", "unit ", "integration ", "e2e "],
            &["test", "tests"],
        ]))
        .collect();
    english.iter().any(|s| contains_word(&lower, s))
}

pub(crate) fn parse_check_line(line: &str, no: usize, p: Option<&str>, issues: &mut Vec<Issue>) -> Option<Check> {
    let rest = line.strip_prefix("- [")?;
    let Some((mut first, mut after)) = rest.split_once(']') else {
        issues.push(Issue::new("V2-CHECK-SYNTAX", p, Some(no), "検証区分の `]` がありません"));
        return None;
    };
    if matches!(first, "" | " " | "x" | "X" | "!" | "-" | "~") {
        issues.push(Issue::new(
            "V2-CHECK-SYNTAX",
            p,
            Some(no),
            format!("v2 のチェックには状態記号 `[{first}]` を書きません（状態は state/ に記録する）"),
        ));
        let Some((m, a)) = after.trim_start().strip_prefix('[').and_then(|r| r.split_once(']')) else {
            issues.push(Issue::new("V2-CHECK-SYNTAX", p, Some(no), "検証区分（[auto] または [manual:…]）がありません"));
            return None;
        };
        first = m;
        after = a;
    }
    let (mode_name, reasons_str) = match first.split_once(':') {
        Some((m, r)) => (m.trim(), Some(r)),
        None => (first.trim(), None),
    };
    let mode = match mode_name {
        "auto" => Mode::Auto,
        "manual" => Mode::Manual,
        other => {
            issues.push(Issue::new(
                "V2-CHECK-SYNTAX",
                p,
                Some(no),
                format!("検証区分 `[{other}]` は不正です（[auto] か [manual:<理由>]）"),
            ));
            return None;
        }
    };
    let mut reasons: Vec<String> = Vec::new();
    if let Some(rs) = reasons_str {
        if mode == Mode::Auto {
            issues.push(Issue::new("V2-CHECK-MODE", p, Some(no), "`[auto]` には理由を付けられません"));
        }
        for r in rs.split(',').map(str::trim) {
            if r.is_empty() {
                issues.push(Issue::new("V2-CHECK-MODE", p, Some(no), "人が要る理由に空の要素があります"));
            } else if !is_known_or_custom(r, HUMAN_REASONS) {
                issues.push(Issue::new(
                    "V2-CHECK-MODE",
                    p,
                    Some(no),
                    format!("未知の理由 `{r}` です（physical-input・os-dialog・feel・visual、独自のものは x-）"),
                ));
            } else if reasons.iter().any(|x| x == r) {
                issues.push(Issue::new("V2-CHECK-MODE", p, Some(no), format!("理由 `{r}` が重複しています")));
            } else {
                reasons.push(r.to_string());
            }
        }
    }
    if mode == Mode::Manual && reasons.is_empty() {
        issues.push(Issue::new(
            "V2-CHECK-MANUAL-REASON",
            p,
            Some(no),
            "`[manual]` に人が要る理由がありません（[manual:physical-input] など）",
        ));
    }
    let mut after = after.trim_start();
    let mut foundation = false;
    if let Some(r) = after.strip_prefix("[foundation]") {
        foundation = true;
        after = r.trim_start();
        if mode != Mode::Manual {
            issues.push(Issue::new("V2-CHECK-MODE", p, Some(no), "`[foundation]` は manual のチェックにだけ付けられます"));
        }
    } else if after.starts_with('[') {
        issues.push(Issue::new("V2-CHECK-SYNTAX", p, Some(no), "未知のフラグです（使えるのは [foundation] だけ）"));
        return None;
    }
    let Some((id, text)) = after.split_once(':') else {
        issues.push(Issue::new("V2-CHECK-SYNTAX", p, Some(no), "チェックは `<check-id>: <操作> → <期待>` の形で書いてください"));
        return None;
    };
    let id = id.trim();
    let text = text.trim();
    if !is_local_id(id) {
        issues.push(Issue::new("V2-CHECK-SYNTAX", p, Some(no), format!("チェックの id `{id}` が不正です")));
        return None;
    }
    if text.is_empty() {
        issues.push(Issue::new("V2-CHECK-SYNTAX", p, Some(no), format!("チェック `{id}` の本文が空です")));
        return None;
    }
    let (operation, expect) = match split_arrow(text) {
        Ok(pair) => pair,
        Err(err) => {
            let (code, msg) = match err {
                ArrowError::UnpairedBacktick => ("V2-CHECK-SYNTAX", "対になっていない `` ` `` があります".to_string()),
                ArrowError::Count(0) => ("V2-CHECK-ARROW", "操作と期待の区切り（→ または前後に空白のある ->）がありません".to_string()),
                ArrowError::Count(n) => ("V2-CHECK-ARROW", format!("区切りがコードの外に {n} つあります（1 つにする）")),
                ArrowError::EmptySide => ("V2-CHECK-ARROW", "操作か期待が空です".to_string()),
            };
            issues.push(Issue::new(code, p, Some(no), format!("チェック `{id}`: {msg}")));
            (String::new(), text.to_string())
        }
    };
    if is_test_only(text) {
        issues.push(Issue::new(
            "V2-CHECK-TESTONLY",
            p,
            Some(no),
            format!("チェック `{id}` はテストがあることだけを確かめる文です（「この操作をする → これが見える」で書く）"),
        ));
    }
    let def_hash = check_def_hash(mode, &reasons, foundation, &operation, &expect);
    Some(Check {
        id: id.to_string(),
        mode,
        reasons,
        foundation,
        text: text.to_string(),
        operation,
        expect,
        covers: Vec::new(),
        spikes: Vec::new(),
        spike_line: 0,
        title: None,
        steps: Vec::new(),
        ok: None,
        line: no,
        def_hash,
    })
}

pub(crate) fn parse_detail(text: &str, rel: &str, stem: &str, issues: &mut Vec<Issue>) -> Option<(String, Detail)> {
    let doc = split_doc(text);
    let p = Some(rel);
    let fm = match &doc.front_matter {
        Some(fm) => fm.clone(),
        None => {
            let why = doc.yaml_error.clone().unwrap_or_else(|| "front matter（id）がありません".into());
            issues.push(Issue::new("V2-DETAIL-FM", p, Some(1), why));
            serde_json::Map::new()
        }
    };
    let id = match fm_str(&fm, "id") {
        Some(id) => {
            if id != stem {
                issues.push(Issue::new(
                    "V2-DETAIL-FM",
                    p,
                    Some(2),
                    format!("`id: {id}` がファイル名 `{stem}` と違います"),
                ));
            }
            id
        }
        None => {
            if doc.front_matter.is_some() {
                issues.push(Issue::new("V2-DETAIL-FM", p, Some(2), "front matter に `id` がありません"));
            }
            stem.to_string()
        }
    };
    for key in FORBIDDEN_DETAIL_KEYS {
        if fm.contains_key(*key) {
            let why = match *key {
                "title" | "priority" => "一覧（scenarios.md）に書く",
                "kind" | "parent" | "attach_step" => "依存は一覧の after: に書く",
                _ => "状態は state/ に記録する",
            };
            issues.push(Issue::new("V2-DETAIL-FM", p, None, format!("詳細ファイルに `{key}` は書きません（{why}）")));
        }
    }
    let hosts = fm_str_list(&fm, "hosts").unwrap_or_else(|_| {
        issues.push(Issue::new("V2-DETAIL-FM", p, None, "`hosts` は文字列の並びである必要があります"));
        Vec::new()
    });

    let (_, secs) = sections(&doc.body);
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &secs {
        if matches!(s.title.as_str(), "概要" | "要件" | "ステップ") && seen.insert(s.title.as_str(), s.line).is_some() {
            issues.push(Issue::new("V2-DETAIL-SECTION", p, Some(s.line), format!("`## {}` が重複しています", s.title)));
        }
    }
    let order = ["概要", "要件", "ステップ"];
    let present: Vec<(usize, &str)> = order.iter().filter_map(|t| seen.get(t).map(|l| (*l, *t))).collect();
    if present.windows(2).any(|w| w[0].0 > w[1].0) {
        issues.push(Issue::new("V2-DETAIL-SECTION", p, None, "見出しは `## 概要` → `## 要件` → `## ステップ` の順に置いてください"));
    }
    let find = |t: &str| secs.iter().find(|s| s.title == t);
    let overview = find("概要").map(|s| s.text()).unwrap_or_default();
    if overview.is_empty() {
        issues.push(Issue::new("V2-DETAIL-SECTION", p, None, "`## 概要` がない、または空です"));
    } else if crate::common::has_code_span(&overview) {
        issues.push(Issue::new(
            "V2-DETAIL-OVERVIEW-CODE",
            p,
            find("概要").map(|s| s.line),
            "`## 概要` にインラインコードがあります（概要は Yakusha に渡すので、打つコマンドなどの操作手順は書かない）",
        ));
    }

    let mut requirements = Vec::new();
    if let Some(sec) = find("要件") {
        for &(no, line) in &sec.lines {
            if line.trim().is_empty() {
                continue;
            }
            match line.strip_prefix("- ").and_then(|r| r.split_once(':')) {
                Some((rid, rtext)) if is_local_id(rid.trim()) && !rtext.trim().is_empty() => requirements.push(Requirement {
                    id: rid.trim().to_string(),
                    text: rtext.trim().to_string(),
                    line: no,
                }),
                _ => issues.push(Issue::new("V2-DETAIL-REQ", p, Some(no), format!("要件は `- <req-id>: <要件>` の形で書いてください: {line}"))),
            }
        }
        if requirements.is_empty() {
            issues.push(Issue::new("V2-DETAIL-REQ", p, Some(sec.line), "`## 要件` に要件が 1 つもありません"));
        }
    }

    let mut steps: Vec<Step> = Vec::new();
    match find("ステップ") {
        None => issues.push(Issue::new("V2-DETAIL-SECTION", p, None, "`## ステップ` がありません")),
        Some(sec) => {
            for &(no, line) in &sec.lines {
                let line = line.trim_end();
                if line.trim().is_empty() {
                    continue;
                }
                if let Some(h) = line.strip_prefix("### ") {
                    match h.strip_prefix("Step ").and_then(|r| r.split_once(':')) {
                        Some((n, title)) if n.trim().parse::<usize>().is_ok() && !title.trim().is_empty() => steps.push(Step {
                            number: n.trim().parse().unwrap_or(0),
                            title: title.trim().to_string(),
                            line: no,
                            checks: Vec::new(),
                        }),
                        _ => issues.push(Issue::new("V2-DETAIL-STEP", p, Some(no), format!("ステップの見出しは `### Step <N>: <タイトル>` の形で書いてください: {line}"))),
                    }
                    continue;
                }
                let Some(step) = steps.last_mut() else {
                    issues.push(Issue::new("V2-DETAIL-STEP", p, Some(no), format!("ステップの見出しより前に行があります: {line}")));
                    continue;
                };
                let (indented, rest) = dedent(line);
                if indented {
                    match parse_subline(rest) {
                        Some(("covers", value)) => match (step.checks.last_mut(), split_list(value)) {
                            (Some(check), Ok(items)) => check.covers = items,
                            (None, _) => issues.push(Issue::new("V2-CHECK-COVERS", p, Some(no), "`covers:` の前にチェックがありません")),
                            (_, Err(())) => issues.push(Issue::new("V2-CHECK-COVERS", p, Some(no), "`covers:` の値が空、または空の要素があります")),
                        },
                        // 補助行 `spike:`（15.6）。人の確認かどうか・先行調査があるかは validate で見る。
                        Some(("spike", value)) => match (step.checks.last_mut(), split_list(value)) {
                            (Some(check), Ok(items)) => {
                                check.spikes.extend(items);
                                check.spike_line = no;
                            }
                            (None, _) => issues.push(Issue::new("V2-CHECK-SPIKE", p, Some(no), "`spike:` の前にチェックがありません")),
                            (_, Err(())) => issues.push(Issue::new("V2-CHECK-SPIKE", p, Some(no), "`spike:` の値が空、または空の要素があります")),
                        },
                        // 補助行 `title:`（15.6）: 人が読むための短い見出し。どのチェックにも書ける。
                        Some(("title", value)) => match step.checks.last_mut() {
                            Some(check) if !value.is_empty() => check.title = Some(value.to_string()),
                            Some(check) => issues.push(Issue::new("V2-CHECK-STEPS", p, Some(no), format!("チェック `{}` の `title:` の値が空です", check.id))),
                            None => issues.push(Issue::new("V2-CHECK-STEPS", p, Some(no), "`title:` の前にチェックがありません")),
                        },
                        // 補助行 `steps:`・`ok:`（15.6）: 人の確認にだけ書ける。自動の確認に書くとエラー。
                        Some((key @ ("steps" | "ok"), value)) => match step.checks.last_mut() {
                            None => issues.push(Issue::new("V2-CHECK-STEPS", p, Some(no), format!("`{key}:` の前にチェックがありません"))),
                            Some(check) if check.mode != Mode::Manual => issues.push(Issue::new(
                                "V2-CHECK-STEPS",
                                p,
                                Some(no),
                                format!(
                                    "自動の確認 `{}` に `{key}:` は書けません（すること `steps:` と こうなれば OK `ok:` は人の確認にだけ書く。自動の確認に書けるのは見出し `title:` だけ）",
                                    check.id
                                ),
                            )),
                            Some(check) if key == "steps" => match split_list(value) {
                                Ok(items) if items.len() <= MAX_CHECK_STEPS => check.steps = items,
                                Ok(items) => issues.push(Issue::new(
                                    "V2-CHECK-STEPS",
                                    p,
                                    Some(no),
                                    format!("人の確認 `{}` の `steps:` が {} 手あります（{MAX_CHECK_STEPS} 手までにする）", check.id, items.len()),
                                )),
                                Err(()) => issues.push(Issue::new("V2-CHECK-STEPS", p, Some(no), format!("人の確認 `{}` の `steps:` の値が空、または空の要素があります", check.id))),
                            },
                            Some(check) if !value.is_empty() => check.ok = Some(value.to_string()),
                            Some(check) => issues.push(Issue::new("V2-CHECK-STEPS", p, Some(no), format!("人の確認 `{}` の `ok:` の値が空です", check.id))),
                        },
                        Some(("reason", _)) => issues.push(Issue::new("V2-DETAIL-STEP", p, Some(no), "v2 では `reason:` を書きません（理由は state/ に記録する）")),
                        Some((key, _)) => issues.push(Issue::new("V2-CHECK-COVERS", p, Some(no), format!("チェックの補助行は `covers:`・`spike:`・`title:`・`steps:`・`ok:` だけです（実際: `{key}`）"))),
                        None => issues.push(Issue::new("V2-DETAIL-STEP", p, Some(no), format!("ステップの中に解釈できない行があります: {line}"))),
                    }
                    continue;
                }
                if rest.starts_with("- [") {
                    if let Some(check) = parse_check_line(rest, no, p, issues) {
                        step.checks.push(check);
                    }
                } else if ["- status:", "- failed_check:", "- summary:"].iter().any(|k| rest.starts_with(k)) {
                    issues.push(Issue::new("V2-DETAIL-STEP", p, Some(no), "v2 ではステップの状態の行を書きません（状態は state/ に記録する）"));
                } else {
                    issues.push(Issue::new("V2-DETAIL-STEP", p, Some(no), format!("ステップの中に解釈できない行があります: {line}")));
                }
            }
            // 人の確認の すること・こうなれば OK は定義ハッシュに入る（11.7）。補助行を読み終えてから計算し直す。
            for c in steps.iter_mut().flat_map(|s| s.checks.iter_mut()) {
                if c.mode == Mode::Manual && (!c.steps.is_empty() || c.ok.is_some()) {
                    c.def_hash = check_def_hash_with(c.mode, &c.reasons, c.foundation, &c.operation, &c.expect, &c.steps, c.ok.as_deref());
                }
            }
            if steps.is_empty() {
                issues.push(Issue::new("V2-DETAIL-STEP", p, Some(sec.line), "`## ステップ` に `### Step 1: …` が 1 つもありません"));
            }
            for (i, s) in steps.iter().enumerate() {
                if s.number != i + 1 {
                    issues.push(Issue::new(
                        "V2-DETAIL-STEP",
                        p,
                        Some(s.line),
                        format!("ステップ番号が連番ではありません（期待: Step {}、実際: Step {}）", i + 1, s.number),
                    ));
                }
                if s.checks.is_empty() {
                    issues.push(Issue::new("V2-DETAIL-STEP", p, Some(s.line), format!("Step {} にチェックが 1 つもありません", s.number)));
                }
            }
        }
    }

    let mut ids: HashSet<&str> = HashSet::new();
    for (rid, no) in requirements
        .iter()
        .map(|r| (r.id.as_str(), r.line))
        .chain(steps.iter().flat_map(|s| s.checks.iter().map(|c| (c.id.as_str(), c.line))))
    {
        if !ids.insert(rid) {
            issues.push(Issue::new("V2-CHECK-DUP-ID", p, Some(no), format!("id `{rid}` がシナリオの中で重複しています（チェックと要件を合わせて一意）")));
        }
    }

    let change_notes = find(CHANGE_NOTES_SECTION).map(|s| parse_change_notes(&s.lines)).unwrap_or_default();

    Some((id, Detail { path: rel.to_string(), hosts, overview, requirements, steps, change_notes }))
}

/// シナリオの詳細の、何が変わったかを書く置き場の見出し（仕様 13 章）。
pub const CHANGE_NOTES_SECTION: &str = "変更の要約";

/// `## 変更の要約` の行（`- <YYYY-MM-DD>: <何が変わったか>`）を読む。
/// 人が読むための添え書きなので、形が崩れた行は黙って読み飛ばす（指摘を増やさない。r3）。
fn parse_change_notes(lines: &[(usize, &str)]) -> Vec<ChangeNote> {
    lines
        .iter()
        .filter_map(|&(_, line)| {
            let (date, text) = line.trim().strip_prefix("- ")?.split_once(':')?;
            let (date, text) = (date.trim(), text.trim());
            (is_date(date) && !text.is_empty()).then(|| ChangeNote { date: date.to_string(), text: text.to_string() })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// spikes/<id>.md

fn parse_spike(text: &str, rel: &str, stem: &str, issues: &mut Vec<Issue>) -> Spike {
    let doc = split_doc(text);
    let p = Some(rel);
    let fm = doc.front_matter.clone().unwrap_or_default();
    if doc.front_matter.is_none() {
        issues.push(Issue::new("V2-SPIKE-FM", p, Some(1), "front matter（id・deadline）がありません"));
    }
    let id = fm_str(&fm, "id").unwrap_or_default();
    if id != stem || !is_kebab_id(&id) {
        issues.push(Issue::new(
            "V2-SPIKE-FM",
            p,
            Some(2),
            format!("`id` は kebab-case で、ファイル名と同じ `{stem}` である必要があります（実際: `{id}`）"),
        ));
    }
    let deadline = fm_str(&fm, "deadline");
    if !deadline.as_deref().is_some_and(is_date) {
        issues.push(Issue::new("V2-SPIKE-FM", p, None, "`deadline` は YYYY-MM-DD の日付で書いてください"));
    }
    let risk = fm_str_list(&fm, "risk").unwrap_or_else(|_| {
        issues.push(Issue::new("V2-SPIKE-FM", p, None, "`risk` はリスクフラグの並びである必要があります"));
        Vec::new()
    });
    for f in &risk {
        if !is_known_or_custom(f, RISK_FLAGS) {
            issues.push(Issue::new("V2-SPIKE-FM", p, None, format!("未知のリスクフラグ `{f}` です")));
        }
    }
    let (_, secs) = sections(&doc.body);
    let mut map = BTreeMap::new();
    for s in &secs {
        map.entry(s.title.clone()).or_insert_with(|| s.text());
    }
    let mut question = String::new();
    match secs.iter().find(|s| s.title == "問い") {
        None => issues.push(Issue::new("V2-SPIKE-SECTION", p, None, "`## 問い` がありません")),
        Some(sec) => {
            let lines: Vec<&str> = sec.lines.iter().map(|(_, l)| l.trim()).filter(|l| !l.is_empty()).collect();
            if lines.len() != 1 {
                issues.push(Issue::new("V2-SPIKE-SECTION", p, Some(sec.line), format!("`## 問い` はちょうど 1 行にしてください（実際: {} 行）", lines.len())));
            }
            question = lines.first().map(|s| s.to_string()).unwrap_or_default();
            if !question.is_empty() && !["か？", "か?", "？", "?"].iter().any(|e| question.ends_with(e)) {
                issues.push(Issue::new("V2-SPIKE-QUESTION", p, Some(sec.line), "問いが、はい／いいえで答えられる疑問の形（…か？）で終わっていません"));
            }
        }
    }
    let mut criteria: Vec<(String, String, usize)> = Vec::new();
    match secs.iter().find(|s| s.title == "合格条件") {
        None => issues.push(Issue::new("V2-SPIKE-SECTION", p, None, "`## 合格条件` がありません")),
        Some(sec) => {
            for &(no, line) in &sec.lines {
                if line.trim().is_empty() {
                    continue;
                }
                match line.strip_prefix("- ").and_then(|r| r.split_once(':')) {
                    Some((cid, ctext)) if is_local_id(cid.trim()) && !ctext.trim().is_empty() => {
                        if criteria.iter().any(|c| c.0 == cid.trim()) {
                            issues.push(Issue::new("V2-SPIKE-SECTION", p, Some(no), format!("合格条件の id `{}` が重複しています", cid.trim())));
                        }
                        criteria.push((cid.trim().to_string(), ctext.trim().to_string(), no));
                    }
                    _ => issues.push(Issue::new("V2-SPIKE-SECTION", p, Some(no), format!("合格条件は `- <id>: <条件>` の形で書いてください: {line}"))),
                }
            }
            if criteria.is_empty() {
                issues.push(Issue::new("V2-SPIKE-SECTION", p, Some(sec.line), "合格条件が 1 つもありません"));
            }
        }
    }
    let pairs: Vec<(String, String)> = criteria.iter().map(|(a, b, _)| (a.clone(), b.clone())).collect();
    Spike {
        id: if id.is_empty() { stem.to_string() } else { id },
        path: rel.to_string(),
        deadline,
        risk,
        def_hash: spike_def_hash(&question, &pairs),
        question,
        criteria,
        sections: map,
    }
}

// ---------------------------------------------------------------------------
// triage.md

fn parse_triage_row(line: &str) -> Result<(String, Disposition, Vec<Dependency>, String), String> {
    let rest = line.strip_prefix("- `").ok_or("仕分けの行は ``- `<finding-id>` [applied|declined] …: <説明>`` の形で書いてください")?;
    let (id, rest) = rest.split_once('`').ok_or("id を閉じる `` ` `` がありません")?;
    if !is_kebab_id(id) {
        return Err(format!("発見の id `{id}` は kebab-case で書いてください"));
    }
    let rest = rest.strip_prefix(" [").ok_or("`[applied]` か `[declined]` がありません")?;
    let (disp, rest) = rest.split_once(']').ok_or("`]` がありません")?;
    let disposition = match disp {
        "applied" => Disposition::Applied,
        "declined" => Disposition::Declined,
        other => return Err(format!("`[{other}]` は不正です（applied か declined）")),
    };
    let (refs_part, note) = if let Some(n) = rest.strip_prefix(": ") {
        ("", n)
    } else {
        rest.split_once(": ").ok_or("`: <説明>` がありません")?
    };
    if note.trim().is_empty() {
        return Err("説明が空です".into());
    }
    let mut refs = Vec::new();
    for r in refs_part.split_whitespace() {
        let dep = Dependency::parse(r);
        if !is_kebab_id(dep.id()) {
            return Err(format!("反映先 `{r}` が不正です"));
        }
        refs.push(dep);
    }
    Ok((id.to_string(), disposition, refs, note.trim().to_string()))
}

fn parse_triage(src: &dyn ScriptSource, dir: &str, issues: &mut Vec<Issue>) -> Vec<TriageEntry> {
    let rel = join_rel(dir, "triage.md");
    let Some(text) = src.read(&rel) else { return Vec::new() };
    let p = Some(rel.as_str());
    let mut out: Vec<TriageEntry> = Vec::new();
    let mut in_fence = false;
    for (i, line) in text.lines().enumerate() {
        let no = i + 1;
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if in_fence || !line.starts_with("- ") {
            continue;
        }
        match parse_triage_row(line.trim_end()) {
            Ok((finding, disposition, refs, note)) => {
                if out.iter().any(|t| t.finding == finding) {
                    issues.push(Issue::new("V2-TRIAGE-ROW", p, Some(no), format!("発見 `{finding}` を 2 回仕分けています")));
                }
                if disposition == Disposition::Applied && refs.is_empty() {
                    issues.push(Issue::new("V2-TRIAGE-REF", p, Some(no), "`applied` には反映先のシナリオ id か spike:<id> を書いてください"));
                }
                out.push(TriageEntry { finding, disposition, refs, note, line: no });
            }
            Err(msg) => issues.push(Issue::new("V2-TRIAGE-ROW", p, Some(no), msg)),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// state/

fn read_json<T: serde::de::DeserializeOwned>(src: &dyn ScriptSource, rel: &str, issues: &mut Vec<Issue>) -> Option<T> {
    let text = src.read(rel)?;
    let p = Some(rel);
    let value: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            issues.push(Issue::new("V2-STATE-JSON", p, Some(e.line()), format!("JSON として読めません: {e}")));
            return None;
        }
    };
    match value.get("daihon").and_then(Value::as_i64) {
        Some(2) => {}
        Some(n) => {
            issues.push(Issue::new("V2-STATE-JSON", p, None, format!("`daihon` が 2 ではありません（実際: {n}）")));
            return None;
        }
        None => issues.push(Issue::new("V2-STATE-JSON", p, None, "最上位に `\"daihon\": 2` がありません")),
    }
    match serde_json::from_value::<T>(value) {
        Ok(v) => Some(v),
        Err(e) => {
            issues.push(Issue::new("V2-STATE-JSON", p, None, format!("状態の形が違います: {e}")));
            None
        }
    }
}

fn json_files(src: &dyn ScriptSource, dir: &str) -> Vec<(String, String)> {
    src.list(dir)
        .into_iter()
        .filter(|n| n.ends_with(".json") && !n.starts_with('.'))
        .map(|n| (join_rel(dir, &n), n.trim_end_matches(".json").to_string()))
        .collect()
}

fn load_state(src: &dyn ScriptSource, dir: &str, issues: &mut Vec<Issue>) -> (State, BTreeMap<String, ScriptHeader>) {
    let sdir = join_rel(dir, "state");
    let mut state = State::default();
    for (rel, stem) in json_files(src, &join_rel(&sdir, "scenarios")) {
        if let Some(s) = read_json::<ScenarioState>(src, &rel, issues) {
            if s.scenario != stem {
                issues.push(Issue::new("V2-STATE-JSON", Some(&rel), None, format!("`scenario: {}` がファイル名 `{stem}` と違います", s.scenario)));
            }
            state.scenarios.insert(stem, s);
        }
    }
    for (rel, stem) in json_files(src, &join_rel(&sdir, "spikes")) {
        if let Some(s) = read_json::<SpikeState>(src, &rel, issues) {
            if s.spike != stem {
                issues.push(Issue::new("V2-STATE-JSON", Some(&rel), None, format!("`spike: {}` がファイル名 `{stem}` と違います", s.spike)));
            }
            state.spikes.insert(stem, s);
        }
    }
    let approvals_rel = join_rel(&sdir, "approvals.json");
    if src.is_file(&approvals_rel) {
        let mut local = Vec::new();
        match read_json::<Approvals>(src, &approvals_rel, &mut local) {
            Some(a) => state.approvals = a,
            None => {}
        }
        for mut i in local {
            if i.code == "V2-STATE-JSON" {
                i = Issue::new("V2-STATE-APPROVAL", i.path.as_deref(), i.line, i.message);
            }
            issues.push(i);
        }
    }
    for (rel, stem) in json_files(src, &join_rel(&sdir, "findings")) {
        let mut local = Vec::new();
        if let Some(f) = read_json::<Finding>(src, &rel, &mut local) {
            if f.id != stem {
                local.push(Issue::new("V2-STATE-FINDING", Some(&rel), None, format!("`id: {}` がファイル名 `{stem}` と違います", f.id)));
            }
            state.findings.push(f);
        }
        for mut i in local {
            if i.code == "V2-STATE-JSON" {
                i = Issue::new("V2-STATE-FINDING", i.path.as_deref(), i.line, i.message);
            }
            issues.push(i);
        }
    }
    state.findings.sort_by(|a, b| a.id.cmp(&b.id));
    let queue_rel = join_rel(&sdir, "fix-queue.json");
    if src.is_file(&queue_rel)
        && let Some(q) = read_json::<crate::fix_queue::FixQueue>(src, &queue_rel, issues)
    {
        state.fix_queue = q;
    }
    let ci_rel = join_rel(&sdir, crate::ci::CI_RUNS_FILE);
    if src.is_file(&ci_rel)
        && let Some(c) = read_json::<crate::ci::CiRuns>(src, &ci_rel, issues)
    {
        state.ci_runs = c;
    }

    let mut scripts = BTreeMap::new();
    let scripts_dir = join_rel(&sdir, "scripts");
    for sid in src.list(&scripts_dir) {
        let sub = join_rel(&scripts_dir, &sid);
        for name in src.list(&sub) {
            let rel = join_rel(&sub, &name);
            if !name.ends_with(".sh") {
                continue;
            }
            let mut header = ScriptHeader { executable: src.is_executable(&rel), ..Default::default() };
            if let Some(text) = src.read(&rel) {
                for line in text.lines().take(10) {
                    if let Some(v) = line.strip_prefix("# daihon-check:") {
                        header.check_ref = Some(v.trim().to_string());
                    } else if let Some(v) = line.strip_prefix("# def-hash:") {
                        header.def_hash = Some(v.trim().to_string());
                    }
                }
            }
            scripts.insert(rel, header);
        }
    }
    (state, scripts)
}

// ---------------------------------------------------------------------------
// ファイル全体の確認

fn check_unknown_files(files: &BTreeSet<String>, dir: &str, issues: &mut Vec<Issue>) {
    let prefix = if dir == "." || dir.is_empty() { String::new() } else { format!("{dir}/") };
    for rel in files {
        let inner = rel.strip_prefix(&prefix).unwrap_or(rel);
        let parts: Vec<&str> = inner.split('/').collect();
        let known = match parts.as_slice() {
            ["spec.md"] | ["scenarios.md"] | ["triage.md"] | ["README.md"] => true,
            ["personas", f] | ["scenarios", f] | ["spikes", f] => f.ends_with(".md"),
            ["state", "approvals.json" | "fix-queue.json" | "ci-runs.json"] => true,
            ["state", "scenarios" | "spikes" | "findings", f] => f.ends_with(".json"),
            ["state", "scripts", _, f] => f.ends_with(".sh"),
            [.., "README.md"] => true,
            _ => false,
        };
        if !known {
            issues.push(Issue::new("V2-LAYOUT-UNKNOWN", Some(rel), None, "この仕様にないファイルです"));
        }
    }
}

fn check_todo(src: &dyn ScriptSource, files: &BTreeSet<String>, dir: &str, issues: &mut Vec<Issue>) {
    let state_prefix = format!("{}/", join_rel(dir, "state"));
    for rel in files.iter().filter(|r| r.ends_with(".md") && !r.starts_with(&state_prefix)) {
        if let Some(text) = src.read(rel)
            && let Some(no) = text.lines().position(|l| l.contains("TODO(sakka)"))
        {
            issues.push(Issue::new("V2-CONTENT-TODO", Some(rel), Some(no + 1), "`TODO(sakka)` が残っています"));
        }
    }
}
