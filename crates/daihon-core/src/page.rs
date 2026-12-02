//! 台本を 1 枚の HTML にする（ブラウザで見るためのページ）。
//!
//! オーナーが読むのはペルソナの定義とシナリオの 1 行までなので、そこだけをまとめる。
//! - 承認待ちのペルソナ（承認後に変わったものを含む）を、承認済みより上に目立つ形で出す
//! - 稼働中のシナリオを 1 行ずつ、優先度・ペルソナ・説明・進み具合つきで出し、見送りは理由つきで別に出す
//! - 比べる版（既定: HEAD）から足した・変えた・見送ったシナリオを「前回からの変更」に出し、一覧の行に文字の印を付ける
//!
//! ページは 1 枚で完結し（CSS は埋め込み、外部の URL を読み込まない）、フォームやボタンを持たない（見るだけ）。
//! `daihon view` と Kantoku のアプリの両方から [`render_page`]・[`page_from_root`] を呼ぶ。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use crate::derive::{ApprovalStatus, ScenarioView, Status, approval_status, status_report};
use crate::diff::{DiffEntry, DiffKind, diff};
use crate::project::{CoreError, CoreResult, Project};
use crate::script::{Persona, ScenarioEntry, Script, Version};

/// 比べる版を省いたときの既定。
pub const DEFAULT_SINCE: &str = "HEAD";

/// 比べる相手。
pub enum Base<'a> {
    /// 比べる版の台本（その時点に台本がなければ空の台本）。
    Script(&'a Script),
    /// 比べる版を読めなかった（git の管理下にない、など）。理由を添える。
    Unavailable(String),
}

/// ページを作るときの付記。
pub struct PageMeta<'a> {
    /// 比べる版の名前（`HEAD`・`HEAD~1` など）。
    pub since: &'a str,
    /// 作った時刻（表示用の文字列）。
    pub generated_at: &'a str,
}

/// `root`（リポジトリのルート）の v2 の台本を読み、`since` の版と比べたページを作る。
///
/// - `since` が `None` なら [`DEFAULT_SINCE`]（HEAD）と比べる。HEAD を読めない（git の管理下にない・まだコミットがない）ときは、
///   比べずにページを作り、そのことをページに書く。
/// - `since` を指定したのに読めないときはエラー。
pub fn page_from_root(root: &Path, since: Option<&str>) -> CoreResult<String> {
    let project = Project::open(root)?;
    if project.version() != Version::V2 {
        return Err(CoreError::Invalid("ページにできるのは v2 の台本だけです".into()));
    }
    let rev = since.unwrap_or(DEFAULT_SINCE);
    let base = match Project::at_git_rev(root, rev, &project.script.dir) {
        Ok(p) => Ok(p),
        Err(e) if since.is_some() => return Err(e),
        Err(e) => Err(e.to_string()),
    };
    let generated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let meta = PageMeta { since: rev, generated_at: &generated_at };
    let page = match &base {
        Ok(p) => render_page(&project.script, Base::Script(&p.script), &meta),
        Err(msg) => render_page(&project.script, Base::Unavailable(msg.clone()), &meta),
    };
    Ok(page)
}

/// 一覧の行に付ける文字の印。
fn row_mark(kind: DiffKind) -> Option<&'static str> {
    match kind {
        DiffKind::Added => Some("追加"),
        DiffKind::Revived => Some("戻した"),
        DiffKind::Changed | DiffKind::Detailed | DiffKind::StepsChanged => Some("変更"),
        DiffKind::Declined => Some("見送った"),
        _ => None,
    }
}

fn mark_class(mark: &str) -> &'static str {
    match mark {
        "追加" | "戻した" => "m-add",
        "変更" => "m-chg",
        _ => "m-dec",
    }
}

/// HTML の特殊文字を逃がす。
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn personas_text(ids: &[String]) -> String {
    ids.iter().map(|p| format!("@{p}")).collect::<Vec<_>>().join(" ")
}

fn status_class(s: Status) -> &'static str {
    match s {
        Status::Failed => "st-failed",
        Status::ReadyForManual => "st-manual",
        Status::Passed => "st-passed",
        Status::InProgress => "st-progress",
        Status::Undetailed => "st-undetailed",
        Status::Pending | Status::Declined => "st-pending",
    }
}

