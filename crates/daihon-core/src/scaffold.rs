//! 台本の生成: v2 の雛形（`daihon init --v2`）、v1 から v2 への移行（仕様 22.3）、v1 のシナリオファイルの新規作成。
//!
//! どれもファイルの中身を作るだけの純粋な関数で、書き込みは [`write_scaffold`] が行う。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::common::{is_kebab_id, join_rel};
use crate::project::{CoreError, CoreResult};
use crate::script::{Mode, Priority, Script, Version};
use crate::source::ScriptSource;
use crate::state::{By, CheckEntry, Evidence, Record, ScenarioState, to_json_string};

/// 作るファイル（ルートからの相対パス → 中身）と、人に伝えること。
#[derive(Debug, Clone, Default)]
pub struct Scaffold {
    pub files: BTreeMap<String, String>,
    pub notes: Vec<String>,
}

/// ファイルを書く。`overwrite` が偽なら、すでにあるファイルがあれば何も書かずにエラー。
pub fn write_scaffold(root: &Path, scaffold: &Scaffold, overwrite: bool) -> CoreResult<Vec<PathBuf>> {
    if !overwrite
        && let Some(existing) = scaffold.files.keys().find(|rel| root.join(rel).exists())
    {
        return Err(CoreError::Invalid(format!("{existing} はもうあります（上書きしない）")));
    }
    let mut written = Vec::new();
    for (rel, contents) in &scaffold.files {
        let path = root.join(rel);
        crate::common::atomic_write(&path, contents).map_err(|e| CoreError::Io(format!("{rel}: {e}")))?;
        written.push(path);
    }
    Ok(written)
}

/// ディレクトリ名などから kebab-case の id を作る。
pub fn kebab_from(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if is_kebab_id(&out) { out } else { "project".to_string() }
}

/// v2 の雛形。
pub fn init_v2(script_dir: &str, project: &str, title: Option<&str>) -> CoreResult<Scaffold> {
    if !is_kebab_id(project) {
        return Err(CoreError::Invalid(format!("project `{project}` は kebab-case で書いてください")));
    }
    let mut s = Scaffold::default();
    let title_line = title.map(|t| format!("title: {}\n", yaml_scalar(t))).unwrap_or_default();
    let heading = title.unwrap_or(project);
    s.files.insert(
        join_rel(script_dir, "spec.md"),
        format!(
            "---\ndaihon: 2\nproject: {project}\n{title_line}---\n\n# {heading}\n\n## 目的\nTODO(sakka): このプロダクトで何を実現するかを書く。\n"
        ),
    );
    s.files.insert(
        join_rel(script_dir, "scenarios.md"),
        "# シナリオ一覧\n\nペルソナが何をするかを 1 行ずつ並べる。詳細（要件と手順）は着手が近いものだけ `scenarios/<id>.md` に書く。\n\n## シナリオ\n\n## 見送り\n".to_string(),
    );
    s.notes.push("Sakka と対話して、spec.md の目的・personas/・scenarios.md を書く（TODO(sakka) を消す）".into());
    Ok(s)
}

/// YAML の文字列（必要なときだけ二重引用符で囲む）。
pub fn yaml_scalar(s: &str) -> String {
    let needs_quote = s.is_empty()
        || s.contains(": ")
        || s.contains(" #")
        || s.starts_with(['-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', ' '])
        || s.ends_with(' ')
        || matches!(s, "null" | "~" | "true" | "false" | "yes" | "no")
        || s.parse::<f64>().is_ok()
        || s.contains('\n');
    if needs_quote {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    } else {
        s.to_string()
    }
}

