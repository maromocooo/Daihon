//! 一覧レベルの差分（仕様 21 章）。読み込んだ 2 つの台本を比べる（git には依存しない）。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::script::{Script, ScenarioEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Added,
    Removed,
    Declined,
    Revived,
    Changed,
    Detailed,
    StepsChanged,
    PersonaAdded,
    PersonaChanged,
    SpikeAdded,
    SpikeChanged,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffEntry {
    pub kind: DiffKind,
    pub id: String,
    /// `changed` のとき、変わった欄（summary・priority・personas・risk・after・tags）と、その前後。
    pub fields: Vec<(String, String, String)>,
    /// `steps_changed` のとき、`+s1-c3`（増えた）・`-s1-c2`（消えた）・`~s1-c1`（定義が変わった）。
    pub checks: Vec<String>,
    /// 新しい時点の行の要約（`added` など）。
    pub row: Option<String>,
    /// 見送りの理由（`declined`）。
    pub reason: Option<String>,
}

fn row_text(e: &ScenarioEntry) -> String {
    let mut s = format!("{}", e.id);
    if let Some(p) = e.priority {
        s.push_str(&format!(" [{p}]"));
    }
    for p in &e.personas {
        s.push_str(&format!(" @{p}"));
    }
    s.push_str(&format!(": {}", e.summary));
    s
}