fn field_label(f: &str) -> &str {
    match f {
        "summary" => "説明",
        "priority" => "優先度",
        "personas" => "ペルソナ",
        "risk" => "リスク",
        "after" => "依存",
        "tags" => "タグ",
        other => other,
    }
}

fn or_none(s: &str) -> &str {
    if s.is_empty() { "（なし）" } else { s }
}

/// 変更の一覧の 1 件（HTML の `<li>`）。
fn change_item(d: &DiffEntry, script: &Script) -> String {
    let id = escape_html(&d.id);
    let row = |e: Option<&ScenarioEntry>| -> String {
        match e {
            Some(e) => {
                let mut s = String::new();
                if let Some(p) = e.priority {
                    let _ = write!(s, " [{p}]");
                }
                if !e.personas.is_empty() {
                    let _ = write!(s, " {}", escape_html(&personas_text(&e.personas)));
                }
                let _ = write!(s, ": {}", escape_html(&e.summary));
                s
            }
            None => String::new(),
        }
    };
    let (mark, class, body) = match d.kind {
        DiffKind::Added => ("追加", "m-add", format!("<code>{id}</code>{}", row(script.scenario(&d.id)))),
        DiffKind::Revived => ("戻した", "m-add", format!("<code>{id}</code>{}（見送りから戻した）", row(script.scenario(&d.id)))),
        DiffKind::Removed => (
            "削除",
            "m-dec",
            format!("<code>{id}</code>（一覧から消した）{}", d.row.as_deref().map(|r| format!(" — {}", escape_html(r))).unwrap_or_default()),
        ),
        DiffKind::Declined => (
            "見送り",
            "m-dec",
            format!(
                "<code>{id}</code>{} <span class=\"reason\">— 理由: {}</span>",
                row(script.scenario(&d.id)),
                escape_html(or_none(d.reason.as_deref().unwrap_or("")))
            ),
        ),
        DiffKind::Changed => (
            "変更",
            "m-chg",
            format!(
                "<code>{id}</code>: {}",
                d.fields
                    .iter()
                    .map(|(f, a, b)| format!(
                        "{} 「{}」 → 「{}」",
                        field_label(f),
                        escape_html(or_none(a)),
                        escape_html(or_none(b))
                    ))
                    .collect::<Vec<_>>()
                    .join("、")
            ),
        ),
        DiffKind::Detailed => ("変更", "m-chg", format!("<code>{id}</code>: 詳細（要件と手順）を書いた")),
        DiffKind::StepsChanged => {
            let pick = |prefix: char| d.checks.iter().filter(|c| c.starts_with(prefix)).map(|c| c[1..].to_string()).collect::<Vec<_>>();
            let mut parts = Vec::new();
            for (prefix, label) in [('+', "チェック追加"), ('~', "チェック変更"), ('-', "チェック削除")] {
                let ids = pick(prefix);
                if !ids.is_empty() {
                    parts.push(format!("{label} {}", escape_html(&ids.join(", "))));
                }
            }
            ("変更", "m-chg", format!("<code>{id}</code>: 手順の {}", parts.join("、")))
        }
        DiffKind::PersonaAdded => ("ペルソナ追加", "m-add", format!("<code>@{id}</code>")),
        DiffKind::PersonaChanged => ("ペルソナ変更", "m-chg", format!("<code>@{id}</code>: 中身が変わった（承認し直す）")),
        DiffKind::SpikeAdded => ("先行調査追加", "m-add", format!("<code>spike:{id}</code>")),
        DiffKind::SpikeChanged => ("先行調査変更", "m-chg", format!("<code>spike:{id}</code>: 問いか合格条件が変わった")),
    };
    format!("<li><span class=\"mark {class}\">{mark}</span> {body}</li>\n")
}

