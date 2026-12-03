//! 台本を 1 枚の HTML にする（ブラウザで見るためのページ）。
//!
//! 構成はオーナーが置いた見本（Gekidan の `docs/design/viewer-mock.html`）に沿う。上から順に:
//! 1. あなたがやること（件数つき）: 判断（落ちた人の確認・条件つき可／不可／期限切れの先行調査・詰まりの知らせ）、
//!    承認（承認待ちのペルソナ）、人の確認（結果のない人の確認と土台の確認）。空になれば今日の確認は終わり
//! 2. 前回見たときからの変更（既定は、前回ページを見た回の最後に出した時点と比べる。`--since` なら、その版と比べる）。
//!    足した・変えた・見送ったシナリオと、状態の変化（先行調査の結果・落ちた確認）を、commit していない変更も含めて出す
//! 3. 進み具合（1 本のバーと状態ごとの数）
//! 4. シナリオ（状態ごと: 手が要る → 作業中 → まだ → 通った。通ったものは畳む。部品ごと・優先度ごとにも切り替えられる）。
//!    各行は日本語の説明が主役で、開くと要件とチェックごとの結果と根拠が見える。見送りは理由つきで別に出す
//! 5. ペルソナ（承認待ちを上に。人物像と我慢できないことを上に出し、残りは開いて読む。承認したときから変わった見出しに印）
//!
//! ページは 1 枚で完結する（CSS とスクリプトは埋め込み、外部の URL を読み込まない）。
//! - 書き出したページ（合言葉なし）には記録のボタンが無く、記録のコマンド（`daihon approve persona …`・`daihon check …`）を添える
//! - `--serve` で出すページ（合言葉あり）には、承認と人の確認を記録するボタンを付ける。送り先は同じサーバの `/record` で、
//!   受け付けるのは [`crate::viewserve`]（合言葉の確かめと状態の書き込み）
//!
//! `daihon view` と Kantoku のアプリの両方から [`build_page`]・[`render_page`]・[`page_from_root`] を呼ぶ。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use crate::common::persona_hash;
use crate::derive::{
    ApprovalStatus, CheckStatus, CheckView, ConditionalGuide, ScenarioView, SpikeStatus, SpikeView, Status, StatusReport, approval_status,
    linked_go_reason, spike_go_command, status_report,
};
use crate::diff::{DiffEntry, DiffKind, diff};
use crate::project::{CoreError, CoreResult, Project};
use crate::script::{Dependency, Mode, Persona, ScenarioEntry, Script, Version};
use crate::state::{By, Record, RecordState};
use crate::visit::{DEFAULT_VISIT_GAP, VisitBase, remembered_snapshots, take_visit};

/// 比べる版を省いたときの既定（見た回を記録しないとき）。
pub const DEFAULT_SINCE: &str = "HEAD";

/// 記録の送り先（`--serve` のときのフォームの `action`）。
pub const RECORD_PATH: &str = "/record";

/// 比べる相手。
pub enum Base<'a> {
    /// 比べる版の台本（その時点に台本がなければ空の台本）。
    Script(&'a Script),
    /// 比べる版を読めなかった（git の管理下にない、など）。理由を添える。
    Unavailable(String),
    /// 前回ページを見た回の最後に出した時点の台本。
    LastVisit { script: &'a Script, seen_at: &'a str },
    /// はじめて開いた（比べる相手が無い）。
    FirstVisit,
}

/// ページを作るときの付記。
pub struct PageMeta<'a> {
    /// 比べる版の名前（`HEAD`・`HEAD~1` など）。見た回と比べるときは使わない。
    pub since: &'a str,
    /// 作った時刻（表示用の文字列）。
    pub generated_at: &'a str,
    /// 記録の合言葉。`Some` のときだけ記録のボタンを付ける（`--serve`）。`None` なら記録のコマンドを添える。
    pub token: Option<&'a str>,
    /// 承認したときのペルソナのファイル（ペルソナ ID → 中身）。書き換わったペルソナの、変わった見出しに印を付けるのに使う。
    pub approved_personas: BTreeMap<String, String>,
}

impl<'a> PageMeta<'a> {
    pub fn new(since: &'a str, generated_at: &'a str) -> Self {
        Self { since, generated_at, token: None, approved_personas: BTreeMap::new() }
    }
}

/// [`build_page`] の指定。
#[derive(Debug, Clone)]
pub struct PageOptions {
    /// 比べる版（git の ref）。`None` なら、見た回を記録するときは前回見た時点と、しないときは HEAD と比べる。
    pub since: Option<String>,
    /// 見た回を区切る間（既定 30 分）。
    pub visit_gap: Duration,
    /// 見た時点を手元の `.daihon/` に記録するか（`daihon view` は記録する）。
    pub record_visit: bool,
    /// 記録の合言葉（`--serve`）。`None` なら記録のボタンを付けない。
    pub token: Option<String>,
}

impl Default for PageOptions {
    fn default() -> Self {
        Self { since: None, visit_gap: DEFAULT_VISIT_GAP, record_visit: false, token: None }
    }
}

fn now_label() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 承認したときのペルソナの中身を探す（承認の後に書き換わったペルソナだけ）。
///
/// 承認の記録にはハッシュしか無いので、手元の見た時点の写しと git の履歴から、ハッシュが合う版を探す。見つからなければ入れない。
pub fn approved_persona_texts(root: &Path, script: &Script) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let changed: Vec<&Persona> =
        script.personas.iter().filter(|p| approval_status(script, &p.id) == ApprovalStatus::Changed).collect();
    if changed.is_empty() {
        return out;
    }
    let snaps = remembered_snapshots(root);
    for p in changed {
        let Some(want) = script.state.approvals.personas.get(&p.id).map(|a| a.hash.clone()) else { continue };
        if let Some(text) = snaps.iter().filter_map(|s| s.get(&p.path)).find(|t| persona_hash(t) == want) {
            out.insert(p.id.clone(), text.clone());
            continue;
        }
        if let Some(text) = crate::git::find_file_version(root, &p.path, 50, |t| persona_hash(t) == want) {
            out.insert(p.id.clone(), text);
        }
    }
    out
}

/// `root`（リポジトリのルート）の v2 の台本を読み、`opts` のとおりに比べたページを作る。
///
/// - `opts.since` を指定したら、その版と比べる（読めなければエラー）
/// - 指定がなく `opts.record_visit` なら、見た時点を `.daihon/` に記録し、前回ページを見た回の最後に出した時点と比べる
///   （はじめてなら比べる相手が無いと出す）
/// - どちらでもなければ HEAD と比べる（読めなければ比べずに作り、そのことを書く）
pub fn build_page(root: &Path, opts: &PageOptions) -> CoreResult<String> {
    let project = Project::open(root)?;
    if project.version() != Version::V2 {
        return Err(CoreError::Invalid("ページにできるのは v2 の台本だけです".into()));
    }
    let dir = project.script.dir.clone();
    let generated_at = now_label();
    let approved = approved_persona_texts(root, &project.script);
    let rev_owned = opts.since.clone().unwrap_or_else(|| DEFAULT_SINCE.to_string());
    let mut meta = PageMeta::new(&rev_owned, &generated_at);
    meta.token = opts.token.as_deref();
    meta.approved_personas = approved;

    if let Some(rev) = &opts.since {
        let base = Project::at_git_rev(root, rev, &dir)?;
        if opts.record_visit {
            take_visit(root, &dir, opts.visit_gap)?;
        }
        return Ok(render_page(&project.script, Base::Script(&base.script), &meta));
    }
    if opts.record_visit {
        return Ok(match take_visit(root, &dir, opts.visit_gap)? {
            VisitBase::First => render_page(&project.script, Base::FirstVisit, &meta),
            VisitBase::Previous { seen_at, files } => {
                let base = Project::load_v2_or_empty(&files, &dir);
                render_page(&project.script, Base::LastVisit { script: &base.script, seen_at: &seen_at }, &meta)
            }
        });
    }
    Ok(match Project::at_git_rev(root, DEFAULT_SINCE, &dir) {
        Ok(p) => render_page(&project.script, Base::Script(&p.script), &meta),
        Err(e) => render_page(&project.script, Base::Unavailable(e.to_string()), &meta),
    })
}

/// `root` の v2 の台本を、`since` の版（省くと HEAD）と比べたページにする（見た時点は記録しない。記録のボタンも無い）。
///
/// - `since` が `None` なら [`DEFAULT_SINCE`]（HEAD）と比べる。HEAD を読めない（git の管理下にない・まだコミットがない）ときは、
///   比べずにページを作り、そのことをページに書く。
/// - `since` を指定したのに読めないときはエラー。
pub fn page_from_root(root: &Path, since: Option<&str>) -> CoreResult<String> {
    build_page(root, &PageOptions { since: since.map(str::to_string), ..PageOptions::default() })
}

// ---------------------------------------------------------------------------
// 小さな道具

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

/// 台本の 1 行の文を HTML にする（逃がしたうえで、`` `…` `` を `<code>` にする）。
fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut parts = s.split('`');
    if let Some(first) = parts.next() {
        out.push_str(&escape_html(first));
    }
    let rest: Vec<&str> = parts.collect();
    // 閉じていない `` ` `` はそのまま文字として出す。
    let pairs = rest.len() / 2 * 2;
    for (i, p) in rest.iter().enumerate() {
        if i < pairs {
            if i % 2 == 0 {
                let _ = write!(out, "<code>{}</code>", escape_html(p));
            } else {
                out.push_str(&escape_html(p));
            }
        } else {
            let _ = write!(out, "`{}", escape_html(p));
        }
    }
    out
}

/// シェルに渡す引数を単引用符で囲む（中の単引用符は逃がす）。
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// シナリオの行にペルソナを添えるか。台本のペルソナが 2 人以上のときだけ添え、1 人のときは添えない。
fn show_personas(script: &Script) -> bool {
    script.personas.len() >= 2
}

fn personas_text(ids: &[String]) -> String {
    ids.iter().map(|p| format!("@{p}")).collect::<Vec<_>>().join(" ")
}

fn or_none(s: &str) -> &str {
    if s.is_empty() { "（なし）" } else { s }
}

/// チェックの文を「すること」と「期待」に分ける（`→` の前と後ろ）。
fn split_check(text: &str) -> (&str, Option<&str>) {
    match text.split_once('→') {
        Some((op, exp)) => (op.trim(), Some(exp.trim())),
        None => (text.trim(), None),
    }
}

/// 記録の日時を短く（`12/2 3:31`）。読めなければそのまま。
fn short_time(at: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(at) {
        Ok(t) => t.format("%-m/%-d %-H:%M").to_string(),
        Err(_) => at.to_string(),
    }
}