fn yaml_value_lines(key: &str, value: &Value) -> String {
    match value {
        Value::Null => format!("{key}: null\n"),
        Value::String(s) => format!("{key}: {}\n", yaml_scalar(s)),
        Value::Number(n) => format!("{key}: {n}\n"),
        Value::Bool(b) => format!("{key}: {b}\n"),
        Value::Array(items) if items.is_empty() => format!("{key}: []\n"),
        Value::Array(items) => {
            let mut out = format!("{key}:\n");
            for i in items {
                let v = match i {
                    Value::String(s) => yaml_scalar(s),
                    other => other.to_string(),
                };
                out.push_str(&format!("  - {v}\n"));
            }
            out
        }
        Value::Object(_) => {
            let body = serde_norway::to_string(value).unwrap_or_default();
            let mut out = format!("{key}:\n");
            for l in body.lines() {
                out.push_str(&format!("  {l}\n"));
            }
            out
        }
    }
}

/// v1 の front matter のうち、v2 の詳細ファイルに移さないキー。
const V1_STRUCTURAL_KEYS: &[&str] = &[
    "id",
    "title",
    "priority",
    "status",
    "last_checked_at",
    "last_checked_by",
    "notified_pass_at",
    "kind",
    "parent",
    "attach_step",
    "tags",
    "hosts",
];

/// v1 の本文を v2 の詳細ファイルの本文にする（状態の行を除き、チェックの状態記号を外す）。
fn convert_v1_body(text: &str, notes: &mut Vec<String>, id: &str) -> String {
    let doc = crate::md::split_doc(text);
    let mut out = Vec::new();
    let mut in_steps = false;
    let mut in_fence = false;
    for &(_, line) in &doc.body {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && line.starts_with("## ") {
            in_steps = line.trim() == "## ステップ";
            out.push(line.to_string());
            continue;
        }
        if in_steps && !in_fence {
            let indented = line.starts_with([' ', '\t']);
            let t = line.trim_start();
            if !indented && (t.starts_with("- status:") || t.starts_with("- failed_check:") || t.starts_with("- summary:")) {
                continue;
            }
            if indented && t.starts_with("- reason:") {
                continue;
            }
            if !indented && let Some((_, mode, cid, desc, _)) = crate::legacy::parse_v1_check(line) {
                let mode_s = match mode {
                    Mode::Manual => "manual",
                    Mode::Auto => "auto",
                    Mode::Other => {
                        notes.push(format!("{id}/{cid}: 検証区分がなかったので [auto] にしました"));
                        "auto"
                    }
                };
                out.push(format!("- [{mode_s}] {cid}: {desc}"));
                continue;
            }
            if let Some(rest) = line.strip_prefix("### Step ")
                && !rest.contains(':')
                && let Some((n, t)) = rest.split_once('：')
            {
                out.push(format!("### Step {}: {}", n.trim(), t.trim()));
                continue;
            }
        }
        out.push(line.to_string());
    }
    // 状態の行を消したあとに続く空行をまとめる。
    let mut collapsed: Vec<String> = Vec::new();
    for l in out {
        if l.trim().is_empty() && collapsed.last().is_some_and(|p| p.trim().is_empty()) {
            continue;
        }
        collapsed.push(l);
    }
    collapsed.join("\n")
}