/// ペルソナのファイルの本文（front matter を除く）を、見出し・箇条書き・段落だけの素朴な HTML にする。
fn persona_body_html(p: &Persona) -> String {
    let doc = crate::md::split_doc(&p.raw);
    let mut out = String::new();
    let mut in_list = false;
    let mut para: Vec<String> = Vec::new();
    let flush_para = |out: &mut String, para: &mut Vec<String>| {
        if !para.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", para.join(" "));
            para.clear();
        }
    };
    for (_, line) in &doc.body {
        let t = line.trim();
        let item = t.strip_prefix("- ").or_else(|| t.strip_prefix("* "));
        if t.is_empty() {
            flush_para(&mut out, &mut para);
            if in_list {
                out.push_str("</ul>\n");
                in_list = false;
            }
        } else if let Some(h) = t.strip_prefix('#') {
            flush_para(&mut out, &mut para);
            if in_list {
                out.push_str("</ul>\n");
                in_list = false;
            }
            let _ = writeln!(out, "<p class=\"psec\">{}</p>", escape_html(h.trim_start_matches('#').trim()));
        } else if let Some(item) = item {
            flush_para(&mut out, &mut para);
            if !in_list {
                out.push_str("<ul>\n");
                in_list = true;
            }
            let _ = writeln!(out, "<li>{}</li>", escape_html(item.trim()));
        } else {
            if in_list {
                out.push_str("</ul>\n");
                in_list = false;
            }
            para.push(escape_html(t));
        }
    }
    flush_para(&mut out, &mut para);
    if in_list {
        out.push_str("</ul>\n");
    }
    out
}

fn persona_card(script: &Script, p: &Persona, approval: ApprovalStatus) -> String {
    let pending = approval != ApprovalStatus::Approved;
    let mut out = String::new();
    let _ = writeln!(out, "<article class=\"persona{}\">", if pending { " pending" } else { "" });
    let _ = writeln!(
        out,
        "<h3>{} <code>@{}</code> <span class=\"badge {}\">{}</span></h3>",
        escape_html(&p.name),
        escape_html(&p.id),
        if pending { "b-pending" } else { "b-ok" },
        approval.label()
    );
    out.push_str(&persona_body_html(p));
    if pending {
        let _ = writeln!(
            out,
            "<p class=\"hint\">承認はターミナルで: <code>daihon approve persona {}</code></p>",
            escape_html(&p.id)
        );
    }
    let used: Vec<&str> = script.active_scenarios().filter(|e| e.personas.iter().any(|x| x == &p.id)).map(|e| e.id.as_str()).collect();
    if !used.is_empty() {
        let _ = writeln!(out, "<p class=\"hint\">使うシナリオ: {}</p>", escape_html(&used.join("、")));
    }
    out.push_str("</article>\n");
    out
}

fn progress_cell(v: Option<&ScenarioView>) -> String {
    let Some(v) = v else { return String::new() };
    let mut s = format!("<span class=\"st {}\">{}</span>", status_class(v.status), v.status.label());
    if v.counts.total > 0 {
        let _ = write!(s, " <span class=\"cnt\">（チェック {}/{} 通過）</span>", v.counts.passed, v.counts.total);
    }
    for dep in &v.blocked_by {
        let _ = write!(s, " <span class=\"dep\">依存待ち: {}</span>", escape_html(&dep.to_string()));
    }
    s
}

fn mark_cell(marks: &BTreeMap<String, &'static str>, id: &str) -> String {
    match marks.get(id) {
        Some(m) => format!("<span class=\"mark {}\">{m}</span>", mark_class(m)),
        None => String::new(),
    }
}