/// 人の確認が落ちているか。
fn human_failed(v: &ScenarioView) -> bool {
    v.steps.iter().flat_map(|s| s.checks.iter()).any(|c| {
        c.mode == Mode::Manual && c.status == CheckStatus::Failed && c.record.as_ref().is_some_and(|r| r.by == By::Human)
    })
}

/// このシナリオを指す、未仕分けの詰まりの知らせがあるか。
fn has_stuck(script: &Script, id: &str) -> bool {
    crate::derive::untriaged_findings(script)
        .into_iter()
        .any(|f| f.kind == "stuck" && f.scenario.as_deref() == Some(id))
}

/// 先行調査の結果待ちか（人の確認も土台の確認も、まだできない）。
fn waits_spike(v: &ScenarioView) -> bool {
    v.blocked_by.iter().any(|d| matches!(d, Dependency::Spike(_)))
}

/// 状態のまとまり（状態ごとの並び）。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Bucket {
    /// 手が要る（止まっている・人の確認待ち）
    Need,
    /// 作業中
    Work,
    /// まだ（未検証・詳細なし）
    Todo,
    /// 通った
    Done,
}

impl Bucket {
    /// シナリオの状態のまとまり。「手が要る」は、人の確認待ち・人の確認が落ちた・
    /// 詰まりの知らせ（未仕分けの `kind: stuck` の発見）が出たシナリオだけ。
    /// 自動のチェックが落ちているだけのシナリオは修正ループが直せるので「作業中」に入れる。
    fn of(script: &Script, v: &ScenarioView) -> Bucket {
        if v.status != Status::Declined && has_stuck(script, &v.id) {
            return Bucket::Need;
        }
        match v.status {
            Status::ReadyForManual => Bucket::Need,
            Status::Failed if human_failed(v) => Bucket::Need,
            Status::Failed | Status::InProgress => Bucket::Work,
            Status::Passed => Bucket::Done,
            Status::Pending | Status::Undetailed | Status::Declined => Bucket::Todo,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Bucket::Need => "need",
            Bucket::Work => "work",
            Bucket::Todo => "todo",
            Bucket::Done => "done",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Bucket::Need => "手が要る",
            Bucket::Work => "作業中",
            Bucket::Todo => "まだ",
            Bucket::Done => "通った",
        }
    }
    fn color(self) -> &'static str {
        match self {
            Bucket::Need => "var(--accent)",
            Bucket::Work => "var(--work)",
            Bucket::Todo => "#b8b5aa",
            Bucket::Done => "var(--ok)",
        }
    }
}

// ---------------------------------------------------------------------------
// 前回からの変更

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
        "追加" | "戻した" => "t-add",
        "変更" => "t-chg",
        _ => "t-dec",
    }
}

fn mark_tag(marks: &BTreeMap<String, &'static str>, id: &str) -> String {
    match marks.get(id) {
        Some(m) => format!(" <span class=\"tag {}\">{m}</span>", mark_class(m)),
        None => String::new(),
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

/// 変更の一覧の 1 件。
fn change_item(d: &DiffEntry, script: &Script) -> String {
    let id = escape_html(&d.id);
    let entry = script.scenario(&d.id);
    let desc = |fallback: &str| -> String {
        match entry {
            Some(e) => inline(&e.summary),
            None => escape_html(fallback),
        }
    };
    let sub = |extra: &str| -> String {
        let mut parts = vec![id.clone()];
        if let Some(e) = entry {
            if let Some(p) = e.priority {
                parts.push(p.to_string());
            }
            if show_personas(script) && !e.personas.is_empty() {
                parts.push(escape_html(&personas_text(&e.personas)));
            }
        }
        if !extra.is_empty() {
            parts.push(extra.to_string());
        }
        parts.join(" · ")
    };
    let (tag, class, main, subline) = match d.kind {
        DiffKind::Added => ("追加", "t-add", desc(""), sub("")),
        DiffKind::Revived => ("戻した", "t-add", desc(""), sub("見送りから戻した")),
        DiffKind::Removed => ("削除", "t-dec", escape_html(d.row.as_deref().unwrap_or("一覧から消した")), sub("一覧から消した")),
        DiffKind::Declined => (
            "見送り",
            "t-dec",
            desc(""),
            sub(&format!("理由: {}", escape_html(or_none(d.reason.as_deref().unwrap_or(""))))),
        ),
        DiffKind::Changed => (
            "変更",
            "t-chg",
            desc(""),
            sub(&d
                .fields
                .iter()
                .map(|(f, a, b)| format!("{} 「{}」 → 「{}」", field_label(f), escape_html(or_none(a)), escape_html(or_none(b))))
                .collect::<Vec<_>>()
                .join("、")),
        ),
        DiffKind::Detailed => ("変更", "t-chg", desc(""), sub("詳細（要件と手順）を書いた")),
        DiffKind::StepsChanged => {
            let pick = |prefix: char| d.checks.iter().filter(|c| c.starts_with(prefix)).map(|c| c[1..].to_string()).collect::<Vec<_>>();
            let mut parts = Vec::new();
            for (prefix, label) in [('+', "チェック追加"), ('~', "チェック変更"), ('-', "チェック削除")] {
                let ids = pick(prefix);
                if !ids.is_empty() {
                    parts.push(format!("{label} {}", escape_html(&ids.join(", "))));
                }
            }
            ("変更", "t-chg", desc(""), sub(&format!("手順の {}", parts.join("、"))))
        }
        DiffKind::PersonaAdded => {
            let name = script.persona(&d.id).map(|p| p.name.clone()).unwrap_or_default();
            ("ペルソナ追加", "t-add", format!("ペルソナ「{}」", escape_html(&name)), format!("@{id}"))
        }
        DiffKind::PersonaChanged => {
            let name = script.persona(&d.id).map(|p| p.name.clone()).unwrap_or_default();
            ("ペルソナ変更", "t-chg", format!("ペルソナ「{}」の中身が変わった（承認し直す）", escape_html(&name)), format!("@{id}"))
        }
        DiffKind::SpikeAdded | DiffKind::SpikeChanged => {
            let q = script.spike(&d.id).map(|s| s.question.clone()).unwrap_or_default();
            let what = if d.kind == DiffKind::SpikeAdded { "足した" } else { "問いか合格条件が変わった" };
            ("先行調査", "t-spike", format!("「{}」", inline(&q)), format!("{id} · {what}"))
        }
    };
    format!("<div class=\"change\"><span class=\"tag {class}\">{tag}</span><div>{main}<div class=\"sc-sub\">{subline}</div></div></div>\n")
}

/// 状態の変化（比べる相手から見て、新しく落ちた確認と、新しい先行調査の結果）。
enum StateChange<'a> {
    CheckFailed { scenario: &'a str, check: &'a str, foundation: bool, record: &'a Record },
    Spike { id: &'a str, record: &'a crate::state::SpikeRecord },
}

fn state_changes<'a>(base: &Script, cur: &'a Script) -> Vec<StateChange<'a>> {
    let mut out = Vec::new();
    for e in cur.active_scenarios() {
        let Some(st) = cur.state.scenarios.get(&e.id) else { continue };
        let old = base.state.scenarios.get(&e.id);
        for (cid, entry) in &st.checks {
            let old_entry = old.and_then(|o| o.checks.get(cid));
            for (foundation, rec, old_rec) in [
                (false, entry.result.as_ref(), old_entry.and_then(|o| o.result.as_ref())),
                (true, entry.foundation.as_ref(), old_entry.and_then(|o| o.foundation.as_ref())),
            ] {
                if let Some(r) = rec
                    && r.state == RecordState::Failed
                    && old_rec != Some(r)
                {
                    out.push(StateChange::CheckFailed { scenario: &e.id, check: cid, foundation, record: r });
                }
            }
        }
    }
    for (id, st) in &cur.state.spikes {
        if base.state.spikes.get(id).map(|o| &o.current) != Some(&st.current) {
            out.push(StateChange::Spike { id, record: &st.current });
        }
    }
    out
}

fn state_change_item(c: &StateChange<'_>, script: &Script) -> String {
    match c {
        StateChange::CheckFailed { scenario, check, foundation, record } => {
            let desc = script.scenario(scenario).map(|e| inline(&e.summary)).unwrap_or_else(|| escape_html(scenario));
            let what = if *foundation { "土台の確認が落ちた" } else { "確認が落ちた" };
            let reason = record.evidence.summary.as_deref().map(|s| format!(" · 理由: {}", inline(s))).unwrap_or_default();
            format!(
                "<div class=\"change\"><span class=\"tag t-fail\">落ちた</span><div>「{desc}」の{what}<div class=\"sc-sub\">{} · {} · {}{reason}</div></div></div>\n",
                escape_html(scenario),
                escape_html(check),
                record_basis(record)
            )
        }
        StateChange::Spike { id, record } => {
            let q = script.spike(id).map(|s| inline(&s.question)).unwrap_or_default();
            let cond = record.conditions.as_deref().map(|s| format!(" · 条件: {}", inline(s))).unwrap_or_default();
            format!(
                "<div class=\"change\"><span class=\"tag t-spike\">先行調査</span><div>「{q}」の結果が出た: {}<div class=\"sc-sub\">先行調査 {}{cond}</div></div></div>\n",
                record.result.label(),
                escape_html(id)
            )
        }
    }
}

// ---------------------------------------------------------------------------
// 記録のボタン（`--serve` のときだけ）

/// 記録のフォームを 1 つ作る。`fields` は隠し項目、`reason` が真なら理由の欄を付ける。
fn rec_form(token: &str, fields: &[(&str, &str)], label: &str, class: &str, reason: bool) -> String {
    let mut h = format!("<form class=\"rec\" method=\"post\" action=\"{RECORD_PATH}\">");
    let _ = write!(h, "<input type=\"hidden\" name=\"token\" value=\"{}\">", escape_html(token));
    for (k, v) in fields {
        let _ = write!(h, "<input type=\"hidden\" name=\"{}\" value=\"{}\">", escape_html(k), escape_html(v));
    }
    if reason {
        h.push_str("<input type=\"text\" name=\"reason\" class=\"reason\" placeholder=\"落ちた理由（1 行）\" required>");
    }
    let _ = write!(h, "<button type=\"submit\" class=\"btn {class}\">{}</button></form>", escape_html(label));
    h
}