fn join<T: ToString>(v: &[T]) -> String {
    v.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

fn entry(kind: DiffKind, id: &str) -> DiffEntry {
    DiffEntry { kind, id: id.to_string(), fields: Vec::new(), checks: Vec::new(), row: None, reason: None }
}

/// 古い時点 `old` から新しい時点 `new` への差分。
pub fn diff(old: &Script, new: &Script) -> Vec<DiffEntry> {
    let mut out = Vec::new();
    let old_map: BTreeMap<&str, &ScenarioEntry> = old.scenarios.iter().map(|e| (e.id.as_str(), e)).collect();
    for n in &new.scenarios {
        let Some(o) = old_map.get(n.id.as_str()) else {
            let mut d = entry(if n.declined { DiffKind::Declined } else { DiffKind::Added }, &n.id);
            d.row = Some(row_text(n));
            d.reason = n.reason.clone();
            out.push(d);
            continue;
        };
        if o.declined != n.declined {
            let mut d = entry(if n.declined { DiffKind::Declined } else { DiffKind::Revived }, &n.id);
            d.row = Some(row_text(n));
            d.reason = n.reason.clone();
            out.push(d);
            // 見送り・復活のときは、行の欄の変化を別に出さない（移ったことが本題）。
            continue;
        }
        let mut fields = Vec::new();
        let mut cmp = |name: &str, a: String, b: String| {
            if a != b {
                fields.push((name.to_string(), a, b));
            }
        };
        cmp("summary", o.summary.clone(), n.summary.clone());
        cmp("priority", o.priority.map(|p| p.to_string()).unwrap_or_default(), n.priority.map(|p| p.to_string()).unwrap_or_default());
        cmp("personas", join(&o.personas), join(&n.personas));
        cmp("risk", join(&o.risk), join(&n.risk));
        cmp("after", join(&o.after), join(&n.after));
        cmp("tags", join(&o.tags), join(&n.tags));
        if !fields.is_empty() {
            let mut d = entry(DiffKind::Changed, &n.id);
            d.fields = fields;
            d.row = Some(row_text(n));
            out.push(d);
        }
        match (&o.detail, &n.detail) {
            (None, Some(_)) => out.push(entry(DiffKind::Detailed, &n.id)),
            (Some(_), Some(_)) => {
                let oc: BTreeMap<&str, &str> = o.checks().map(|c| (c.id.as_str(), c.def_hash.as_str())).collect();
                let nc: BTreeMap<&str, &str> = n.checks().map(|c| (c.id.as_str(), c.def_hash.as_str())).collect();
                let mut checks = Vec::new();
                for c in n.checks() {
                    match oc.get(c.id.as_str()) {
                        None => checks.push(format!("+{}", c.id)),
                        Some(h) if *h != c.def_hash => checks.push(format!("~{}", c.id)),
                        _ => {}
                    }
                }
                for c in o.checks() {
                    if !nc.contains_key(c.id.as_str()) {
                        checks.push(format!("-{}", c.id));
                    }
                }
                if !checks.is_empty() {
                    let mut d = entry(DiffKind::StepsChanged, &n.id);
                    d.checks = checks;
                    out.push(d);
                }
            }
            _ => {}
        }
    }
    let new_ids: BTreeMap<&str, ()> = new.scenarios.iter().map(|e| (e.id.as_str(), ())).collect();
    for o in &old.scenarios {
        if !new_ids.contains_key(o.id.as_str()) {
            let mut d = entry(DiffKind::Removed, &o.id);
            d.row = Some(row_text(o));
            out.push(d);
        }
    }
    for p in &new.personas {
        match old.persona(&p.id) {
            None => out.push(entry(DiffKind::PersonaAdded, &p.id)),
            Some(op) if op.hash != p.hash => out.push(entry(DiffKind::PersonaChanged, &p.id)),
            _ => {}
        }
    }
    for s in &new.spikes {
        match old.spike(&s.id) {
            None => out.push(entry(DiffKind::SpikeAdded, &s.id)),
            Some(os) if os.def_hash != s.def_hash => out.push(entry(DiffKind::SpikeChanged, &s.id)),
            _ => {}
        }
    }
    out
}

/// 差分を短い文にする（21 章の出力の例と同じ形）。
pub fn render_diff(entries: &[DiffEntry]) -> String {
    let field_label = |f: &str| match f {
        "summary" => "説明",
        "priority" => "優先度",
        "personas" => "ペルソナ",
        "risk" => "リスク",
        "after" => "依存",
        "tags" => "タグ",
        other => other,
    }
    .to_string();
    let mut out = String::new();
    for d in entries {
        let line = match d.kind {
            DiffKind::Added => format!("+ {}", d.row.clone().unwrap_or_else(|| d.id.clone())),
            DiffKind::Removed => format!("- {}（一覧から消えた）", d.row.clone().unwrap_or_else(|| d.id.clone())),
            DiffKind::Declined => format!("- {} → 見送り: {}", d.id, d.reason.clone().unwrap_or_default()),
            DiffKind::Revived => format!("+ {}（見送りから戻した）", d.row.clone().unwrap_or_else(|| d.id.clone())),
            DiffKind::Changed => format!(
                "~ {}: {}",
                d.id,
                d.fields
                    .iter()
                    .map(|(f, a, b)| format!("{} {} → {}", field_label(f), if a.is_empty() { "（なし）" } else { a }, if b.is_empty() { "（なし）" } else { b }))
                    .collect::<Vec<_>>()
                    .join("、")
            ),
            DiffKind::Detailed => format!("~ {}: 詳細（要件と手順）を書いた", d.id),
            DiffKind::StepsChanged => {
                let pick = |prefix: char| {
                    d.checks.iter().filter(|c| c.starts_with(prefix)).map(|c| c[1..].to_string()).collect::<Vec<_>>()
                };
                let mut parts = Vec::new();
                for (prefix, label) in [('+', "チェック追加"), ('~', "チェック変更"), ('-', "チェック削除")] {
                    let ids = pick(prefix);
                    if !ids.is_empty() {
                        parts.push(format!("{label} {}", ids.join(", ")));
                    }
                }
                format!("~ {}: {}", d.id, parts.join("、"))
            }
            DiffKind::PersonaAdded => format!("+ ペルソナ @{}", d.id),
            DiffKind::PersonaChanged => format!("~ ペルソナ @{}: 中身が変わった（承認し直す）", d.id),
            DiffKind::SpikeAdded => format!("+ 先行調査 spike:{}", d.id),
            DiffKind::SpikeChanged => format!("~ 先行調査 spike:{}: 問いか合格条件が変わった", d.id),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}