/// v1 の台本から、v2 の台本一式を作る（22.3）。v1 のファイルは消さない。
pub fn migrate_v1(src: &dyn ScriptSource, v1: &Script, script_dir: &str, project: &str, now: &str) -> CoreResult<Scaffold> {
    if v1.version != Version::V1 {
        return Err(CoreError::Invalid("v1 の台本ではありません".into()));
    }
    if !is_kebab_id(project) {
        return Err(CoreError::Invalid(format!("project `{project}` は kebab-case で書いてください")));
    }
    let mut s = Scaffold::default();
    s.files.insert(
        join_rel(script_dir, "spec.md"),
        format!(
            "---\ndaihon: 2\nproject: {project}\n---\n\n# {project}\n\n## 目的\nTODO(sakka): 目的を書く（v1 の {} から移行した）。\n",
            v1.dir
        ),
    );
    s.files.insert(
        join_rel(script_dir, "personas/owner.md"),
        "---\nid: owner\nname: オーナー（移行時の仮ペルソナ）\n---\n\n## 人物像\nTODO(sakka): 本当のペルソナに置き換える。\n\n## 目的\nTODO(sakka)\n\n## 前提知識\nTODO(sakka)\n".to_string(),
    );
    let mut list = String::from("# シナリオ一覧\n\nv1 から移行した。ペルソナは仮の @owner。\n\n## シナリオ\n\n");
    for e in &v1.scenarios {
        let Some(legacy) = &e.legacy else { continue };
        let priority = e.priority.unwrap_or_else(|| {
            s.notes.push(format!("{}: 優先度がなかったので P3 にしました", e.id));
            Priority::P3
        });
        list.push_str(&format!("- `{}` [{priority}] @owner: {}\n", e.id, e.summary.replace('\n', " ")));
        let mut tags = e.tags.clone();
        if legacy.togaki && !tags.iter().any(|t| t == "togaki") {
            tags.push("togaki".into());
        }
        if !e.after.is_empty() {
            list.push_str(&format!("  - after: {}\n", e.after.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")));
        }
        if !tags.is_empty() {
            list.push_str(&format!("  - tags: {}\n", tags.join(", ")));
        }
        if legacy.attach_step.is_some() {
            s.notes.push(format!("{}: attach_step は捨てました（表示位置の情報だったため）", e.id));
        }

        // 詳細ファイル。
        let text = src.read(&legacy.path).ok_or_else(|| CoreError::Io(format!("{} を読めません", legacy.path)))?;
        let mut fm = format!("---\nid: {}\n", e.id);
        if let Some(d) = &e.detail
            && !d.hosts.is_empty()
        {
            fm.push_str(&yaml_value_lines("hosts", &Value::Array(d.hosts.iter().cloned().map(Value::String).collect())));
        }
        for (k, v) in &legacy.front_matter {
            if !V1_STRUCTURAL_KEYS.contains(&k.as_str()) {
                fm.push_str(&yaml_value_lines(k, v));
            }
        }
        fm.push_str("---\n");
        let body = convert_v1_body(&text, &mut s.notes, &e.id);
        let detail_rel = join_rel(script_dir, &format!("scenarios/{}.md", e.id));
        let detail_text = format!("{fm}{}\n", body.trim_end());

        // 状態（移したあとの定義でハッシュを計算する）。
        let mut throwaway = Vec::new();
        let parsed = crate::v2::parse_detail(&detail_text, &detail_rel, &e.id, &mut throwaway);
        let old_state = v1.state.scenarios.get(&e.id);
        let mut st = ScenarioState::new(&e.id);
        if let (Some((_, detail)), Some(old)) = (parsed, old_state) {
            for c in detail.steps.iter().flat_map(|x| x.checks.iter()) {
                let Some(r) = old.result(&c.id) else { continue };
                let mut evidence = Evidence { source: Some(legacy.path.clone()), summary: r.evidence.summary.clone(), ..Default::default() };
                let at = match &r.at {
                    Some(at) => at.clone(),
                    None => {
                        let note = "v1 から移行（検証日時は不明）";
                        evidence.summary = Some(match evidence.summary {
                            Some(sm) => format!("{sm}（{note}）"),
                            None => note.to_string(),
                        });
                        now.to_string()
                    }
                };
                st.checks.insert(
                    c.id.clone(),
                    CheckEntry {
                        result: Some(Record {
                            state: r.state,
                            by: By::Legacy,
                            actor: r.actor.clone(),
                            at: Some(at),
                            def_hash: c.def_hash.clone(),
                            evidence,
                            extra: Default::default(),
                        }),
                        ..Default::default()
                    },
                );
            }
            st.notified = old.notified.clone();
        }
        s.files.insert(detail_rel, detail_text);
        if !st.checks.is_empty() || !st.notified.is_empty() {
            s.files.insert(join_rel(script_dir, &format!("state/scenarios/{}.json", e.id)), to_json_string(&st));
        }
    }
    list.push_str("\n## 見送り\n");
    s.files.insert(join_rel(script_dir, "scenarios.md"), list);
    s.notes.push(format!(
        "v1 のファイル（{}/）は消していません。v2 の台本を確かめたら消してください",
        v1.dir
    ));
    s.notes.push("区切り（→）のないチェックは V2-CHECK-ARROW のエラーになります。Sakka が「操作 → 期待」の形に書き直してください".into());
    Ok(s)
}

/// v1 のシナリオファイルを新しく作るための材料（Kantoku のプラン承認時の自動登録など）。
#[derive(Debug, Clone, Default)]
pub struct NewV1Scenario {
    pub id: String,
    pub title: String,
    /// ト書きなら親のシナリオ id。
    pub parent: Option<String>,
    pub priority: Option<Priority>,
    /// 定義していない front matter のキー（`kantoku_plan_id` など）。値は文字列として書く。
    pub extra: Vec<(String, String)>,
    pub tags: Vec<String>,
    pub overview: String,
    /// （ステップの題名、（区分、チェック id、説明）の並び）。
    pub steps: Vec<(String, Vec<(Mode, String, String)>)>,
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// v1 の形式（1〜7 章）で、新しいシナリオファイルの中身を作る。
pub fn render_v1_scenario(n: &NewV1Scenario) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("id: {}\n", n.id));
    out.push_str(&format!("title: {}\n", quoted(&n.title)));
    if let Some(p) = &n.parent {
        out.push_str(&format!("kind: togaki\nparent: {p}\n"));
    }
    out.push_str(&format!("priority: {}\n", n.priority.unwrap_or(Priority::P1)));
    out.push_str("status: pending\nlast_checked_at: null\nlast_checked_by: null\nnotified_pass_at: null\n");
    for (k, v) in &n.extra {
        out.push_str(&format!("{k}: {}\n", quoted(v)));
    }
    if n.tags.is_empty() {
        out.push_str("tags: []\n");
    } else {
        out.push_str("tags:\n");
        for t in &n.tags {
            out.push_str(&format!("  - {t}\n"));
        }
    }
    out.push_str("---\n\n## 概要\n");
    out.push_str(n.overview.trim());
    out.push_str("\n\n## ステップ\n");
    out.push_str(&render_v1_steps(1, &n.steps));
    out
}

fn render_v1_steps(first: usize, steps: &[(String, Vec<(Mode, String, String)>)]) -> String {
    let mut out = String::new();
    for (i, (title, checks)) in steps.iter().enumerate() {
        out.push_str(&format!("\n### Step {}: {title}\n- status: pending\n\n", first + i));
        for (mode, cid, desc) in checks {
            let m = if *mode == Mode::Manual { "manual" } else { "auto" };
            out.push_str(&format!("- [ ] [{m}] {cid}: {desc}\n"));
        }
    }
    out
}

/// チェックが 1 つもない v1 のシナリオファイルの末尾に、ステップとチェックを足す（既存の行は変えない）。
pub fn append_v1_steps(text: &str, steps: &[(String, Vec<(Mode, String, String)>)]) -> CoreResult<String> {
    let mut issues = Vec::new();
    let parsed = crate::legacy::parse_v1_file(text, "scenario.md", &mut issues)
        .ok_or_else(|| CoreError::Invalid("v1 のシナリオファイルとして読めません".into()))?;
    if parsed.entry.checks().next().is_some() {
        return Err(CoreError::Invalid("チェックがすでにあります（空のシナリオにだけ足せる）".into()));
    }
    let existing_steps = parsed.entry.detail.as_ref().map_or(0, |d| d.steps.len());
    let mut out = text.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.contains("## ステップ") {
        out.push_str("\n## ステップ\n");
    }
    out.push_str(&render_v1_steps(existing_steps + 1, steps));
    Ok(out)
}

/// 新しいファイルを作る（すでにあればエラー。既存のファイルは決して書き換えない）。
pub fn create_new_file(path: &Path, contents: &str) -> CoreResult<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CoreError::Io(format!("{}: {e}", parent.display())))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| CoreError::Io(format!("{}: {e}", path.display())))?;
    f.write_all(contents.as_bytes()).map_err(|e| CoreError::Io(format!("{}: {e}", path.display())))
}