/// 人の確認の「通った」「落ちた」のボタン。
fn check_forms(token: &str, scenario: &str, check: &str, foundation: bool) -> Vec<String> {
    let mut base: Vec<(&str, &str)> = vec![("scenario", scenario), ("check", check)];
    if foundation {
        base.push(("foundation", "1"));
    }
    let with = |what: &'static str| {
        let mut f = vec![("do", what)];
        f.extend(base.iter().copied());
        f
    };
    vec![rec_form(token, &with("pass"), "通った", "ok", false), rec_form(token, &with("fail"), "落ちた", "bad", true)]
}

/// 条件つき可の先行調査の「可に上げる」のボタン（根拠を 1 行書く欄つき）。`prefill` は欄に入れておく根拠。
fn spike_go_form(token: &str, spike: &str, prefill: Option<&str>) -> String {
    let mut h = format!("<form class=\"rec\" method=\"post\" action=\"{RECORD_PATH}\">");
    let _ = write!(h, "<input type=\"hidden\" name=\"token\" value=\"{}\">", escape_html(token));
    h.push_str("<input type=\"hidden\" name=\"do\" value=\"spike-go\">");
    let _ = write!(h, "<input type=\"hidden\" name=\"spike\" value=\"{}\">", escape_html(spike));
    let value = prefill.map(|v| format!(" value=\"{}\"", escape_html(v))).unwrap_or_default();
    let _ = write!(
        h,
        "<input type=\"text\" name=\"reason\" class=\"reason\" placeholder=\"条件が満たされた根拠（1 行）\"{value} required>"
    );
    h.push_str("<button type=\"submit\" class=\"btn ok\">可に上げる</button></form>");
    h
}

/// 人の確認のカードに添える「この 1 回で済むもの」（土台の確認と、つながった先行調査の残りの条件）。
fn also_done_line(report: &StatusReport, c: &CheckView) -> Option<String> {
    let mut parts = Vec::new();
    if c.is_foundation && c.foundation_confirmed == Some(false) {
        parts.push("土台の確認（通ったと記録すれば、土台の確認も製品で済む）".to_string());
    }
    for s in c.spikes.iter().filter_map(|id| report.spikes.iter().find(|s| &s.id == id)) {
        if !matches!(s.conditional_guide(), Some(ConditionalGuide::Waiting(_))) {
            continue;
        }
        let cond = s.conditions.as_deref().map(|c| format!("（{}）", inline(c))).unwrap_or_default();
        parts.push(format!(
            "先行調査 {}「{}」の残りの条件{cond}。通ったと記録すれば、先行調査も可に上がる",
            escape_html(&s.id),
            inline(&s.question)
        ));
    }
    (!parts.is_empty()).then(|| format!("<b>この 1 回で済むもの：</b>{}", parts.join(" / ")))
}

/// 条件つき可の先行調査の「判断」のカード。つながった人の確認がまだなら `None`（その人の確認に添える）。
fn conditional_spike_task(script: &Script, s: &SpikeView, token: Option<&str>) -> Option<Task> {
    let guide = s.conditional_guide()?;
    let cond = inline(s.conditions.as_deref().unwrap_or("（書かれていない）"));
    let mut body = vec![format!("結果は <b>条件つき可</b>。条件：{cond}")];
    if !s.scenarios.is_empty() {
        body.push(format!("影響するシナリオ：{}", scenario_names(script, &s.scenarios)));
    }
    match guide {
        ConditionalGuide::Waiting(_) => None,
        ConditionalGuide::Unlinked => {
            if token.is_some() {
                body.push("条件が満たされたら、根拠を 1 行書いて「可に上げる」を押してください".into());
            } else {
                body.push("条件が満たされたら、根拠を 1 行つけて可に上げます".into());
            }
            let mut t = Task::new(
                "判断",
                format!("先行調査「{}」が条件つき可", inline(&s.question)),
                format!("先行調査 {} · 条件つき可", escape_html(&s.id)),
                body,
            );
            t.commands.push(("条件が満たされたら可に上げる".into(), spike_go_command(&s.id, "<根拠>")));
            if let Some(tok) = token {
                t.buttons.push(spike_go_form(tok, &s.id, None));
                t.later = true;
            }
            t.consult.push(("Sakka と相談するとき".into(), format!("sakka consult --spike {}", s.id)));
            Some(t)
        }
        ConditionalGuide::Confirmed(link) => {
            let at = link.passed_at.as_deref().filter(|a| !a.is_empty()).map(|a| format!("（{}）", short_time(a))).unwrap_or_default();
            body.push(format!(
                "残りの条件は {} の {} でもう確かめました（あなたが実機で通した記録{at}）。その記録を根拠に可に上げます",
                escape_html(&link.scenario),
                escape_html(&link.check)
            ));
            let reason = linked_go_reason(&link.scenario, &link.check);
            let mut t = Task::new(
                "判断",
                format!("先行調査「{}」の残りの条件は確かめ済み", inline(&s.question)),
                format!("先行調査 {} · 条件つき可", escape_html(&s.id)),
                body,
            );
            t.commands.push(("可に上げる".into(), spike_go_command(&s.id, &reason)));
            if let Some(tok) = token {
                t.buttons.push(spike_go_form(tok, &s.id, Some(&reason)));
                t.later = true;
            }
            Some(t)
        }
    }
}

fn scenario_names(script: &Script, ids: &[String]) -> String {
    ids.iter()
        .map(|id| match script.scenario(id) {
            Some(e) => format!("「{}」", inline(&e.summary)),
            None => escape_html(id),
        })
        .collect::<Vec<_>>()
        .join("、")
}

fn approve_form(token: &str, persona: &str) -> String {
    rec_form(token, &[("do", "approve"), ("persona", persona)], "承認する", "ok", false)
}

// ---------------------------------------------------------------------------
// あなたがやること

/// あなたがやることの 1 件。
struct Task {
    /// `判断`・`承認`・`人の確認`
    kind: &'static str,
    title: String,
    /// 小さく添える ID など（HTML）。
    sub: String,
    /// 本文の行（HTML。1 行ずつ別の段落にする）。
    body: Vec<String>,
    /// 記録のコマンド（素の文字列）。ボタンを付けるとき（`--serve`）は出さない。
    commands: Vec<(String, String)>,
    /// 相談のコマンド（`sakka consult …`）。いつも出す。
    consult: Vec<(String, String)>,
    /// 記録のボタン（HTML）。
    buttons: Vec<String>,
    /// 「あとで」のボタン（何も記録せず、この項目を畳むだけ）を付けるか。
    later: bool,
}

impl Task {
    fn new(kind: &'static str, title: String, sub: String, body: Vec<String>) -> Self {
        Self { kind, title, sub, body, commands: Vec::new(), consult: Vec::new(), buttons: Vec::new(), later: false }
    }

    fn render(&self, serve: bool) -> String {
        let class = match self.kind {
            "承認" => "k-persona",
            "人の確認" => "k-manual",
            _ => "k-decide",
        };
        let mut h = String::new();
        h.push_str("<div class=\"task\">\n");
        let _ = writeln!(h, "<div><span class=\"task-kind {class}\">{}</span><span class=\"task-title\">{}</span></div>", self.kind, self.title);
        if !self.sub.is_empty() {
            let _ = writeln!(h, "<div class=\"sc-sub\">{}</div>", self.sub);
        }
        for b in &self.body {
            let _ = writeln!(h, "<div class=\"task-body\">{b}</div>");
        }
        if serve && (!self.buttons.is_empty() || self.later) {
            h.push_str("<div class=\"actions\">");
            for b in &self.buttons {
                h.push_str(b);
            }
            if self.later {
                h.push_str("<button type=\"button\" class=\"btn later\" data-later=\"1\">あとで</button>");
            }
            h.push_str("</div>\n");
        }
        if !serve {
            for (label, cmd) in &self.commands {
                let _ = writeln!(h, "<div class=\"cmd\">{}: <code>{}</code></div>", escape_html(label), escape_html(cmd));
            }
        }
        for (label, cmd) in &self.consult {
            let _ = writeln!(h, "<div class=\"cmd\">{}: <code>{}</code></div>", escape_html(label), escape_html(cmd));
        }
        h.push_str("</div>\n");
        h
    }
}

/// 落ちた人の確認について、落ちたあとに「作り直しを頼む」で置いた発見があるか。
fn redo_requested(script: &Script, scenario: &str, check: &str, failed_at: Option<&str>) -> Option<String> {
    let failed = failed_at.and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok());
    script
        .state
        .findings
        .iter()
        .filter(|f| f.from == crate::state::FindingFrom::Human)
        .filter(|f| f.scenario.as_deref() == Some(scenario) && f.check.as_deref() == Some(check))
        .filter(|f| match (failed, chrono::DateTime::parse_from_rfc3339(&f.at).ok()) {
            (Some(a), Some(b)) => b >= a,
            _ => true,
        })
        .map(|f| f.id.clone())
        .next_back()
}

/// 「すること」「期待」の 2 行。
fn op_exp_lines(text: &str) -> Vec<String> {
    let (op, exp) = split_check(text);
    let mut v = vec![format!("<b>すること：</b>{}", inline(op))];
    if let Some(exp) = exp {
        v.push(format!("<b>期待：</b>{}", inline(exp)));
    }
    v
}

