//! v1 のシナリオファイルを、v2 と同じモデルへ寛容に読み込む（仕様 1.x「寛容に読むもの」と 22.1）。
//!
//! Kantoku の自前パーサが読めていたファイルはすべて読めるようにする。仕様にない書き方は `V1-LENIENT` の警告にする。
//! 厳密な形式チェックは [`crate::model`]（v1 の validator）が受け持つ。

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::common::{check_def_hash, join_rel, split_arrow_lenient};
use crate::issue::Issue;
use crate::md::split_doc;
use crate::script::{Check, Dependency, Detail, Legacy, Mode, Priority, ScenarioEntry, Step};
use crate::source::ScriptSource;
use crate::state::{By, CheckEntry, Evidence, Record, RecordState, ScenarioState};

/// v1 のファイル 1 本を読んだ結果。
pub struct LegacyScenario {
    pub entry: ScenarioEntry,
    pub state: ScenarioState,
}

/// Kantoku の `split_frontmatter` と同じ、行ごとの簡易な読み方（YAML として読めないときの代わり）。
fn simple_front_matter(lines: &[&str]) -> Map<String, Value> {
    fn unquote(s: &str) -> String {
        let s = s.trim();
        if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
            let inner = &s[1..s.len() - 1];
            let mut out = String::new();
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(o) => out.push(o),
                    None => out.push('\\'),
                }
            }
            return out;
        }
        if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
            return s[1..s.len() - 1].replace("''", "'");
        }
        s.to_string()
    }
    let mut map = Map::new();
    let mut current_list: Option<String> = None;
    for line in lines {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let (Some(key), Some(item)) = (&current_list, line.trim().strip_prefix("- "))
                && let Some(Value::Array(items)) = map.get_mut(key)
            {
                items.push(Value::String(unquote(item)));
            }
            continue;
        }
        current_list = None;
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let v = v.trim();
            if v.is_empty() {
                map.insert(key.clone(), Value::Array(Vec::new()));
                current_list = Some(key);
            } else if v == "null" || v == "~" {
                map.insert(key, Value::Null);
            } else if v == "[]" {
                map.insert(key, Value::Array(Vec::new()));
            } else {
                map.insert(key, Value::String(unquote(v)));
            }
        }
    }
    for v in map.values_mut() {
        if matches!(v, Value::Array(items) if items.is_empty()) {
            *v = Value::Null;
        }
    }
    map
}