const STYLE: &str = r#"
:root { color-scheme: light dark; --fg:#1d1d1f; --bg:#fbfbfd; --muted:#6e6e73; --line:#d2d2d7; --card:#ffffff;
  --add:#0a7d32; --add-bg:#e3f6e8; --chg:#8a5a00; --chg-bg:#fff2d6; --dec:#6e6e73; --dec-bg:#ececf0;
  --pend:#b3261e; --pend-bg:#fdeceb; --ok:#0a7d32; }
@media (prefers-color-scheme: dark) { :root { --fg:#f5f5f7; --bg:#161618; --muted:#a1a1a6; --line:#3a3a3c; --card:#1f1f22;
  --add:#5ad17f; --add-bg:#16351f; --chg:#f0b44c; --chg-bg:#3a2c10; --dec:#a1a1a6; --dec-bg:#2c2c2e;
  --pend:#ff8a80; --pend-bg:#3b1a18; --ok:#5ad17f; } }
* { box-sizing: border-box; }
body { margin: 0 auto; max-width: 1180px; padding: 16px 20px 48px; font: 15px/1.55 -apple-system, BlinkMacSystemFont, "Hiragino Sans", "Hiragino Kaku Gothic ProN", sans-serif; color: var(--fg); background: var(--bg); }
h1 { font-size: 1.35em; margin: 0 0 4px; }
h2 { font-size: 1.12em; margin: 22px 0 8px; padding-bottom: 4px; border-bottom: 1px solid var(--line); }
h3 { font-size: 1em; margin: 0 0 6px; }
.meta { color: var(--muted); font-size: .88em; margin: 0 0 8px; }
.summary { margin: 8px 0 0; padding: 8px 12px; border-radius: 8px; background: var(--card); border: 1px solid var(--line); }
.summary b { color: var(--pend); }
code { font: .92em ui-monospace, SFMono-Regular, Menlo, monospace; }
ul.changes { list-style: none; padding: 0; margin: 0; }
ul.changes li { padding: 4px 0; border-bottom: 1px dashed var(--line); }
.none { color: var(--muted); margin: 4px 0; }
.mark { display: inline-block; min-width: 3.2em; text-align: center; padding: 0 6px; border-radius: 4px; font-weight: 700; font-size: .85em; }
.m-add { color: var(--add); background: var(--add-bg); }
.m-chg { color: var(--chg); background: var(--chg-bg); }
.m-dec { color: var(--dec); background: var(--dec-bg); }
.reason { color: var(--muted); }
.persona { background: var(--card); border: 1px solid var(--line); border-radius: 8px; padding: 10px 14px; margin: 0 0 10px; }
.persona.pending { border: 2px solid var(--pend); background: var(--pend-bg); }
.persona p, .persona ul { margin: 2px 0 6px; }
.persona .psec { font-weight: 700; margin: 8px 0 0; font-size: .92em; }
.badge { font-size: .8em; padding: 1px 8px; border-radius: 10px; vertical-align: 1px; }
.b-pending { color: #fff; background: var(--pend); }
.b-ok { color: var(--ok); border: 1px solid var(--ok); }
.hint { color: var(--muted); font-size: .88em; }
table { width: 100%; border-collapse: collapse; background: var(--card); }
th, td { text-align: left; vertical-align: top; padding: 5px 8px; border-bottom: 1px solid var(--line); }
th { font-size: .85em; color: var(--muted); font-weight: 600; }
tr.group td { font-weight: 700; font-size: .88em; color: var(--muted); background: var(--bg); padding-top: 10px; }
tr.marked td { background: var(--chg-bg); }
tr.marked.added td { background: var(--add-bg); }
td.mk { width: 4.6em; }
td.id { white-space: nowrap; }
.st { font-weight: 600; white-space: nowrap; }
.st-failed { color: var(--pend); }
.st-manual { color: var(--chg); }
.st-passed { color: var(--ok); }
.st-undetailed, .st-pending { color: var(--muted); }
.cnt, .dep { color: var(--muted); font-size: .88em; white-space: nowrap; }
"#;

/// 台本 `script` を、`base` と比べた 1 枚の HTML にする。
pub fn render_page(script: &Script, base: Base<'_>, meta: &PageMeta<'_>) -> String {
    let report = status_report(script);
    let views: BTreeMap<&str, &ScenarioView> = report.scenarios.iter().map(|v| (v.id.as_str(), v)).collect();
    let since = escape_html(meta.since);

    let entries: Vec<DiffEntry> = match &base {
        Base::Script(b) => diff(b, script),
        Base::Unavailable(_) => Vec::new(),
    };
    let mut marks: BTreeMap<String, &'static str> = BTreeMap::new();
    for d in &entries {
        if let Some(m) = row_mark(d.kind) {
            // 追加・見送りなどの移り変わりを、ただの変更より優先する。
            let keep = marks.get(&d.id).is_some_and(|old| *old != "変更");
            if !keep {
                marks.insert(d.id.clone(), m);
            }
        }
    }
    let scenario_changes = entries
        .iter()
        .filter(|d| !matches!(d.kind, DiffKind::PersonaAdded | DiffKind::PersonaChanged | DiffKind::SpikeAdded | DiffKind::SpikeChanged))
        .map(|d| d.id.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .len();

    let mut pending: Vec<(&Persona, ApprovalStatus)> = Vec::new();
    let mut approved: Vec<&Persona> = Vec::new();
    for p in &script.personas {
        match approval_status(script, &p.id) {
            ApprovalStatus::Approved => approved.push(p),
            a => pending.push((p, a)),
        }
    }
    let active: Vec<&ScenarioEntry> = script.active_scenarios().collect();
    let declined: Vec<&ScenarioEntry> = script.scenarios.iter().filter(|e| e.declined).collect();
    let count_status = |s: Status| active.iter().filter(|e| views.get(e.id.as_str()).is_some_and(|v| v.status == s)).count();

    let mut h = String::new();
    h.push_str("<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n");
    h.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(h, "<title>{} — 台本</title>", escape_html(&script.title()));
    let _ = writeln!(h, "<style>{STYLE}</style>\n</head>\n<body>");

    // 見出しと要点
    let _ = writeln!(h, "<h1>{} の台本</h1>", escape_html(&script.title()));
    let _ = writeln!(
        h,
        "<p class=\"meta\">比べた版: <code>{since}</code> ／ 作った時刻: {} ／ このページは見るだけです。承認や記録はターミナルで行います。</p>",
        escape_html(meta.generated_at)
    );
    let _ = writeln!(
        h,
        "<p class=\"summary\">要点: 承認待ちのペルソナ <b>{}</b> 人 ／ 前回から足した・変えた・見送ったシナリオ <b>{}</b> 本 ／ 止まっている <b>{}</b> 本 ／ 人の確認待ち <b>{}</b> 本</p>",
        pending.len(),
        scenario_changes,
        count_status(Status::Failed),
        count_status(Status::ReadyForManual)
    );

    // 前回からの変更
    let _ = writeln!(h, "<h2>前回からの変更（{since} と比べて）</h2>");
    match &base {
        Base::Unavailable(msg) => {
            let _ = writeln!(h, "<p class=\"none\">比べる版 <code>{since}</code> を読めなかったので、比べていません（{}）。</p>", escape_html(msg));
        }
        Base::Script(_) if entries.is_empty() => {
            let _ = writeln!(h, "<p class=\"none\">変更なし（{since} と比べて）</p>");
        }
        Base::Script(_) => {
            h.push_str("<ul class=\"changes\">\n");
            for d in &entries {
                h.push_str(&change_item(d, script));
            }
            h.push_str("</ul>\n");
        }
    }

    // 承認待ちのペルソナ
    let _ = writeln!(h, "<h2>承認待ちのペルソナ（{} 人）</h2>", pending.len());
    if pending.is_empty() {
        h.push_str("<p class=\"none\">承認を待っているペルソナはいません。</p>\n");
    }
    for (p, a) in &pending {
        h.push_str(&persona_card(script, p, *a));
    }

    // シナリオ（稼働中）
    let _ = writeln!(h, "<h2>シナリオ（稼働中 {} 本）</h2>", active.len());
    if active.is_empty() {
        h.push_str("<p class=\"none\">稼働中のシナリオはありません。</p>\n");
    } else {
        h.push_str("<table class=\"scenarios\">\n<tr><th>印</th><th>シナリオ</th><th>優先度</th><th>ペルソナ</th><th>説明</th><th>進み具合</th></tr>\n");
        let mut group: Option<&str> = None;
        for e in &active {
            if e.group.as_deref() != group {
                group = e.group.as_deref();
                if let Some(g) = group {
                    let _ = writeln!(h, "<tr class=\"group\"><td colspan=\"6\">{}</td></tr>", escape_html(g));
                }
            }
            let mark = marks.get(&e.id).copied();
            let class = match mark {
                Some("追加") | Some("戻した") => " class=\"marked added\"",
                Some(_) => " class=\"marked\"",
                None => "",
            };
            let _ = writeln!(
                h,
                "<tr{class}><td class=\"mk\">{}</td><td class=\"id\"><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                mark_cell(&marks, &e.id),
                escape_html(&e.id),
                e.priority.map(|p| p.to_string()).unwrap_or_default(),
                escape_html(&personas_text(&e.personas)),
                escape_html(&e.summary),
                progress_cell(views.get(e.id.as_str()).copied())
            );
        }
        h.push_str("</table>\n");
    }

    // 見送り
    let _ = writeln!(h, "<h3 class=\"declined\">見送り（{} 本）</h3>", declined.len());
    if declined.is_empty() {
        h.push_str("<p class=\"none\">見送ったシナリオはありません。</p>\n");
    } else {
        h.push_str("<table class=\"declined\">\n<tr><th>印</th><th>シナリオ</th><th>優先度</th><th>ペルソナ</th><th>説明</th><th>理由</th></tr>\n");
        for e in &declined {
            let _ = writeln!(
                h,
                "<tr><td class=\"mk\">{}</td><td class=\"id\"><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td class=\"reason\">{}</td></tr>",
                mark_cell(&marks, &e.id),
                escape_html(&e.id),
                e.priority.map(|p| p.to_string()).unwrap_or_default(),
                escape_html(&personas_text(&e.personas)),
                escape_html(&e.summary),
                escape_html(e.reason.as_deref().unwrap_or("（理由なし）"))
            );
        }
        h.push_str("</table>\n");
    }

    // 承認済みのペルソナ
    let _ = writeln!(h, "<h2>承認済みのペルソナ（{} 人）</h2>", approved.len());
    if approved.is_empty() {
        h.push_str("<p class=\"none\">承認済みのペルソナはいません。</p>\n");
    }
    for p in &approved {
        h.push_str(&persona_card(script, p, ApprovalStatus::Approved));
    }

    h.push_str("</body>\n</html>\n");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::MemSource;

    fn load(scenarios: &str) -> Project {
        let mut mem = MemSource::default();
        mem.insert("daihon/spec.md", "---\ndaihon: 2\nproject: demo\n---\n\n## 目的\n- 試す\n");
        mem.insert("daihon/personas/solo.md", "---\nid: solo\nname: ひとり\n---\n\n## 人物像\nひとりで作る人。\n\n## 前提知識\n- git\n");
        mem.insert("daihon/scenarios.md", scenarios);
        Project::load(&mem).unwrap()
    }

    fn meta() -> PageMeta<'static> {
        PageMeta { since: "HEAD", generated_at: "2026-12-02 00:00:00" }
    }

    #[test]
    fn page_is_self_contained_and_view_only() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: <試す> & 見る\n\n## 見送り\n- `c-d`: 共有する\n  - reason: 使う人がいない\n");
        let html = render_page(&p.script, Base::Script(&p.script), &meta());
        assert!(html.starts_with("<!doctype html>"));
        let lower = html.to_lowercase();
        for bad in ["http://", "https://", "<form", "<button", "<script", "<link"] {
            assert!(!lower.contains(bad), "{bad} が入っている");
        }
        assert!(html.contains("&lt;試す&gt; &amp; 見る"));
        assert!(html.contains("変更なし（HEAD と比べて）"));
        assert!(html.contains("使う人がいない"));
        // 承認していないペルソナは承認待ちに、定義つきで出る
        let pend = html.find("承認待ちのペルソナ（1 人）").unwrap();
        let def = html.find("ひとりで作る人。").unwrap();
        let ok = html.find("承認済みのペルソナ（0 人）").unwrap();
        assert!(pend < def && def < ok);
    }

    #[test]
    fn changes_are_listed_and_rows_marked() {
        let old = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n- `x-y` [P2] @solo: 片づける\n");
        let new = load("## シナリオ\n- `a-b` [P1] @solo: よく試す\n- `n-m` [P3] @solo: 足す\n\n## 見送り\n- `x-y` [P2] @solo: 片づける\n  - reason: 要らない\n");
        let html = render_page(&new.script, Base::Script(&old.script), &meta());
        let changes = &html[html.find("<h2>前回からの変更").unwrap()..html.find("<h2>承認待ちのペルソナ").unwrap()];
        assert!(changes.contains("追加</span> <code>n-m</code>"));
        assert!(changes.contains("変更</span> <code>a-b</code>: 説明 「試す」 → 「よく試す」"));
        assert!(changes.contains("見送り</span> <code>x-y</code>") && changes.contains("理由: 要らない"));
        let rows = &html[html.find("<table class=\"scenarios\">").unwrap()..];
        let row = |id: &str| rows.lines().find(|l| l.contains(&format!("<code>{id}</code>"))).unwrap().to_string();
        assert!(row("n-m").contains(">追加<"));
        assert!(row("a-b").contains(">変更<"));
    }

    #[test]
    fn unavailable_base_is_noted() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let html = render_page(&p.script, Base::Unavailable("git の管理下にない".into()), &meta());
        assert!(html.contains("比べていません"));
        assert!(!html.contains("class=\"mark"));
    }
}