fn collect_tasks(script: &Script, report: &StatusReport, token: Option<&str>) -> Vec<Task> {
    let views = &report.scenarios;
    let report_spikes = &report.spikes;
    let mut decide = Vec::new();
    let mut approve = Vec::new();
    let mut manual = Vec::new();

    // 判断: 落ちた人の確認（「作り直しを頼む」を送ったものは、頼んだことを出すだけで、ここからは外す）
    for v in views.iter().filter(|v| v.status != Status::Declined) {
        for c in v.steps.iter().flat_map(|s| s.checks.iter()) {
            let human_fail = c.status == CheckStatus::Failed && c.record.as_ref().is_some_and(|r| r.by == By::Human);
            if c.mode == Mode::Manual && human_fail {
                let rec = c.record.as_ref();
                if redo_requested(script, &v.id, &c.id, rec.and_then(|r| r.at.as_deref())).is_some() {
                    continue;
                }
                let reason = rec.and_then(|r| r.evidence.summary.clone()).unwrap_or_default();
                let mut body = op_exp_lines(&c.text);
                if token.is_some() {
                    body.push(format!("あなたが「{}」と記録しました。<b>作り直しを頼みますか？</b>", escape_html(or_none(&reason))));
                } else {
                    body.push(format!("あなたが「{}」と記録しました。", escape_html(or_none(&reason))));
                    body.push("作り直しを頼むときは <code>daihon view --serve</code> のページで".into());
                }
                let mut t = Task::new(
                    "判断",
                    format!("「{}」の人の確認が落ちました", inline(&v.summary)),
                    format!("{} · {}", escape_html(&v.id), escape_html(&c.id)),
                    body,
                );
                t.commands.push(("通ったと記録し直すとき".into(), format!("daihon check {} {} --pass", v.id, c.id)));
                if let Some(tok) = token {
                    t.buttons.push(rec_form(tok, &[("do", "redo"), ("scenario", &v.id), ("check", &c.id)], "作り直しを頼む", "bad", false));
                    t.later = true;
                }
                decide.push(t);
            }
        }
    }
    // 判断: 条件つき可・不可・期限切れの先行調査。条件つき可は、条件が満たされたときに可に上げる手だて
    // （`--serve` ではボタン、`--out` では打ち方）も出す。人の確認につながっていて、その確認がまだなら
    // ここには出さず、その人の確認のカードに「この 1 回で済むもの」として添える。
    for s in report_spikes {
        if s.status == SpikeStatus::Conditional {
            if let Some(t) = conditional_spike_task(script, s, token) {
                decide.push(t);
            }
            continue;
        }
        let what = match s.status {
            SpikeStatus::NoGo => "不可",
            SpikeStatus::Open if s.overdue => "期限切れ",
            _ => continue,
        };
        let mut body = Vec::new();
        match s.status {
            SpikeStatus::NoGo => body.push("結果は <b>不可</b>。続け方（別の方式・範囲を縮める・見送る）を決めます".into()),
            _ => body.push(format!(
                "期限（{}）を過ぎても結果がありません。続行・別の方式・範囲を縮める、のどれにするかを決めます",
                escape_html(s.deadline.as_deref().unwrap_or(""))
            )),
        }
        if !s.scenarios.is_empty() {
            body.push(format!("影響するシナリオ：{}", scenario_names(script, &s.scenarios)));
        }
        let mut t = Task::new(
            "判断",
            format!("先行調査「{}」が{what}", inline(&s.question)),
            format!("先行調査 {} · {what}", escape_html(&s.id)),
            body,
        );
        t.consult.push(("Sakka と相談するとき".into(), format!("sakka consult --spike {}", s.id)));
        decide.push(t);
    }
    // 判断: 詰まりの知らせ（未仕分けの発見のうち kind が stuck のもの。ボタンは付けない）
    for f in crate::derive::untriaged_findings(script).into_iter().filter(|f| f.kind == "stuck") {
        let mut body = Vec::new();
        if let Some(d) = &f.detail {
            body.push(inline(d));
        }
        if let Some(s) = &f.suggestion {
            body.push(format!("提案：{}", inline(s)));
        }
        let mut sub = vec![escape_html(&f.id)];
        if let Some(s) = &f.scenario {
            sub.push(escape_html(s));
        }
        let mut t = Task::new("判断", format!("詰まりの知らせ：{}", inline(&f.summary)), sub.join(" · "), body);
        t.consult.push(("Sakka と相談するとき".into(), format!("sakka consult --finding {}", f.id)));
        decide.push(t);
    }
    // 承認
    for p in &script.personas {
        let a = approval_status(script, &p.id);
        if a == ApprovalStatus::Approved {
            continue;
        }
        let why = if a == ApprovalStatus::Changed {
            "前回の承認から書き換わっています。下のカードを読んで、問題なければ承認してください。"
        } else {
            "まだ承認されていません。下のカードを読んで、問題なければ承認してください。"
        };
        let mut t = Task::new("承認", format!("ペルソナ「{}」", escape_html(&p.name)), format!("@{}", escape_html(&p.id)), vec![why.to_string()]);
        t.commands.push(("承認するとき".into(), format!("daihon approve persona {}", p.id)));
        if let Some(tok) = token {
            t.buttons.push(approve_form(tok, &p.id));
        }
        approve.push(t);
    }
    // 人の確認: 結果のない人の確認（人の確認待ちのシナリオ）と、土台の確認。
    // 先行調査の結果待ちのシナリオのものは、まだできないので出さない（行に結果待ちと書くだけ）。
    for v in views.iter().filter(|v| v.status != Status::Declined && !waits_spike(v)) {
        for c in v.steps.iter().flat_map(|s| s.checks.iter()) {
            let pending = matches!(c.status, CheckStatus::Pending | CheckStatus::Stale);
            if c.mode == Mode::Manual && pending && v.status == Status::ReadyForManual {
                let mut sub = format!("{} · {}", escape_html(&v.id), escape_html(&c.id));
                if c.foundation_confirmed == Some(true) {
                    sub.push_str(" · 土台は確認済み");
                }
                let mut body = op_exp_lines(&c.text);
                body.extend(also_done_line(report, c));
                let mut t = Task::new("人の確認", format!("「{}」を実機で確かめる", inline(&v.summary)), sub, body);
                t.commands.push(("通ったら".into(), format!("daihon check {} {} --pass", v.id, c.id)));
                t.commands.push(("落ちたら".into(), format!("daihon check {} {} --fail --reason {}", v.id, c.id, shell_quote("<何が起きたか>"))));
                if let Some(tok) = token {
                    t.buttons.extend(check_forms(tok, &v.id, &c.id, false));
                }
                manual.push(t);
            } else if c.foundation_confirmed == Some(false) {
                let mut t = Task::new(
                    "人の確認",
                    format!("「{}」の土台を実機で確かめる", inline(&v.summary)),
                    format!("{} · {} · 土台の確認", escape_html(&v.id), escape_html(&c.id)),
                    op_exp_lines(&c.text),
                );
                t.commands.push(("通ったら".into(), format!("daihon check {} {} --foundation --pass", v.id, c.id)));
                t.commands.push((
                    "落ちたら".into(),
                    format!("daihon check {} {} --foundation --fail --reason {}", v.id, c.id, shell_quote("<何が起きたか>")),
                ));
                if let Some(tok) = token {
                    t.buttons.extend(check_forms(tok, &v.id, &c.id, true));
                }
                manual.push(t);
            }
        }
    }
    decide.into_iter().chain(approve).chain(manual).collect()
}

// ---------------------------------------------------------------------------
// シナリオの行

fn check_label(c: &CheckView) -> (&'static str, &'static str) {
    match c.status {
        CheckStatus::Passed => ("通った", "ok"),
        CheckStatus::Failed => ("落ちた", "bad"),
        CheckStatus::Stale => ("検証待ち", "wait"),
        CheckStatus::Pending => ("まだ", "none"),
    }
}

/// 誰が何で付けたか。
fn record_basis(r: &Record) -> String {
    let at = r.at.as_deref().map(|a| format!("（{}）", short_time(a))).unwrap_or_default();
    let actor = r.actor.as_deref().filter(|a| !a.is_empty());
    match r.by {
        By::Script => format!("見張りがスクリプトの再実行で確かめた{at}"),
        By::Judge => format!("判定モデル{}が付けた{at}", actor.map(|a| format!("（{}）", escape_html(a))).unwrap_or_default()),
        By::Model => format!("強いモデル{}が付けた{at}", actor.map(|a| format!("（{}）", escape_html(a))).unwrap_or_default()),
        By::Yakusha => format!("Yakusha が通し稽古で付けた{at}"),
        By::Human => {
            let dev = r.evidence.device.as_deref().map(|d| format!("・{}", escape_html(d))).unwrap_or_default();
            format!("あなたが実機で確かめた{at}{dev}")
        }
        By::Legacy => "以前の形式の記録".to_string(),
    }
}

fn check_why(c: &CheckView) -> String {
    match (c.status, c.record.as_ref()) {
        (CheckStatus::Pending, _) if c.mode == Mode::Manual => {
            if c.foundation_confirmed == Some(false) {
                "人の確認がまだ（土台の確認もまだ）".into()
            } else {
                "人の確認がまだ".into()
            }
        }
        (CheckStatus::Pending, _) => "まだ確かめていない".into(),
        (CheckStatus::Stale, Some(r)) => format!("定義が変わったので確かめ直す（前の記録: {}）", record_basis(r)),
        (CheckStatus::Stale, None) => "定義が変わったので確かめ直す".into(),
        (CheckStatus::Failed, Some(r)) => {
            let why = r.evidence.summary.as_deref().map(|s| format!("。理由: {}", inline(s))).unwrap_or_default();
            format!("{}{why}", record_basis(r))
        }
        (_, Some(r)) => record_basis(r),
        (_, None) => String::new(),
    }
}

fn waiting_lines(script: &Script, v: &ScenarioView) -> Vec<String> {
    v.blocked_by
        .iter()
        .map(|d| match d {
            Dependency::Scenario(id) => match script.scenario(id) {
                Some(e) => format!("「{}」が通るのを待っている", inline(&e.summary)),
                None => "前のシナリオが通るのを待っている".into(),
            },
            Dependency::Spike(id) => match script.spike(id) {
                Some(s) => format!("先行調査「{}」の結果を待っている", inline(&s.question)),
                None => "先行調査の結果を待っている".into(),
            },
        })
        .collect()
}

fn status_note(v: &ScenarioView) -> String {
    match v.status {
        Status::Failed => format!("止まっている · {} 件が落ちた", v.counts.failed),
        Status::ReadyForManual => {
            let n = v
                .steps
                .iter()
                .flat_map(|s| s.checks.iter())
                .filter(|c| c.mode == Mode::Manual && matches!(c.status, CheckStatus::Pending | CheckStatus::Stale))
                .count();
            format!("人の確認待ち · 人の確認 {n} 件があなた待ち")
        }
        Status::InProgress => "作業中".into(),
        Status::Pending => "未検証（まだ見張りにかけていない）".into(),
        Status::Undetailed => "詳細なし".into(),
        Status::Passed => "通った".into(),
        Status::Declined => "見送り".into(),
    }
}