fn str_of(map: &Map<String, Value>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn list_of(map: &Map<String, Value>, key: &str) -> Vec<String> {
    match map.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

/// チェック行（インデントなし）`- [<記号>] [<区分>] <id>: <説明>` を寛容に読む。
/// 戻り値は（記号、区分、id、説明、警告）。
pub(crate) fn parse_v1_check(line: &str) -> Option<(String, Mode, String, String, Vec<String>)> {
    let rest = line.strip_prefix("- [")?;
    let close = rest.find(']')?;
    let marker = rest[..close].to_string();
    let mut warnings = Vec::new();
    if !matches!(marker.as_str(), " " | "x" | "!") {
        warnings.push(format!("状態記号 `[{marker}]` は仕様にありません（[ ]・[x]・[!]）"));
    }
    let rest = rest[close + 1..].trim_start();
    let (mode, rest) = match rest.strip_prefix('[') {
        Some(r) => {
            let close = r.find(']')?;
            let mode = match r[..close].trim() {
                "auto" => Mode::Auto,
                "manual" => Mode::Manual,
                other => {
                    warnings.push(format!("検証区分 `[{other}]` は仕様にありません（auto として扱う）"));
                    Mode::Other
                }
            };
            (mode, r[close + 1..].trim_start())
        }
        None => {
            warnings.push("検証区分がありません（auto として扱う）".to_string());
            (Mode::Other, rest)
        }
    };
    let (id, description) = rest.split_once(':')?;
    let id = id.trim();
    if id.is_empty() || id.contains(' ') {
        return None;
    }
    Some((marker, mode, id.to_string(), description.trim().to_string(), warnings))
}

/// 記号から記録の状態（`None` は未検証扱い）。
pub(crate) fn marker_state(marker: &str) -> Option<RecordState> {
    match marker.trim() {
        "x" | "X" => Some(RecordState::Passed),
        "!" => Some(RecordState::Failed),
        _ => None,
    }
}

/// `### Step N: title`（全角のコロンも読む）。
fn parse_step_heading(line: &str) -> Option<(usize, String, bool)> {
    let rest = line.strip_prefix("### Step ")?;
    let (num, title, fullwidth) = match rest.split_once(':') {
        Some((n, t)) => (n, t, false),
        None => {
            let (n, t) = rest.split_once('：')?;
            (n, t, true)
        }
    };
    Some((num.trim().parse().ok()?, title.trim().to_string(), fullwidth))
}

/// v1 のファイル 1 本を寛容に読む。`id` がなければ `None`（Kantoku と同じ）。
pub fn parse_v1_file(text: &str, rel: &str, issues: &mut Vec<Issue>) -> Option<LegacyScenario> {
    let doc = split_doc(text);
    let p = Some(rel);
    let fm = match (&doc.front_matter, doc.has_front_matter) {
        (Some(m), _) => m.clone(),
        (None, true) => {
            issues.push(Issue::new("V1-LENIENT", p, Some(2), "front matter を YAML として読めないため、行ごとに読みました"));
            simple_front_matter(&doc.raw_front_matter)
        }
        (None, false) => {
            issues.push(Issue::new("V1-LENIENT", p, Some(1), "front matter（id）がないので読み飛ばしました"));
            return None;
        }
    };
    let Some(id) = str_of(&fm, "id") else {
        issues.push(Issue::new("V1-LENIENT", p, Some(1), "front matter に id がないので読み飛ばしました"));
        return None;
    };
    let togaki = str_of(&fm, "kind").as_deref() == Some("togaki");
    let parent = str_of(&fm, "parent");
    let priority = str_of(&fm, "priority").and_then(|s| s.parse::<Priority>().ok());
    let last_checked_at = str_of(&fm, "last_checked_at");
    let last_checked_by = str_of(&fm, "last_checked_by");

    let mut overview_lines: Vec<&str> = Vec::new();
    let mut in_overview = false;
    let mut steps: Vec<Step> = Vec::new();
    let mut step_statuses: Vec<Option<String>> = Vec::new();
    let mut markers: BTreeMap<String, String> = BTreeMap::new();
    let mut reasons: BTreeMap<String, String> = BTreeMap::new();
    let mut in_fence = false;
    // ステップの区画の外（`## メモ` など）の行はステップに入れない。
    let mut attributing = true;
    for &(no, line) in &doc.body {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && line.starts_with("## ") {
            let t = line.trim();
            in_overview = t == "## 概要" || t.eq_ignore_ascii_case("## summary");
            attributing = t == "## ステップ";
            continue;
        }
        if !in_fence && let Some((number, title, fullwidth)) = parse_step_heading(line) {
            in_overview = false;
            if fullwidth {
                issues.push(Issue::new("V1-LENIENT", p, Some(no), "ステップの見出しに全角の `：` が使われています"));
            }
            steps.push(Step { number, title, line: no, checks: Vec::new() });
            step_statuses.push(None);
            attributing = true;
            continue;
        }
        if in_overview {
            overview_lines.push(line);
            continue;
        }
        if !attributing {
            continue;
        }
        let Some(step) = steps.last_mut() else { continue };
        let trimmed = line.trim_start();
        let indented = trimmed.len() != line.len();
        if !indented && let Some((marker, mode, cid, description, warnings)) = parse_v1_check(line) {
            for w in warnings {
                issues.push(Issue::new("V1-LENIENT", p, Some(no), w));
            }
            let (operation, expect) = split_arrow_lenient(&description);
            let def_hash = check_def_hash(mode, &[], false, &operation, &expect);
            markers.insert(cid.clone(), marker);
            step.checks.push(Check {
                id: cid,
                mode,
                reasons: Vec::new(),
                foundation: false,
                text: description,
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
            });
        } else if let Some(v) = trimmed.strip_prefix("- status:") {
            if !indented && let Some(last) = step_statuses.last_mut() {
                *last = Some(v.trim().to_string());
            }
        } else if let Some(v) = trimmed.strip_prefix("- reason:")
            && let Some(check) = step.checks.last()
            && !v.trim().is_empty()
        {
            reasons.insert(check.id.clone(), v.trim().to_string());
        }
    }

    let mut state = ScenarioState::new(&id);
    for check in steps.iter().flat_map(|s| s.checks.iter()) {
        let Some(st) = markers.get(&check.id).and_then(|m| marker_state(m)) else { continue };
        state.checks.insert(
            check.id.clone(),
            CheckEntry {
                result: Some(Record {
                    state: st,
                    by: By::Legacy,
                    actor: last_checked_by.clone(),
                    at: last_checked_at.clone(),
                    def_hash: check.def_hash.clone(),
                    evidence: Evidence {
                        source: Some(rel.to_string()),
                        summary: reasons.get(&check.id).cloned(),
                        ..Default::default()
                    },
                    extra: Map::new(),
                }),
                ..Default::default()
            },
        );
    }
    let notified_pass_at = str_of(&fm, "notified_pass_at");
    if let Some(at) = &notified_pass_at {
        state.notified.insert("pass".to_string(), at.clone());
    }

    let entry = ScenarioEntry {
        summary: str_of(&fm, "title").unwrap_or_else(|| id.clone()),
        priority,
        personas: Vec::new(),
        declined: false,
        reason: None,
        risk: Vec::new(),
        after: if togaki { parent.iter().map(|p| Dependency::Scenario(p.clone())).collect() } else { Vec::new() },
        tags: list_of(&fm, "tags"),
        group: None,
        line: None,
        detail: Some(Detail {
            path: rel.to_string(),
            hosts: list_of(&fm, "hosts"),
            overview: crate::common::norm_block(&overview_lines.join("\n")),
            requirements: Vec::new(),
            steps,
            change_notes: Vec::new(),
        }),
        legacy: Some(Legacy {
            path: rel.to_string(),
            togaki,
            parent,
            attach_step: fm.get("attach_step").and_then(Value::as_u64).map(|n| n as usize),
            status: str_of(&fm, "status"),
            last_checked_at,
            last_checked_by,
            notified_pass_at,
            front_matter: fm,
            step_statuses,
            markers,
        }),
        id,
    };
    Some(LegacyScenario { entry, state })
}

/// v1 のシナリオの置き場所を読む。優先度、ファイル名の順に並べる。
pub(crate) fn load_dir(src: &dyn ScriptSource, dir: &str, issues: &mut Vec<Issue>) -> Vec<LegacyScenario> {
    let mut out = Vec::new();
    for name in src.list(dir) {
        if !name.ends_with(".md") {
            continue;
        }
        let rel = join_rel(dir, &name);
        let Some(text) = src.read(&rel) else { continue };
        if let Some(sc) = parse_v1_file(&text, &rel, issues) {
            out.push(sc);
        }
    }
    out.sort_by(|a, b| {
        let pa = a.entry.priority.map_or(9, |p| p as u8);
        let pb = b.entry.priority.map_or(9, |p| p as u8);
        pa.cmp(&pb).then_with(|| a.entry.detail.as_ref().map(|d| &d.path).cmp(&b.entry.detail.as_ref().map(|d| &d.path)))
    });
    out
}