fn scenario_row(
    script: &Script,
    e: &ScenarioEntry,
    v: &ScenarioView,
    order: usize,
    marks: &BTreeMap<String, &'static str>,
    token: Option<&str>,
) -> String {
    let bucket = Bucket::of(script, v);
    let prio = e.priority.map(|p| p.to_string());
    let mut h = String::new();
    let _ = writeln!(
        h,
        "<details class=\"sc\" data-status=\"{}\" data-part=\"{}\" data-prio=\"{}\" data-order=\"{order}\">",
        bucket.key(),
        escape_html(e.group.as_deref().unwrap_or("（見出しなし）")),
        prio.as_deref().unwrap_or("優先度なし")
    );
    h.push_str("<summary>\n<div class=\"sc-main\">\n");
    let _ = writeln!(h, "<div class=\"sc-desc\">{}{}</div>", inline(&e.summary), mark_tag(marks, &e.id));
    let mut sub = String::new();
    if let Some(p) = &prio {
        let cls = if p == "P0" { "prio p0" } else { "prio" };
        let _ = write!(sub, "<span class=\"{cls}\">{p}</span> ");
    }
    sub.push_str(&escape_html(&e.id));
    if show_personas(script) && !e.personas.is_empty() {
        let _ = write!(sub, " · {}", escape_html(&personas_text(&e.personas)));
    }
    let _ = write!(sub, " · {}", status_note(v));
    let _ = writeln!(h, "<div class=\"sc-sub\">{sub}</div>");
    for w in waiting_lines(script, v) {
        let _ = writeln!(h, "<div class=\"waiting\">{w}</div>");
    }
    h.push_str("</div>\n");
    if v.status == Status::Undetailed || v.counts.total == 0 {
        h.push_str("<div class=\"mini\">—<div class=\"track\"></div></div>\n");
    } else {
        let pct = v.counts.passed * 100 / v.counts.total.max(1);
        let _ = writeln!(
            h,
            "<div class=\"mini\">{} / {}<div class=\"track\"><div class=\"fill\" style=\"width:{pct}%;background:{}\"></div></div></div>",
            v.counts.passed,
            v.counts.total,
            bucket.color()
        );
    }
    h.push_str("</summary>\n<div class=\"detail\">\n");
    match &e.detail {
        None => {
            let more = if v.blocked_by.iter().any(|d| matches!(d, Dependency::Spike(_))) { "先行調査が終わると Sakka が書きます。" } else { "" };
            let _ = writeln!(h, "<p class=\"why\">詳細（要件と手順）はまだ書かれていません。{more}</p>");
        }
        Some(d) => {
            if !d.requirements.is_empty() {
                h.push_str("<h4>要件</h4>\n<ul>\n");
                for r in &d.requirements {
                    let _ = writeln!(h, "<li>{}: {}</li>", escape_html(&r.id), inline(&r.text));
                }
                h.push_str("</ul>\n");
            }
            h.push_str("<h4>確認</h4>\n");
            for c in v.steps.iter().flat_map(|s| s.checks.iter()) {
                let (label, cls) = check_label(c);
                let (op, exp) = split_check(&c.text);
                let kind = if c.mode == Mode::Manual { "人の確認" } else { "自動" };
                let mut text = format!("<span class=\"cid\">{} · {kind}</span> {}", escape_html(&c.id), inline(op));
                if let Some(exp) = exp {
                    let _ = write!(text, " → {}", inline(exp));
                }
                let why = check_why(c);
                // 人の確認には、`--serve` のときだけ「通った」「落ちた」のボタンを付ける（記録し直しもできる）
                let actions = match token {
                    Some(tok) if c.mode == Mode::Manual => {
                        format!("<div class=\"actions\">{}</div>", check_forms(tok, &e.id, &c.id, false).concat())
                    }
                    _ => String::new(),
                };
                let _ = writeln!(
                    h,
                    "<div class=\"check\"><span class=\"st {cls}\">{label}</span><div>{text}{}{actions}</div></div>",
                    if why.is_empty() { String::new() } else { format!("<div class=\"why\">{why}</div>") }
                );
            }
        }
    }
    h.push_str("</div>\n</details>\n");
    h
}

// ---------------------------------------------------------------------------
// ペルソナ

/// ペルソナのファイルの本文を `## ` 見出しごとに（書かれた順で）切り分ける。見出しより前の文は捨てる。
fn persona_sections(raw: &str) -> Vec<(String, Vec<String>)> {
    let doc = crate::md::split_doc(raw);
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (_, line) in &doc.body {
        let t = line.trim_end();
        if let Some(h) = t.trim_start().strip_prefix("## ") {
            out.push((h.trim().to_string(), Vec::new()));
        } else if t.trim_start().starts_with("# ") {
            continue;
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(t.to_string());
        }
    }
    out
}

/// 承認したときの中身 `approved` から変わった見出し（足した見出しを含む）。
fn changed_sections(now: &[(String, Vec<String>)], approved: &str) -> Vec<String> {
    let old = persona_sections(approved);
    let norm = |lines: &[String]| lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    now.iter()
        .filter(|(h, lines)| match old.iter().find(|(oh, _)| oh == h) {
            Some((_, ol)) => norm(ol) != norm(lines),
            None => true,
        })
        .map(|(h, _)| h.clone())
        .collect()
}

/// 見出しの下の行を、段落と箇条書きだけの素朴な HTML にする。
fn section_html(lines: &[String]) -> String {
    let mut out = String::new();
    let mut in_list = false;
    let mut para: Vec<String> = Vec::new();
    let flush = |out: &mut String, para: &mut Vec<String>| {
        if !para.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", para.join(" "));
            para.clear();
        }
    };
    for line in lines {
        let t = line.trim();
        let item = t.strip_prefix("- ").or_else(|| t.strip_prefix("* "));
        if t.is_empty() {
            flush(&mut out, &mut para);
            if in_list {
                out.push_str("</ul>\n");
                in_list = false;
            }
        } else if let Some(item) = item {
            flush(&mut out, &mut para);
            if !in_list {
                out.push_str("<ul>\n");
                in_list = true;
            }
            let _ = writeln!(out, "<li>{}</li>", inline(item.trim()));
        } else {
            if in_list {
                out.push_str("</ul>\n");
                in_list = false;
            }
            para.push(inline(t));
        }
    }
    flush(&mut out, &mut para);
    if in_list {
        out.push_str("</ul>\n");
    }
    out
}

const PERSONA_TOP: &str = "人物像";
const PERSONA_HATE: &str = "我慢できないこと";

fn persona_card(script: &Script, p: &Persona, approval: ApprovalStatus, approved: Option<&str>, token: Option<&str>) -> String {
    let pending = approval != ApprovalStatus::Approved;
    let badge = match approval {
        ApprovalStatus::Approved => "<span class=\"badge-ok\">承認済み</span>".to_string(),
        ApprovalStatus::Changed => "<span class=\"badge-pending\">承認待ち · 前回の承認から書き換わった</span>".to_string(),
        ApprovalStatus::Unapproved => "<span class=\"badge-pending\">承認待ち · まだ承認していない</span>".to_string(),
    };
    let sections = persona_sections(&p.raw);
    // 承認したときから変わった見出し（承認したときの中身が見つかったときだけ）
    let changed: Vec<String> = match (approval, approved) {
        (ApprovalStatus::Changed, Some(text)) => changed_sections(&sections, text),
        _ => Vec::new(),
    };
    let heading = |name: &str| -> String {
        if changed.iter().any(|c| c == name) {
            format!("{} <span class=\"tag t-chg\" title=\"承認したときから変わった\">変更</span>", escape_html(name))
        } else {
            escape_html(name)
        }
    };
    let mut h = String::new();
    let _ = writeln!(h, "<div class=\"card persona{}\">", if pending { " pending" } else { "" });
    let _ = writeln!(
        h,
        "<div class=\"persona-head\"><strong>{}</strong> <span class=\"sc-sub\">@{}</span> {badge}</div>",
        escape_html(&p.name),
        escape_html(&p.id)
    );
    if approval == ApprovalStatus::Changed {
        if approved.is_none() {
            h.push_str("<div class=\"why\">承認したときの中身が手元の記録にも git の履歴にも見つからないので、変わった見出しの印は付けていません。</div>\n");
        } else if !changed.is_empty() {
            let _ = writeln!(h, "<div class=\"why\">承認したときから変わった見出し：{}</div>", escape_html(&changed.join("・")));
        }
    }
    let find = |name: &str| sections.iter().find(|(h, _)| h == name);
    if let Some((_, lines)) = find(PERSONA_TOP) {
        let _ = writeln!(h, "<h4 class=\"plabel\">{}</h4>\n<div class=\"ptop\">{}</div>", heading(PERSONA_TOP), section_html(lines));
    }
    if let Some((_, lines)) = find(PERSONA_HATE) {
        let _ = writeln!(h, "<div class=\"hate\"><h4>{}</h4>\n{}</div>", heading(PERSONA_HATE), section_html(lines));
    }
    let rest: Vec<&(String, Vec<String>)> = sections.iter().filter(|(h, _)| h != PERSONA_TOP && h != PERSONA_HATE).collect();
    if !rest.is_empty() {
        let names: Vec<&str> = rest.iter().map(|(h, _)| h.as_str()).collect();
        let _ = writeln!(h, "<details class=\"folded\"><summary>{}を開く ▸</summary>\n<div class=\"cols\">", escape_html(&names.join("・")));
        for (name, lines) in rest {
            let _ = writeln!(h, "<div><h4>{}</h4>\n{}</div>", heading(name), section_html(lines));
        }
        h.push_str("</div>\n</details>\n");
    }
    let used: Vec<&str> = script.active_scenarios().filter(|e| e.personas.iter().any(|x| x == &p.id)).map(|e| e.id.as_str()).collect();
    if !used.is_empty() {
        let _ = writeln!(h, "<div class=\"more\">このペルソナが使うシナリオ：{}</div>", escape_html(&used.join("、")));
    }
    if pending {
        match token {
            Some(tok) => {
                let _ = writeln!(h, "<div class=\"actions\">{}</div>", approve_form(tok, &p.id));
            }
            None => {
                let _ = writeln!(h, "<div class=\"cmd\">承認するとき: <code>daihon approve persona {}</code></div>", escape_html(&p.id));
            }
        }
    }
    h.push_str("</div>\n");
    h
}

// ---------------------------------------------------------------------------
// 見た目

const STYLE: &str = r#"
:root {
  --bg: #f6f5f1; --card: #ffffff; --ink: #1f1f1d; --sub: #6b6a64; --faint: #a3a29b;
  --line: #e4e2db; --accent: #c2410c; --accent-bg: #fff4ec;
  --ok: #2f7d4f; --ok-bg: #e8f4ec; --work: #2f5f9e; --work-bg: #e9f0fa;
  --wait: #8a6d1d; --wait-bg: #fbf4de; --none: #9a9890; --none-bg: #efeee9;
  --bad: #b42318; --bad-bg: #fdecea;
}
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--ink);
  font: 15px/1.7 -apple-system, BlinkMacSystemFont, "Hiragino Sans", "Noto Sans JP", sans-serif; }
.wrap { max-width: 980px; margin: 0 auto; padding: 28px 24px 80px; }
header { display: flex; align-items: baseline; justify-content: space-between; gap: 16px; flex-wrap: wrap; margin-bottom: 18px; }
h1 { font-size: 22px; margin: 0; letter-spacing: .02em; }
.meta { color: var(--sub); font-size: 13px; }
h2 { font-size: 15px; margin: 32px 0 10px; color: var(--sub); font-weight: 600; letter-spacing: .04em; }
h2 .count { color: var(--ink); }
code { font: .9em ui-monospace, SFMono-Regular, Menlo, monospace; }
.card { background: var(--card); border: 1px solid var(--line); border-radius: 12px; }
.none { color: var(--sub); font-size: 14px; margin: 4px 0; }

.todo { border: 2px solid var(--accent); background: var(--accent-bg); border-radius: 14px; padding: 18px 20px; }
.todo.empty { border-color: var(--ok); background: var(--ok-bg); }
.todo-head { display: flex; align-items: baseline; gap: 12px; margin-bottom: 4px; flex-wrap: wrap; }
.todo-head strong { font-size: 18px; }
.todo-head span { color: var(--sub); font-size: 13px; }
.task { background: #fff; border: 1px solid var(--line); border-radius: 10px; padding: 12px 14px; margin-top: 10px; }
.task-kind { display: inline-block; font-size: 11px; font-weight: 700; padding: 1px 8px; border-radius: 999px; margin-right: 8px; vertical-align: 2px; }
.k-persona { background: #f3e8ff; color: #6b21a8; }
.k-manual { background: var(--wait-bg); color: var(--wait); }
.k-decide { background: var(--bad-bg); color: var(--bad); }
.task-title { font-weight: 600; }
.task-body { color: var(--sub); font-size: 14px; margin-top: 4px; }
.task-body b { color: var(--ink); font-weight: 600; }
.cmd { font-size: 12px; color: var(--sub); margin-top: 6px; word-break: break-all; }
.cmd code { color: var(--ink); background: var(--none-bg); border-radius: 4px; padding: 1px 5px; }

.changes { padding: 6px 16px; }
.change { display: flex; gap: 10px; padding: 8px 0; border-bottom: 1px dashed var(--line); font-size: 14px; }
.change:last-child { border-bottom: 0; }
.tag { flex: none; display: inline-block; font-size: 11px; font-weight: 700; border-radius: 6px; padding: 1px 7px; height: fit-content; margin-top: 3px; vertical-align: 1px; }
.t-add { background: var(--ok-bg); color: var(--ok); }
.t-chg { background: var(--wait-bg); color: var(--wait); }
.t-dec { background: var(--none-bg); color: var(--sub); }
.t-spike { background: var(--work-bg); color: var(--work); }
.t-fail { background: var(--bad-bg); color: var(--bad); }

.progress { padding: 16px 18px; }
.bar { display: flex; height: 14px; border-radius: 999px; overflow: hidden; background: var(--none-bg); }
.bar div { height: 100%; }
.legend { display: flex; gap: 18px; flex-wrap: wrap; margin-top: 10px; font-size: 13px; color: var(--sub); }
.legend i { display: inline-block; width: 10px; height: 10px; border-radius: 3px; margin-right: 6px; vertical-align: -1px; }
.legend b { color: var(--ink); }

.tabs { display: flex; gap: 6px; margin: 0 0 10px; flex-wrap: wrap; }
.tab { font-size: 13px; border: 1px solid var(--line); background: #fff; padding: 4px 12px; border-radius: 999px; cursor: pointer; user-select: none; }
.tab.on { background: var(--ink); color: #fff; border-color: var(--ink); }
.group { margin-top: 14px; }
.group-title { font-size: 13px; font-weight: 700; margin: 0 0 6px 4px; display: flex; align-items: center; gap: 8px; }
.dot { width: 9px; height: 9px; border-radius: 50%; display: inline-block; }
details.sc { background: var(--card); border: 1px solid var(--line); border-radius: 10px; margin-bottom: 6px; }
details.sc > summary { list-style: none; cursor: pointer; padding: 10px 14px; display: grid; grid-template-columns: 1fr 150px; gap: 14px; align-items: center; }
details.sc > summary::-webkit-details-marker { display: none; }
.sc-main { min-width: 0; }
.sc-desc { font-weight: 600; font-size: 15px; }
.sc-sub { font-size: 12px; color: var(--faint); margin-top: 1px; }
.prio { display: inline-block; font-size: 10px; font-weight: 700; border: 1px solid var(--line); border-radius: 4px; padding: 0 5px; margin-right: 2px; color: var(--sub); }
.prio.p0 { border-color: var(--accent); color: var(--accent); }
.waiting { font-size: 12px; color: var(--wait); margin-top: 2px; }
.mini { text-align: right; font-size: 12px; color: var(--sub); }
.mini .track { height: 6px; background: var(--none-bg); border-radius: 999px; overflow: hidden; margin-top: 4px; }
.mini .fill { height: 100%; border-radius: 999px; }
.detail { border-top: 1px solid var(--line); padding: 12px 16px 14px; font-size: 14px; }
.detail h4 { margin: 8px 0 4px; font-size: 12px; color: var(--sub); letter-spacing: .04em; }
.detail ul { margin: 0; padding-left: 18px; }
.check { display: grid; grid-template-columns: 70px 1fr; gap: 10px; padding: 6px 0; border-bottom: 1px dashed var(--line); }
.check:last-child { border-bottom: 0; }
.cid { font-size: 11px; color: var(--faint); }
.st { font-size: 12px; font-weight: 700; }
.st.ok { color: var(--ok); } .st.bad { color: var(--bad); } .st.wait { color: var(--wait); } .st.none { color: var(--none); }
.why { font-size: 12px; color: var(--sub); }
details.folded > summary { list-style: none; cursor: pointer; font-size: 13px; color: var(--sub); padding: 8px 4px; }
details.folded > summary::-webkit-details-marker { display: none; }
.declined-row { padding: 8px 14px; border-bottom: 1px dashed var(--line); font-size: 14px; }
.declined-row:last-child { border-bottom: 0; }

.persona { padding: 16px 18px; margin-bottom: 10px; }
.persona.pending { border: 2px solid var(--bad); }
.persona-head { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.persona-head strong { font-size: 16px; }
.badge-pending { font-size: 11px; font-weight: 700; background: var(--bad-bg); color: var(--bad); border-radius: 999px; padding: 1px 9px; }
.badge-ok { font-size: 11px; font-weight: 700; background: var(--ok-bg); color: var(--ok); border-radius: 999px; padding: 1px 9px; }
.plabel { margin: 10px 0 0; font-size: 12px; color: var(--sub); }
.ptop p { margin: 2px 0 8px; color: #3c3b37; }
.cols { display: grid; grid-template-columns: 1fr 1fr; gap: 6px 24px; }
.cols h4 { margin: 10px 0 2px; font-size: 12px; color: var(--sub); }
.cols ul { margin: 0; padding-left: 18px; font-size: 14px; }
.cols p { margin: 0; font-size: 14px; }
.hate { background: var(--bad-bg); border-radius: 8px; padding: 8px 12px; margin-top: 10px; }
.hate h4 { margin: 0 0 2px; font-size: 12px; color: var(--bad); }
.hate ul { margin: 0; padding-left: 18px; font-size: 14px; }
.more { font-size: 13px; color: var(--sub); margin-top: 8px; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin-top: 8px; }
form.rec { display: inline-flex; gap: 6px; align-items: center; margin: 0; }
.btn { font: inherit; font-size: 13px; font-weight: 600; border-radius: 8px; padding: 3px 12px; cursor: pointer; border: 1px solid var(--line); background: #fff; color: var(--ink); }
.btn.ok { background: var(--ok); border-color: var(--ok); color: #fff; }
.btn.bad { background: #fff; border-color: var(--bad); color: var(--bad); }
.btn.later { color: var(--sub); }
input.reason { font: inherit; font-size: 13px; border: 1px solid var(--line); border-radius: 8px; padding: 3px 8px; min-width: 14em; }
@media (max-width: 700px) {
  details.sc > summary { grid-template-columns: 1fr; }
  .mini { text-align: left; }
  .cols { grid-template-columns: 1fr; }
}
"#;

/// 並びの切り替え（状態ごと・部品ごと・優先度ごと）。ページの中だけで動き、外から何も読み込まない。
const SCRIPT: &str = r#"
(function () {
  // 「あとで」: 何も記録せず、その項目をこの画面から畳むだけ（開き直すとまた出る）
  Array.prototype.forEach.call(document.querySelectorAll('[data-later]'), function (b) {
    b.addEventListener('click', function () {
      var t = b.closest('.task');
      if (t) t.style.display = 'none';
    });
  });
})();
(function () {
  var box = document.getElementById('sc-groups');
  if (!box) return;
  var initial = box.innerHTML;
  function rows() {
    var t = document.createElement('div');
    t.innerHTML = initial;
    var r = Array.prototype.slice.call(t.querySelectorAll('details.sc'));
    r.sort(function (a, b) { return Number(a.getAttribute('data-order')) - Number(b.getAttribute('data-order')); });
    return r;
  }
  function regroup(attr, sortNames) {
    var groups = {}, names = [];
    rows().forEach(function (e) {
      var k = e.getAttribute(attr) || '';
      if (!groups[k]) { groups[k] = []; names.push(k); }
      groups[k].push(e);
    });
    if (sortNames) names.sort();
    box.innerHTML = '';
    names.forEach(function (n) {
      var g = document.createElement('div');
      g.className = 'group';
      var h = document.createElement('div');
      h.className = 'group-title';
      h.textContent = n + ' ' + groups[n].length;
      g.appendChild(h);
      groups[n].forEach(function (e) { g.appendChild(e); });
      box.appendChild(g);
    });
  }
  function show(view) {
    if (view === 'part') regroup('data-part', false);
    else if (view === 'prio') regroup('data-prio', true);
    else box.innerHTML = initial;
    Array.prototype.forEach.call(document.querySelectorAll('.tabs .tab'), function (t) {
      t.classList.toggle('on', t.getAttribute('data-view') === view);
      t.setAttribute('aria-selected', t.getAttribute('data-view') === view ? 'true' : 'false');
    });
  }
  Array.prototype.forEach.call(document.querySelectorAll('.tabs .tab'), function (t) {
    t.addEventListener('click', function () { show(t.getAttribute('data-view')); });
    t.addEventListener('keydown', function (ev) {
      if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); show(t.getAttribute('data-view')); }
    });
  });
})();
"#;

// ---------------------------------------------------------------------------
// 組み立て

/// 台本 `script` を、`base` と比べた 1 枚の HTML にする。
pub fn render_page(script: &Script, base: Base<'_>, meta: &PageMeta<'_>) -> String {
    let report = status_report(script);
    let views: BTreeMap<&str, &ScenarioView> = report.scenarios.iter().map(|v| (v.id.as_str(), v)).collect();
    let since = escape_html(meta.since);
    let token = meta.token;

    let base_script: Option<&Script> = match &base {
        Base::Script(b) => Some(b),
        Base::LastVisit { script: b, .. } => Some(b),
        Base::Unavailable(_) | Base::FirstVisit => None,
    };
    let entries: Vec<DiffEntry> = base_script.map(|b| diff(b, script)).unwrap_or_default();
    let changes_of_state: Vec<StateChange<'_>> = base_script.map(|b| state_changes(b, script)).unwrap_or_default();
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

    let active: Vec<&ScenarioEntry> = script.active_scenarios().collect();
    let declined: Vec<&ScenarioEntry> = script.scenarios.iter().filter(|e| e.declined).collect();
    let bucket_of = |e: &ScenarioEntry| views.get(e.id.as_str()).map_or(Bucket::Todo, |v| Bucket::of(script, v));
    let count = |b: Bucket| active.iter().filter(|e| bucket_of(e) == b).count();
    let undetailed = active.iter().filter(|e| views.get(e.id.as_str()).is_some_and(|v| v.status == Status::Undetailed)).count();
    let tasks = collect_tasks(script, &report, token);

    let mut h = String::new();
    h.push_str("<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n");
    h.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(h, "<title>{} の台本</title>", escape_html(&script.title()));
    let _ = writeln!(h, "<style>{STYLE}</style>\n</head>\n<body>\n<div class=\"wrap\">");

    // 見出し
    let compare = match &base {
        Base::LastVisit { seen_at, .. } => format!("前回見たとき（{}）", escape_html(&short_time(seen_at))),
        Base::FirstVisit => "なし（はじめて開いた）".to_string(),
        Base::Script(_) | Base::Unavailable(_) => format!("<code>{since}</code>"),
    };
    let _ = writeln!(
        h,
        "<header>\n<h1>{} の台本</h1>\n<div class=\"meta\">比べる相手: {compare} · ペルソナ {} 人 · シナリオ {} 本 · {} に作成</div>\n</header>",
        escape_html(&script.title()),
        script.personas.len(),
        active.len(),
        escape_html(meta.generated_at)
    );

    // 1. あなたがやること
    if tasks.is_empty() {
        h.push_str("<section class=\"todo empty\">\n<div class=\"todo-head\"><strong>あなたがやること 0 件</strong><span>今日の確認は終わりです</span></div>\n</section>\n");
    } else {
        h.push_str("<section class=\"todo\">\n");
        let how = if token.is_some() {
            "承認と人の確認は、各項目のボタンでその場で記録できます（台本の中身は書き換えません）"
        } else {
            "記録は各項目のコマンドで行います"
        };
        let _ = writeln!(
            h,
            "<div class=\"todo-head\"><strong>あなたがやること {} 件</strong><span>ここが空になれば、今日の確認は終わりです。{how}</span></div>",
            tasks.len()
        );
        for t in &tasks {
            h.push_str(&t.render(token.is_some()));
        }
        h.push_str("</section>\n");
    }

    // 2. 前回見たときからの変更（--since のときは、その版と比べた変更）
    let n_changes = entries.len() + changes_of_state.len();
    let list_changes = |h: &mut String| {
        h.push_str("<div class=\"card changes\">\n");
        for d in &entries {
            h.push_str(&change_item(d, script));
        }
        for c in &changes_of_state {
            h.push_str(&state_change_item(c, script));
        }
        h.push_str("</div>\n");
    };
    match &base {
        Base::FirstVisit => {
            h.push_str("<h2>前回見たときからの変更</h2>\n");
            h.push_str("<div class=\"card changes\"><p class=\"none\">はじめて開いたので、比べる相手がありません。次に開いたときから、前回見たときからの変更がここに出ます。</p></div>\n");
        }
        Base::LastVisit { seen_at, .. } => {
            let _ = writeln!(h, "<h2>前回見たときからの変更 <span class=\"count\">{n_changes}</span></h2>");
            let _ = writeln!(h, "<p class=\"none\">前回ページを見た回の最後（{}）と比べています。</p>", escape_html(&short_time(seen_at)));
            if n_changes == 0 {
                h.push_str("<div class=\"card changes\"><p class=\"none\">変更なし（前回見たときから）</p></div>\n");
            } else {
                list_changes(&mut h);
            }
        }
        Base::Unavailable(msg) => {
            let _ = writeln!(h, "<h2>{since} と比べた変更</h2>");
            let _ = writeln!(
                h,
                "<div class=\"card changes\"><p class=\"none\">比べる版 <code>{since}</code> を読めなかったので、比べていません（{}）。</p></div>",
                escape_html(msg)
            );
        }
        Base::Script(_) => {
            let _ = writeln!(h, "<h2>{since} と比べた変更 <span class=\"count\">{n_changes}</span></h2>");
            if n_changes == 0 {
                let _ = writeln!(h, "<div class=\"card changes\"><p class=\"none\">変更なし（{since} と比べて）</p></div>");
            } else {
                list_changes(&mut h);
            }
        }
    }

    // 3. 進み具合
    h.push_str("<h2>進み具合</h2>\n<div class=\"card progress\">\n");
    let total = active.len().max(1);
    let _ = writeln!(h, "<div class=\"bar\" title=\"{} 本\">", active.len());
    for b in [Bucket::Done, Bucket::Work, Bucket::Need] {
        let n = count(b);
        if n > 0 {
            let _ = writeln!(h, "<div style=\"width:{:.1}%;background:{}\"></div>", n as f64 * 100.0 / total as f64, b.color());
        }
    }
    let todo_n = count(Bucket::Todo);
    if todo_n > undetailed {
        let _ = writeln!(h, "<div style=\"width:{:.1}%;background:#d9d6cc\"></div>", (todo_n - undetailed) as f64 * 100.0 / total as f64);
    }
    if undetailed > 0 {
        let _ = writeln!(
            h,
            "<div style=\"width:{:.1}%;background:repeating-linear-gradient(45deg,#e7e5df 0 4px,#f3f2ee 4px 8px)\"></div>",
            undetailed as f64 * 100.0 / total as f64
        );
    }
    h.push_str("</div>\n<div class=\"legend\">\n");
    for b in [Bucket::Need, Bucket::Work, Bucket::Todo, Bucket::Done] {
        let extra = if b == Bucket::Todo && undetailed > 0 { format!("（うち詳細なし {undetailed}）") } else { String::new() };
        let _ = writeln!(h, "<span><i style=\"background:{}\"></i>{} <b>{}</b>{extra}</span>", b.color(), b.label(), count(b));
    }
    // 修正ループの順番待ち（空なら何も出さない）。
    let queued = crate::fix_queue::fix_queue(script).len();
    if queued > 0 {
        let _ = writeln!(h, "<span class=\"queue\" title=\"kantoku fix --queue で見られます\">修正ループの順番待ち <b>{queued}</b> 件</span>");
    }
    let _ = writeln!(h, "<span style=\"margin-left:auto\">見送り {} 本</span>", declined.len());
    h.push_str("</div>\n</div>\n");

    // 4. シナリオ
    h.push_str("<h2>シナリオ</h2>\n");
    let parts: Vec<String> = {
        let mut v: Vec<String> = Vec::new();
        for e in &active {
            if let Some(g) = &e.group
                && !v.contains(g)
            {
                v.push(g.clone());
            }
        }
        v
    };
    let part_label = if parts.is_empty() { "部品ごと".to_string() } else { format!("部品ごと（{}）", parts.join("・")) };
    let mut prios: Vec<String> = active.iter().filter_map(|e| e.priority.map(|p| p.to_string())).collect();
    prios.sort();
    prios.dedup();
    let prio_label = if prios.is_empty() { "優先度ごと".to_string() } else { format!("優先度ごと（{}）", prios.join("・")) };
    let _ = writeln!(
        h,
        "<div class=\"tabs\" role=\"tablist\"><span class=\"tab on\" role=\"tab\" tabindex=\"0\" aria-selected=\"true\" data-view=\"status\">状態ごと</span><span class=\"tab\" role=\"tab\" tabindex=\"0\" aria-selected=\"false\" data-view=\"part\">{}</span><span class=\"tab\" role=\"tab\" tabindex=\"0\" aria-selected=\"false\" data-view=\"prio\">{}</span></div>",
        escape_html(&part_label),
        escape_html(&prio_label)
    );
    h.push_str("<div id=\"sc-groups\">\n");
    if active.is_empty() {
        h.push_str("<p class=\"none\">稼働中のシナリオはありません。</p>\n");
    }
    let order_of = |id: &str| active.iter().position(|e| e.id == id).unwrap_or(0);
    for b in [Bucket::Need, Bucket::Work, Bucket::Todo, Bucket::Done] {
        let rows: Vec<&&ScenarioEntry> = active.iter().filter(|e| bucket_of(e) == b).collect();
        if active.is_empty() {
            break;
        }
        let extra = if b == Bucket::Todo && undetailed > 0 { format!("（うち詳細なし {undetailed}）") } else { String::new() };
        let title = format!("<span class=\"dot\" style=\"background:{}\"></span>{} {}{extra}", b.color(), b.label(), rows.len());
        h.push_str("<div class=\"group\">\n");
        if b == Bucket::Done && !rows.is_empty() {
            let names: Vec<String> = rows.iter().take(4).map(|e| inline(&e.summary)).collect();
            let more = if rows.len() > 4 { " ほか".to_string() } else { String::new() };
            let _ = writeln!(
                h,
                "<details class=\"folded\"><summary><span class=\"group-title\" style=\"display:inline-flex;margin:0\">{title} ▸</span>　{}{more}</summary>",
                names.join("、")
            );
        } else {
            let _ = writeln!(h, "<div class=\"group-title\">{title}</div>");
        }
        for e in &rows {
            if let Some(v) = views.get(e.id.as_str()) {
                h.push_str(&scenario_row(script, e, v, order_of(&e.id), &marks, token));
            }
        }
        if b == Bucket::Done && !rows.is_empty() {
            h.push_str("</details>\n");
        }
        h.push_str("</div>\n");
    }
    h.push_str("</div>\n");

    // 見送り
    let _ = writeln!(h, "<h2>見送り {} 本</h2>", declined.len());
    if declined.is_empty() {
        h.push_str("<p class=\"none\">見送ったシナリオはありません。</p>\n");
    } else {
        h.push_str("<div class=\"card\">\n");
        for e in &declined {
            let mut sub = vec![escape_html(&e.id)];
            if let Some(p) = e.priority {
                sub.push(p.to_string());
            }
            if show_personas(script) && !e.personas.is_empty() {
                sub.push(escape_html(&personas_text(&e.personas)));
            }
            let _ = writeln!(
                h,
                "<div class=\"declined-row\"><div class=\"sc-desc\">{}{}</div><div class=\"sc-sub\">{}</div><div class=\"why\">理由: {}</div></div>",
                inline(&e.summary),
                mark_tag(&marks, &e.id),
                sub.join(" · "),
                inline(e.reason.as_deref().unwrap_or("（理由なし）"))
            );
        }
        h.push_str("</div>\n");
    }

    // 5. ペルソナ（承認待ちを上に）
    let mut pending: Vec<(&Persona, ApprovalStatus)> = Vec::new();
    let mut approved: Vec<&Persona> = Vec::new();
    for p in &script.personas {
        match approval_status(script, &p.id) {
            ApprovalStatus::Approved => approved.push(p),
            a => pending.push((p, a)),
        }
    }
    h.push_str("<h2 id=\"persona\">ペルソナ</h2>\n");
    if script.personas.is_empty() {
        h.push_str("<p class=\"none\">ペルソナはいません。</p>\n");
    }
    if !pending.is_empty() {
        let _ = writeln!(h, "<div class=\"group-title\"><span class=\"dot\" style=\"background:var(--bad)\"></span>承認待ち {}</div>", pending.len());
        for (p, a) in &pending {
            h.push_str(&persona_card(script, p, *a, meta.approved_personas.get(&p.id).map(String::as_str), token));
        }
    }
    if !approved.is_empty() {
        let _ = writeln!(h, "<div class=\"group-title\"><span class=\"dot\" style=\"background:var(--ok)\"></span>承認済み {}</div>", approved.len());
        for p in &approved {
            h.push_str(&persona_card(script, p, ApprovalStatus::Approved, None, token));
        }
    }

    h.push_str("</div>\n");
    let _ = writeln!(h, "<script>{SCRIPT}</script>");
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
        mem.insert(
            "daihon/personas/solo.md",
            "---\nid: solo\nname: ひとり\n---\n\n## 人物像\nひとりで作る人。\n\n## 前提知識\n- `git` が分かる\n\n## 我慢できないこと\n- 待たされること\n\n## しないこと\n- 設定を書くこと\n",
        );
        mem.insert("daihon/scenarios.md", scenarios);
        Project::load(&mem).unwrap()
    }

    fn meta() -> PageMeta<'static> {
        PageMeta::new("HEAD", "2026-12-02 00:00:00")
    }

    fn between<'a>(s: &'a str, from: &str, to: &str) -> &'a str {
        let a = s.find(from).unwrap_or_else(|| panic!("{from} が無い"));
        let b = s[a..].find(to).map_or(s.len(), |b| a + b);
        &s[a..b]
    }

    #[test]
    fn page_is_self_contained_and_has_no_record_buttons() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: <試す> & 見る\n\n## 見送り\n- `c-d`: 共有する\n  - reason: 使う人がいない\n");
        let html = render_page(&p.script, Base::Script(&p.script), &meta());
        assert!(html.starts_with("<!doctype html>"));
        let lower = html.to_lowercase();
        for bad in ["http://", "https://", "<form", "<button", "<script src", "<link"] {
            assert!(!lower.contains(bad), "{bad} が入っている");
        }
        assert!(html.contains("&lt;試す&gt; &amp; 見る"));
        assert!(html.contains("変更なし（HEAD と比べて）"));
        assert!(html.contains("使う人がいない"));
    }

    #[test]
    fn todo_comes_first_with_count_and_commands() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let html = render_page(&p.script, Base::Script(&p.script), &meta());
        let todo = html.find("あなたがやること 1 件").unwrap();
        assert!(todo < html.find("<h2>HEAD と比べた変更").unwrap());
        let sec = between(&html, "あなたがやること", "</section>");
        assert!(sec.contains("承認</span>") && sec.contains("@solo"));
        assert!(sec.contains("daihon approve persona solo"));
    }

    #[test]
    fn scenario_rows_show_personas_only_when_there_are_two_or_more() {
        let list = "## シナリオ\n- `a-b` [P1] @solo: 試す\n\n## 見送り\n- `c-d` [P2] @solo: 共有する\n  - reason: 使う人がいない\n";
        let one = load(list);
        let html = render_page(&one.script, Base::Script(&one.script), &meta());
        let rows = between(&html, "<details class=\"sc\"", "<div class=\"card persona");
        assert!(rows.contains("P1") && rows.contains("a-b") && rows.contains("c-d"));
        assert!(!rows.contains("@solo"), "ペルソナが 1 人なのに行に添えられている");

        let mut mem = MemSource::default();
        mem.insert("daihon/spec.md", "---\ndaihon: 2\nproject: demo\n---\n\n## 目的\n- 試す\n");
        for id in ["solo", "pair"] {
            mem.insert(format!("daihon/personas/{id}.md"), format!("---\nid: {id}\nname: {id}\n---\n\n## 人物像\n作る人。\n"));
        }
        mem.insert("daihon/scenarios.md", list);
        let two = Project::load(&mem).unwrap();
        let html = render_page(&two.script, Base::Script(&two.script), &meta());
        let rows = between(&html, "<details class=\"sc\"", "<div class=\"card persona");
        assert!(rows.contains("@solo"), "ペルソナが 2 人なのに行に添えられていない");
    }

    #[test]
    fn persona_card_puts_top_and_hate_first_and_folds_the_rest() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let html = render_page(&p.script, Base::Script(&p.script), &meta());
        let card = between(&html, "<div class=\"card persona", "<script>");
        assert!(card.contains("承認待ち · まだ承認していない"));
        let top = card.find("ひとりで作る人。").unwrap();
        let hate = card.find("待たされること").unwrap();
        let det = card.find("<details").unwrap();
        assert!(top < det && hate < det);
        let folded = &card[det..];
        assert!(folded.contains("<h4>前提知識</h4>") && folded.contains("<code>git</code> が分かる"));
        assert!(folded.contains("<h4>しないこと</h4>") && folded.contains("設定を書くこと"));
    }

    #[test]
    fn changes_are_listed_and_rows_marked() {
        let old = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n- `x-y` [P2] @solo: 片づける\n");
        let new = load("## シナリオ\n- `a-b` [P1] @solo: よく試す\n- `n-m` [P3] @solo: 足す\n\n## 見送り\n- `x-y` [P2] @solo: 片づける\n  - reason: 要らない\n");
        let html = render_page(&new.script, Base::Script(&old.script), &meta());
        let changes = between(&html, "<h2>HEAD と比べた変更", "<h2>進み具合");
        assert!(changes.contains("t-add\">追加</span><div>足す"));
        assert!(changes.contains("説明 「試す」 → 「よく試す」"));
        assert!(changes.contains("見送り</span><div>片づける") && changes.contains("理由: 要らない"));
        let rows = between(&html, "<div id=\"sc-groups\">", "<h2>見送り");
        let row = |desc: &str| rows.lines().find(|l| l.contains("sc-desc") && l.contains(desc)).unwrap().to_string();
        assert!(row(">足す").contains(">追加<"));
        assert!(row(">よく試す").contains(">変更<"));
    }

    #[test]
    fn unavailable_base_is_noted() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let html = render_page(&p.script, Base::Unavailable("git の管理下にない".into()), &meta());
        assert!(html.contains("比べていません"));
        assert!(!html.contains("class=\"tag t-"));
    }

    #[test]
    fn first_visit_says_there_is_nothing_to_compare() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let html = render_page(&p.script, Base::FirstVisit, &meta());
        let sec = between(&html, "<h2>前回見たときからの変更", "<h2>進み具合");
        assert!(sec.contains("はじめて開いたので、比べる相手がありません"));
        assert!(!html.contains("class=\"tag t-"));
    }

    #[test]
    fn last_visit_lists_state_changes_too() {
        let old = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let mut new = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let rec: Record = serde_json::from_str(
            r#"{"state":"failed","by":"human","actor":"owner","at":"2026-12-02T10:00:00+09:00","def_hash":"sha256:x","evidence":{"summary":"字が小さい"}}"#,
        )
        .unwrap();
        let mut st = crate::state::ScenarioState::new("a-b");
        st.checks.entry("s1-c1".into()).or_default().result = Some(rec);
        new.script.state.scenarios.insert("a-b".into(), st);
        let html = render_page(&new.script, Base::LastVisit { script: &old.script, seen_at: "2026-12-02T09:00:00+09:00" }, &meta());
        let sec = between(&html, "<h2>前回見たときからの変更", "<h2>進み具合");
        assert!(sec.contains("t-fail\">落ちた</span>"), "{sec}");
        assert!(sec.contains("a-b · s1-c1") && sec.contains("理由: 字が小さい"));
        // 同じ状態どうしなら変更なし
        let html = render_page(&new.script, Base::LastVisit { script: &new.script, seen_at: "2026-12-02T09:00:00+09:00" }, &meta());
        assert!(between(&html, "<h2>前回見たときからの変更", "<h2>進み具合").contains("変更なし"));
    }

    #[test]
    fn serve_page_has_buttons_with_token_and_out_page_has_none() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let mut m = meta();
        m.token = Some("tok123");
        let html = render_page(&p.script, Base::FirstVisit, &m);
        assert!(html.contains("action=\"/record\""));
        assert!(html.contains("name=\"token\" value=\"tok123\""));
        assert!(html.contains("name=\"persona\" value=\"solo\"") && html.contains(">承認する</button>"));
        assert!(!html.contains("<code>daihon approve persona solo</code>"));
        let out = render_page(&p.script, Base::FirstVisit, &meta());
        assert!(!out.contains("<form") && !out.contains("<button"));
        assert!(out.contains("daihon approve persona solo"));
    }

    #[test]
    fn changed_persona_marks_only_changed_headings() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let persona = p.script.persona("solo").unwrap();
        let approved = persona.raw.replace("- 設定を書くこと\n", "- 設定を書くこと\n- 古い行\n");
        let now = persona_sections(&persona.raw);
        assert_eq!(changed_sections(&now, &approved), vec!["しないこと".to_string()]);
        let card = persona_card(&p.script, persona, ApprovalStatus::Changed, Some(&approved), None);
        assert!(card.contains("<h4>しないこと <span class=\"tag t-chg\""));
        assert!(card.contains("<h4>前提知識</h4>"));
        assert!(card.contains("前回の承認から書き換わった"));
    }

    #[test]
    fn split_and_inline() {
        assert_eq!(split_check("a を打つ → b が出る"), ("a を打つ", Some("b が出る")));
        assert_eq!(inline("`a<b` と `c"), "<code>a&lt;b</code> と `c");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
