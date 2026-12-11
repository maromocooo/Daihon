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
//! - `--serve` で出すページ（合言葉あり）には、承認と人の確認を記録するボタンを付ける。フォームは使わず、ページの中の
//!   スクリプトがボタンの `data-*` と合言葉（`<body data-token>`）を同じサーバの `/record` へ裏で送り、ページは切り替えない。
//!   うまくいけばその場でカードを消して件数を直し、結果は右上の知らせ（`role="status"`）に出す。
//!   受け付けるのは [`crate::viewserve`]（合言葉の確かめと状態の書き込み。応答は短い JSON）
//! - 人の確認と判断のカードは要点だけ（見出し・すること・こうなれば OK、判断なら何が起きたか・決めてほしいこと）を出し、
//!   確認の ID・コマンドの全文・原文は閉じた「くわしく」の中にだけ出す。シナリオの行の中は要件ごとに状態と確認の数を出し、
//!   確認の ID と手順の全文は「手順を見る」の中にだけ出す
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
use crate::script::{ChangeNote, Dependency, Mode, Persona, ScenarioEntry, Script, Version};
use crate::state::{By, Record, RecordState};
use crate::statelock::{AgentTimeRecord, agent_time_records};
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
    /// エージェント（Kantoku の見張り・修正ループ）が動いていたあいだに付いた人の記録の控え（[`crate::statelock`]）。
    pub agent_times: Vec<AgentTimeRecord>,
}

impl<'a> PageMeta<'a> {
    pub fn new(since: &'a str, generated_at: &'a str) -> Self {
        Self { since, generated_at, token: None, approved_personas: BTreeMap::new(), agent_times: Vec::new() }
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
    meta.agent_times = agent_time_records(root);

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
    /// まだ確かめていない（未検証）
    Pending,
    /// 詳細なし（一覧に 1 行だけで、詳細のファイルがまだ無い）
    Undetailed,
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
            Status::Undetailed => Bucket::Undetailed,
            Status::Pending | Status::Declined => Bucket::Pending,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Bucket::Need => "need",
            Bucket::Work => "work",
            Bucket::Pending => "pending",
            Bucket::Undetailed => "undetailed",
            Bucket::Done => "done",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Bucket::Need => "手が要る",
            Bucket::Work => "作業中",
            Bucket::Pending => "まだ確かめていない",
            Bucket::Undetailed => "詳細なし",
            Bucket::Done => "通った",
        }
    }
    /// 進み具合のバーの塗り。
    fn fill(self) -> &'static str {
        match self {
            Bucket::Pending => "#d9d6cc",
            Bucket::Undetailed => "repeating-linear-gradient(45deg,#e7e5df 0 4px,#f3f2ee 4px 8px)",
            b => b.color(),
        }
    }
    fn color(self) -> &'static str {
        match self {
            Bucket::Need => "var(--accent)",
            Bucket::Work => "var(--work)",
            Bucket::Pending => "#b8b5aa",
            Bucket::Undetailed => "#d9d6cc",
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

/// 比べる相手のあとに足された `## 変更の要約` の行（相手に同じ行があるものは除く）。
fn new_change_notes<'a>(base: Option<&Script>, entry: Option<&'a ScenarioEntry>) -> Vec<&'a ChangeNote> {
    let Some(cur) = entry.and_then(|e| e.detail.as_ref()) else { return Vec::new() };
    let old: &[ChangeNote] = match base.and_then(|b| b.scenario(&entry?.id)).and_then(|e| e.detail.as_ref()) {
        Some(d) => &d.change_notes,
        None => &[],
    };
    cur.change_notes.iter().filter(|n| !old.contains(n)).collect()
}

/// 変更の一覧の 1 件。
fn change_item(d: &DiffEntry, script: &Script, base: Option<&Script>) -> String {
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
            // 何が変わったかの 1 行（比べる相手のあとに足されたもの）と、確認の件数で読ませる。
            // チェックの ID は、その項目を開いたときだけ出す（閉じた <details> の中）。
            let pick = |prefix: char| d.checks.iter().filter(|c| c.starts_with(prefix)).map(|c| c[1..].to_string()).collect::<Vec<_>>();
            let mut counts = Vec::new();
            let mut ids_parts = Vec::new();
            for (prefix, label, verb) in [('+', "チェック追加", "追加"), ('~', "チェック変更", "変更"), ('-', "チェック削除", "消した")] {
                let ids = pick(prefix);
                if !ids.is_empty() {
                    counts.push(format!("{} 個を{verb}", ids.len()));
                    ids_parts.push(format!("{label} {}", escape_html(&ids.join(", "))));
                }
            }
            let count_text = if counts.is_empty() { "手順を変更".to_string() } else { format!("確認 {}", counts.join("、")) };
            let mut lines = String::new();
            for n in new_change_notes(base, entry) {
                let _ = write!(lines, "<div class=\"chg-note\">{}</div>", inline(&n.text));
            }
            let ids_html = if ids_parts.is_empty() {
                String::new()
            } else {
                format!("<details class=\"chg-ids\"><summary>チェックの ID</summary><div class=\"sc-sub\">{}</div></details>", ids_parts.join("、"))
            };
            return format!(
                "<div class=\"change\"><span class=\"tag t-chg\">変更</span><div>{}{lines}<div class=\"sc-sub\">{}</div>{ids_html}</div></div>\n",
                desc(""),
                sub(&count_text)
            );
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

/// 記録の日時（`12/4 09:05`。時は 2 桁）。読めなければそのまま。
fn record_time(at: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(at) {
        Ok(t) => t.format("%-m/%-d %H:%M").to_string(),
        Err(_) => at.to_string(),
    }
}

/// エージェントが動いていたあいだに付いた人の記録なら、その印（HTML。無ければ空）。
fn agent_mark(times: &[AgentTimeRecord], kind: &str, scenario: Option<&str>, check: Option<&str>, persona: Option<&str>, at: &str) -> String {
    times
        .iter()
        .find(|t| t.kind == kind && t.scenario.as_deref() == scenario && t.check.as_deref() == check && t.persona.as_deref() == persona && t.at == at)
        .map(|t| format!(" · <span class=\"agent-mark\">エージェントが動いていたあいだに付いた（{}）</span>", escape_html(&t.agent)))
        .unwrap_or_default()
}

/// 人の記録であることと、付いた時刻（と、エージェントが動いていたあいだなら印）。
fn human_note(times: &[AgentTimeRecord], kind: &str, scenario: Option<&str>, check: Option<&str>, persona: Option<&str>, at: Option<&str>, verb: &str) -> String {
    let at = at.unwrap_or("");
    format!("人の記録 · あなたが{verb} · {}{}", escape_html(&record_time(at)), agent_mark(times, kind, scenario, check, persona, at))
}

/// 前回見たときから付いた人の記録（落ちた確認は [`StateChange::CheckFailed`] の 1 件に添えるので、ここには入れない）。
enum HumanChange<'a> {
    Check { scenario: &'a str, check: &'a str, foundation: bool, record: &'a Record },
    Approve { persona: &'a str, at: &'a str },
}

fn human_changes<'a>(base: &Script, cur: &'a Script) -> Vec<HumanChange<'a>> {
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
                    && r.by == By::Human
                    && r.state != RecordState::Failed
                    && old_rec != Some(r)
                {
                    out.push(HumanChange::Check { scenario: &e.id, check: cid, foundation, record: r });
                }
            }
        }
    }
    for (id, a) in &cur.state.approvals.personas {
        let old = base.state.approvals.personas.get(id);
        if old.is_none_or(|o| o.at != a.at || o.hash != a.hash) {
            out.push(HumanChange::Approve { persona: id, at: &a.at });
        }
    }
    out
}

fn human_change_item(c: &HumanChange<'_>, script: &Script, times: &[AgentTimeRecord]) -> String {
    match c {
        HumanChange::Check { scenario, check, foundation, record } => {
            let desc = script.scenario(scenario).map(|e| inline(&e.summary)).unwrap_or_else(|| escape_html(scenario));
            let text = script.scenario(scenario).and_then(|e| e.check(check)).map(|d| d.text.clone()).unwrap_or_default();
            let what = if *foundation { "土台の確認" } else { "人の確認" };
            let result = if record.state == RecordState::Passed { "通った" } else { "記録した" };
            let kind = if *foundation { "foundation" } else { "check" };
            format!(
                "<div class=\"change\"><span class=\"tag t-human\">人の記録</span><div>「{desc}」の{what}「{}」が{result}<div class=\"sc-sub\">{} · {} · {}</div></div></div>\n",
                check_title(script, scenario, check, &text),
                escape_html(scenario),
                escape_html(check),
                human_note(times, kind, Some(scenario), Some(check), None, record.at.as_deref(), "記録")
            )
        }
        HumanChange::Approve { persona, at } => {
            let name = script.persona(persona).map(|p| p.name.clone()).unwrap_or_default();
            format!(
                "<div class=\"change\"><span class=\"tag t-human\">人の記録</span><div>ペルソナ「{}」を承認した<div class=\"sc-sub\">@{} · {}</div></div></div>\n",
                escape_html(&name),
                escape_html(persona),
                human_note(times, "approve", None, None, Some(persona), Some(at), "承認")
            )
        }
    }
}

fn state_change_item(c: &StateChange<'_>, script: &Script, times: Option<&[AgentTimeRecord]>) -> String {
    match c {
        StateChange::CheckFailed { scenario, check, foundation, record } => {
            let desc = script.scenario(scenario).map(|e| inline(&e.summary)).unwrap_or_else(|| escape_html(scenario));
            let what = if *foundation { "土台の確認が落ちた" } else { "確認が落ちた" };
            let reason = record.evidence.summary.as_deref().map(|s| format!(" · 理由: {}", inline(s))).unwrap_or_default();
            // 前回見たときと比べるときは、人の記録に時刻と人の記録であることを添える（同じ 1 件のまま）
            let basis = match times {
                Some(t) if record.by == By::Human => {
                    let kind = if *foundation { "foundation" } else { "check" };
                    human_note(t, kind, Some(scenario), Some(check), None, record.at.as_deref(), "実機で確かめた")
                }
                _ => record_basis(record),
            };
            format!(
                "<div class=\"change\"><span class=\"tag t-fail\">落ちた</span><div>「{desc}」の{what}<div class=\"sc-sub\">{} · {} · {basis}{reason}</div></div></div>\n",
                escape_html(scenario),
                escape_html(check),
            )
        }
        StateChange::Spike { id, record } => {
            let q = script.spike(id).map(|s| inline(&s.question)).unwrap_or_default();
            let cond = record.conditions.as_deref().map(|s| format!(" · 条件: {}", inline(s))).unwrap_or_default();
            let ci = if record.by == By::Ci {
                format!(" · {}", escape_html(&crate::ci::evidence_basis_text(&record.evidence)))
            } else {
                String::new()
            };
            format!(
                "<div class=\"change\"><span class=\"tag t-spike\">先行調査</span><div>「{q}」の結果が出た: {}<div class=\"sc-sub\">先行調査 {}{cond}{ci}</div></div></div>\n",
                record.result.label(),
                escape_html(id)
            )
        }
    }
}

// ---------------------------------------------------------------------------
// 記録のボタン（`--serve` のときだけ）

/// 記録のボタンを 1 つ作る（フォームは使わない）。押すとページの中のスクリプトが、ボタンの `data-*`（`fields`）と
/// ページの合言葉（`<body data-token>`）を `/record` へ裏で送り、ページは切り替えない。
/// `reason` が `Some(説明)` なら、理由を 1 行書く欄を並べる（送るときに `reason` として付ける）。
/// 合言葉はページに 1 つだけ埋め込むので、ここでは受け取っても使わない。
fn rec_button(_token: &str, fields: &[(&str, &str)], label: &str, class: &str, reason: Option<(&str, Option<&str>)>) -> String {
    let mut h = String::from("<span class=\"rec\">");
    if let Some((placeholder, prefill)) = reason {
        let value = prefill.map(|v| format!(" value=\"{}\"", escape_html(v))).unwrap_or_default();
        let _ = write!(h, "<input type=\"text\" class=\"reason\" placeholder=\"{}\"{value}>", escape_html(placeholder));
    }
    let _ = write!(h, "<button type=\"button\" class=\"btn {class}\"");
    for (k, v) in fields {
        let _ = write!(h, " data-{}=\"{}\"", escape_html(k), escape_html(v));
    }
    if reason.is_some() {
        h.push_str(" data-reason=\"\"");
    }
    let _ = write!(h, ">{}</button></span>", escape_html(label));
    h
}

fn rec_form(token: &str, fields: &[(&str, &str)], label: &str, class: &str, reason: bool) -> String {
    rec_button(token, fields, label, class, reason.then_some(("落ちた理由（1 行）", None)))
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
    rec_button(token, &[("do", "spike-go"), ("spike", spike)], "可に上げる", "ok", Some(("条件が満たされた根拠（1 行）", prefill)))
}

/// 判断のカードの選択肢のボタン（選ぶとどうなるかの 1 行をボタンの中に添える）。`target` は `("spike", id)` か `("finding", id)`。
fn choice_buttons(target: (&str, &str), choices: &[crate::choice::Choice]) -> Vec<String> {
    choices
        .iter()
        .map(|c| {
            let mut h = String::from("<span class=\"rec choice\"><button type=\"button\" class=\"btn choice\" data-do=\"choose\"");
            let _ = write!(h, " data-{}=\"{}\" data-pick=\"{}\"", target.0, escape_html(target.1), c.pick.as_str());
            if c.pick == crate::choice::Pick::Option {
                let _ = write!(h, " data-choice=\"{}\"", escape_html(&c.label));
            }
            let _ = write!(
                h,
                "><span class=\"choice-label\">{}</span><span class=\"choice-hint\">{}</span></button></span>",
                escape_html(&c.label),
                escape_html(&c.hint)
            );
            h
        })
        .collect()
}

/// 判断のカードに選択肢を付ける（`--serve` のときはボタン、そうでなければ「くわしく」に選べる道を並べる）。
fn add_choices(t: &mut Task, target: (&str, &str), choices: &[crate::choice::Choice], token: Option<&str>) {
    if token.is_some() {
        t.buttons.extend(choice_buttons(target, choices));
        t.later = true;
    } else {
        for c in choices {
            t.details.push(format!("<b>選べる道：</b>{}（{}）", escape_html(&c.label), escape_html(&c.hint)));
        }
    }
}

/// デーモンの判断待ち（直しを dev に入れなかった発見）の「判断」のカード。
/// 詰まりの知らせの決まり文句（「詰まりの知らせ：」「次の Sakka の回が台本に書きます」「Sakka と相談する」）は使わない。
fn daemon_decision_task(f: &crate::state::Finding, d: &crate::choice::AutoFixDecision, token: Option<&str>) -> Task {
    let scenario = d.scenario.as_deref().unwrap_or("（シナリオ不明）");
    let mut body = vec![format!("<b>何が起きたか：</b>{}", inline(&f.summary))];
    if let Some(b) = &d.branch {
        body.push(format!("<b>直しの残っているブランチ：</b><code>{}</code>", escape_html(b)));
    }
    if let Some(s) = &f.suggestion {
        body.push(format!("<b>提案：</b>{}", inline(s)));
    }
    if token.is_some() {
        body.push(
            "<b>決めてほしいこと：</b>直しを dev に入れるか。下の選択肢から選ぶと、デーモンが次に見るときに反映します".into(),
        );
    } else {
        body.push("<b>決めてほしいこと：</b>直しを dev に入れるか。選んだ結果は、デーモンが次に見るときに反映します".into());
    }
    let mut sub = vec![escape_html(&f.id), escape_html(scenario)];
    if let Some(b) = &d.branch {
        sub.push(escape_html(b));
    }
    let mut t = Task::new("判断", format!("デーモンの判断待ち：{} の直しを dev に入れるか", escape_html(scenario)), sub.join(" · "), body);
    if let Some(det) = &f.detail {
        t.details.push(format!("<b>くわしい内容：</b>{}", inline(det)));
    }
    add_choices(&mut t, ("finding", &f.id), &crate::choice::finding_choices(f), token);
    t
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
    let mut body = vec!["<b>何が起きたか：</b>先行調査の結果は <b>条件つき可</b>（条件を満たせば続けられる）".to_string()];
    let cond_line = format!("<b>条件の原文：</b>{cond}");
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
            body.push("<b>決めてほしいこと：</b>条件を受け入れて続けるか、条件が満たされたので可に上げるか".into());
            let mut t = Task::new(
                "判断",
                format!("先行調査「{}」が条件つき可", inline(&s.question)),
                format!("先行調査 {} · 条件つき可", escape_html(&s.id)),
                body,
            );
            t.details.push(cond_line);
            t.commands.push(("条件が満たされたら可に上げる".into(), spike_go_command(&s.id, "<根拠>")));
            if let Some(tok) = token {
                t.buttons.push(spike_go_form(tok, &s.id, None));
                t.later = true;
            }
            add_choices(&mut t, ("spike", &s.id), &crate::choice::spike_choices(script, &s.id, s.overdue), token);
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
            t.details.push(cond_line);
            t.commands.push(("可に上げる".into(), spike_go_command(&s.id, &reason)));
            if let Some(tok) = token {
                t.buttons.push(spike_go_form(tok, &s.id, Some(&reason)));
                t.later = true;
            }
            add_choices(&mut t, ("spike", &s.id), &crate::choice::spike_choices(script, &s.id, s.overdue), token);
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
    /// ID など（HTML）。「くわしく」の中にだけ出す。
    sub: String,
    /// 見出しの下に小さく添える文（HTML。ID やコマンドは入れない）。
    context: String,
    /// 本文の行（HTML。1 行ずつ別の段落にする）。
    body: Vec<String>,
    /// 「くわしく」の中にだけ出す行（HTML。確認の ID・手順の原文・条件の原文など）。
    details: Vec<String>,
    /// 項目に付ける印（`data-persona` など。ボタンで記録したあと、同じものを片づけるのに使う）。
    data: Vec<(&'static str, String)>,
    /// 記録のコマンド（素の文字列）。ボタンを付けるとき（`--serve`）は出さない。
    commands: Vec<(String, String)>,
    /// 相談のコマンド（`sakka consult …`）。いつも出す。
    consult: Vec<(String, String)>,
    /// 記録のボタン（HTML）。
    buttons: Vec<String>,
    /// 「あとで」のボタン（何も記録せず、この項目を畳むだけ）を付けるか。
    later: bool,
    /// その場で開くモーダル（`<dialog>` の id と、ボタンの文言）。
    open_dialog: Option<(String, &'static str)>,
    /// カードに付ける id（シナリオの詳細の「あなた待ち」から飛ぶ先）。人の確認のカードだけに付ける。
    anchor: Option<String>,
    /// このカード 1 枚で記録できる人の確認（シナリオ id・確認 id）。
    covers: Vec<(String, String)>,
}

impl Task {
    fn new(kind: &'static str, title: String, sub: String, body: Vec<String>) -> Self {
        Self {
            kind,
            title,
            sub,
            context: String::new(),
            body,
            details: Vec::new(),
            data: Vec::new(),
            commands: Vec::new(),
            consult: Vec::new(),
            buttons: Vec::new(),
            later: false,
            open_dialog: None,
            anchor: None,
            covers: Vec::new(),
        }
    }

    fn render(&self, serve: bool) -> String {
        let class = match self.kind {
            "承認" => "k-persona",
            "人の確認" => "k-manual",
            _ => "k-decide",
        };
        let mut h = String::new();
        h.push_str("<div class=\"task\"");
        if let Some(id) = &self.anchor {
            let _ = write!(h, " id=\"{}\"", escape_html(id));
        }
        for (k, v) in &self.data {
            let _ = write!(h, " data-{k}=\"{}\"", escape_html(v));
        }
        h.push_str(">\n");
        let _ = writeln!(h, "<div><span class=\"task-kind {class}\">{}</span><span class=\"task-title\">{}</span></div>", self.kind, self.title);
        if !self.context.is_empty() {
            let _ = writeln!(h, "<div class=\"sc-sub\">{}</div>", self.context);
        }
        for b in &self.body {
            let _ = writeln!(h, "<div class=\"task-body\">{b}</div>");
        }
        let show_buttons = serve && (!self.buttons.is_empty() || self.later);
        if show_buttons || self.open_dialog.is_some() {
            h.push_str("<div class=\"actions\">");
            if serve {
                for b in &self.buttons {
                    h.push_str(b);
                }
            }
            // その場で開くモーダル（ペルソナの「読んで承認する」「読む」）
            if let Some((id, label)) = &self.open_dialog {
                let _ = write!(h, "<button type=\"button\" class=\"btn\" data-open-dialog=\"{id}\">{label}</button>");
            }
            if serve && self.later {
                h.push_str("<button type=\"button\" class=\"btn later\" data-later=\"1\">あとで</button>");
            }
            h.push_str("</div>\n");
        }
        // ID・コマンドの全文・原文は「くわしく」を開いたときだけ出す
        let commands: Vec<&(String, String)> = if serve { Vec::new() } else { self.commands.iter().collect() };
        if !self.sub.is_empty() || !self.details.is_empty() || !commands.is_empty() || !self.consult.is_empty() {
            h.push_str("<details class=\"more\"><summary>くわしく</summary>\n");
            if !self.sub.is_empty() {
                let _ = writeln!(h, "<div class=\"cid\">{}</div>", self.sub);
            }
            for d in &self.details {
                let _ = writeln!(h, "<div class=\"why\">{d}</div>");
            }
            for (label, cmd) in commands.into_iter().chain(self.consult.iter()) {
                let _ = writeln!(h, "<div class=\"cmd\">{}: <code>{}</code></div>", escape_html(label), escape_html(cmd));
            }
            h.push_str("</details>\n");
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

/// チェックの定義（見出し・すること・こうなれば OK を読むため）。
fn check_def<'a>(script: &'a Script, scenario: &str, check: &str) -> Option<&'a crate::script::Check> {
    script.scenario(scenario).and_then(|e| e.check(check))
}

/// チェックの短い見出し（HTML）。補助行 `title:` があればそれ、無ければ covers の最初の要件の文、
/// それも無ければ期待の文（区切りが無ければ本文）。
fn check_title(script: &Script, scenario: &str, check: &str, text: &str) -> String {
    let def = check_def(script, scenario, check);
    if let Some(t) = def.and_then(|d| d.title.as_deref()) {
        return inline(t);
    }
    let req = def.and_then(|d| d.covers.first()).and_then(|r| {
        script.scenario(scenario).and_then(|e| e.detail.as_ref()).and_then(|d| d.requirements.iter().find(|q| &q.id == r))
    });
    if let Some(r) = req {
        return inline(&r.text);
    }
    let (op, exp) = split_check(text);
    inline(exp.unwrap_or(op))
}

/// 人の確認のカードの本文。補助行 `steps:`・`ok:` があれば「すること」（番号つき）と「こうなれば OK」だけを出し、
/// 手順の原文は「くわしく」に回す（戻り値の 2 つ目）。無ければ本文を「すること」「期待」に分けて出す。
fn manual_card_lines(script: &Script, scenario: &str, check: &str, text: &str) -> (Vec<String>, Vec<String>) {
    let def = check_def(script, scenario, check);
    let steps = def.map(|d| d.steps.as_slice()).unwrap_or_default();
    let ok = def.and_then(|d| d.ok.as_deref());
    if steps.is_empty() && ok.is_none() {
        return (op_exp_lines(text), Vec::new());
    }
    let mut body = Vec::new();
    if !steps.is_empty() {
        let items: String = steps.iter().map(|s| format!("<li>{}</li>", inline(s))).collect();
        body.push(format!("<b>すること：</b><ol class=\"steps\">{items}</ol>"));
    }
    if let Some(ok) = ok {
        body.push(format!("<b>こうなれば OK：</b>{}", inline(ok)));
    }
    (body, vec![format!("<b>手順の原文：</b>{}", inline(text))])
}

fn collect_tasks(script: &Script, report: &StatusReport, token: Option<&str>, approved_personas: &BTreeMap<String, String>) -> Vec<Task> {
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
                let mut body = vec![format!(
                    "<b>何が起きたか：</b>人の確認「{}」で、あなたが「{}」と記録しました。",
                    check_title(script, &v.id, &c.id, &c.text),
                    escape_html(or_none(&reason))
                )];
                if token.is_some() {
                    body.push("<b>決めてほしいこと：</b>作り直しを頼みますか？".into());
                    body.push("「作り直しを頼む」は発見を 1 件置いて開発役に直してもらいます。「あとで」は何も記録せず、この画面から畳むだけです".into());
                } else {
                    body.push("<b>決めてほしいこと：</b>作り直しを頼むか、記録し直すか".into());
                    body.push("作り直しを頼むときは <code>daihon view --serve</code> のページで".into());
                }
                let mut t = Task::new(
                    "判断",
                    format!("「{}」の人の確認が落ちました", inline(&v.summary)),
                    format!("{} · {}", escape_html(&v.id), escape_html(&c.id)),
                    body,
                );
                t.details = op_exp_lines(&c.text);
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
    // どれをカードにするかは `derive::spike_decision` の 1 か所で決める（`daihon status --json` の `decision` と同じ）。
    for s in report_spikes {
        let Some(decision) = crate::derive::spike_decision(script, s) else { continue };
        if decision == crate::derive::SpikeDecision::Conditional {
            if let Some(t) = conditional_spike_task(script, s, token) {
                decide.push(t);
            }
            continue;
        }
        let what = decision.label();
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
        add_choices(&mut t, ("spike", &s.id), &crate::choice::spike_choices(script, &s.id, s.overdue), token);
        t.consult.push(("Sakka と相談するとき".into(), format!("sakka consult --spike {}", s.id)));
        decide.push(t);
    }
    // 判断: 詰まりの知らせ（未仕分けの発見のうち kind が stuck のもの。オーナーがもう選んだものは出さない）。
    // 選択肢は発見の案と「Sakka と相談する」
    for f in crate::derive::untriaged_findings(script)
        .into_iter()
        .filter(|f| f.kind == "stuck" && !crate::choice::finding_answered(script, &f.id))
    {
        // デーモンの判断待ち（目印 `kantoku_auto_fix_decision` のある発見）は、判断待ちと分かる言葉で出す
        if let Some(d) = crate::choice::auto_fix_decision(f) {
            decide.push(daemon_decision_task(f, &d, token));
            continue;
        }
        let mut body = vec![format!("<b>何が起きたか：</b>{}", inline(&f.summary))];
        if let Some(s) = &f.suggestion {
            body.push(format!("<b>提案：</b>{}", inline(s)));
        }
        if token.is_some() {
            body.push("<b>決めてほしいこと：</b>どう続けるか。下の選択肢から選ぶと、次の Sakka の回が台本に書きます".into());
        } else {
            body.push("<b>決めてほしいこと：</b>どう続けるか（直し方・範囲を縮める・見送る）を Sakka と決めます".into());
        }
        let mut sub = vec![escape_html(&f.id)];
        if let Some(s) = &f.scenario {
            sub.push(escape_html(s));
        }
        let mut t = Task::new("判断", format!("詰まりの知らせ：{}", inline(&f.summary)), sub.join(" · "), body);
        if let Some(d) = &f.detail {
            t.details.push(format!("<b>くわしい内容：</b>{}", inline(d)));
        }
        add_choices(&mut t, ("finding", &f.id), &crate::choice::finding_choices(f), token);
        t.consult.push(("Sakka と相談するとき".into(), format!("sakka consult --finding {}", f.id)));
        decide.push(t);
    }
    // 承認
    for p in &script.personas {
        let a = approval_status(script, &p.id);
        if a == ApprovalStatus::Approved {
            continue;
        }
        let what = match (a, approved_personas.get(&p.id)) {
            (ApprovalStatus::Changed, Some(text)) => {
                let changed = changed_sections(&persona_sections(&p.raw), text);
                if changed.is_empty() {
                    "前回の承認から書き換わりました。".to_string()
                } else {
                    format!("前回の承認から、<b>{}</b>が変わりました。", escape_html(&changed.join("・")))
                }
            }
            (ApprovalStatus::Changed, None) => "前回の承認から書き換わりました。".to_string(),
            _ => "まだ承認されていません。".to_string(),
        };
        let how = if token.is_some() {
            "「読んで承認する」で中身を開き、問題なければそのまま承認してください。"
        } else {
            "「読む」で中身を開き、問題なければ下のコマンドで承認してください。"
        };
        let mut t = Task::new("承認", format!("ペルソナ「{}」", escape_html(&p.name)), format!("@{}", escape_html(&p.id)), vec![format!("{what}{how}")]);
        t.data.push(("persona", p.id.clone()));
        t.commands.push(("承認するとき".into(), format!("daihon approve persona {}", p.id)));
        // 記録のボタンを出さないページ（`--out`）では、承認の文言の無い「読む」にする
        // `--serve` では、読まずにすぐ承認する「承認する」も並べる（読んでから承認するときはモーダルの中で）
        let label = if token.is_some() { "読んで承認する" } else { "読む" };
        t.open_dialog = Some((persona_dialog_id(&p.id), label));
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
                let (mut body, details) = manual_card_lines(script, &v.id, &c.id, &c.text);
                body.extend(also_done_line(report, c));
                let mut t = Task::new("人の確認", check_title(script, &v.id, &c.id, &c.text), sub, body);
                t.context = format!("「{}」を実機で確かめる", inline(&v.summary));
                t.details = details;
                t.commands.push(("通ったら".into(), format!("daihon check {} {} --pass", v.id, c.id)));
                t.commands.push(("落ちたら".into(), format!("daihon check {} {} --fail --reason {}", v.id, c.id, shell_quote("<何が起きたか>"))));
                if let Some(tok) = token {
                    t.buttons.extend(check_forms(tok, &v.id, &c.id, false));
                }
                t.covers.push((v.id.clone(), c.id.clone()));
                manual.push(t);
            } else if c.foundation_confirmed == Some(false) {
                let (body, details) = manual_card_lines(script, &v.id, &c.id, &c.text);
                let mut t = Task::new(
                    "人の確認",
                    check_title(script, &v.id, &c.id, &c.text),
                    format!("{} · {} · 土台の確認", escape_html(&v.id), escape_html(&c.id)),
                    body,
                );
                t.context = format!("「{}」の土台を実機で確かめる", inline(&v.summary));
                t.details = details;
                t.commands.push(("通ったら".into(), format!("daihon check {} {} --foundation --pass", v.id, c.id)));
                t.commands.push((
                    "落ちたら".into(),
                    format!("daihon check {} {} --foundation --fail --reason {}", v.id, c.id, shell_quote("<何が起きたか>")),
                ));
                if let Some(tok) = token {
                    t.buttons.extend(check_forms(tok, &v.id, &c.id, true));
                }
                t.covers.push((v.id.clone(), c.id.clone()));
                manual.push(t);
            }
        }
    }
    let mut tasks: Vec<Task> = decide.into_iter().chain(approve).chain(manual).collect();
    assign_anchors(&mut tasks);
    tasks
}

/// 人の確認のカードに、ページの中で重ならない id を付ける（`todo-<シナリオ>-<確認>`）。
fn assign_anchors(tasks: &mut [Task]) {
    let mut used: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for t in tasks.iter_mut() {
        let Some((sc, ck)) = t.covers.first() else { continue };
        let safe = |s: &str| -> String { s.chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' { ch } else { '_' }).collect() };
        let base = format!("todo-{}-{}", safe(sc), safe(ck));
        let mut id = base.clone();
        let mut n = 2;
        while used.contains(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        used.insert(id.clone());
        t.anchor = Some(id);
    }
}

/// 人の確認（シナリオ id・確認 id）から、それを記録できる「あなたがやること」のカードの id への対応。
/// 1 つの確認が 2 枚以上のカードに出るときは、上にあるほう（先に出るほう）を取る。
type TodoAnchors = BTreeMap<(String, String), (usize, String)>;

fn todo_anchors(tasks: &[Task]) -> TodoAnchors {
    let mut m = TodoAnchors::new();
    for (i, t) in tasks.iter().enumerate() {
        let Some(id) = &t.anchor else { continue };
        for key in &t.covers {
            m.entry(key.clone()).or_insert((i, id.clone()));
        }
    }
    m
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
        By::Ci => format!("{}{at}", escape_html(&crate::ci::evidence_basis_text(&r.evidence))),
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
        (CheckStatus::Stale, Some(r)) if !c.changed_originals.is_empty() => format!(
            "原本の場所のファイルが変わったので確かめ直す（変わったファイル: {}。前の記録: {}）",
            escape_html(&c.changed_originals.join("、")),
            record_basis(r)
        ),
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

/// 要件の状態（通った・あなた待ち・落ちた・まだ）。確かめる確認が 1 つでも落ちていれば落ちた、全部通っていれば通った、
/// 残りがどれもあなたの人の確認（人の確認待ちのシナリオの、結果のない人の確認）ならあなた待ち、それ以外はまだ。
fn requirement_state(v: &ScenarioView, checks: &[&CheckView]) -> (&'static str, &'static str) {
    if checks.iter().any(|c| c.status == CheckStatus::Failed) {
        return ("落ちた", "bad");
    }
    if !checks.is_empty() && checks.iter().all(|c| c.status == CheckStatus::Passed) {
        return ("通った", "ok");
    }
    let rest: Vec<&&CheckView> = checks.iter().filter(|c| c.status != CheckStatus::Passed).collect();
    if v.status == Status::ReadyForManual && !rest.is_empty() && rest.iter().all(|c| c.mode == Mode::Manual) {
        return ("あなた待ち", "wait");
    }
    ("まだ", "none")
}

/// シナリオの行の中の確認 1 つ: 結果・短い見出し・根拠。確認の ID と手順の全文は「手順を見る」の中にだけ出す。
fn check_item(script: &Script, scenario: &str, c: &CheckView, token: Option<&str>) -> String {
    let (label, cls) = check_label(c);
    let kind = if c.mode == Mode::Manual { "人の確認" } else { "自動" };
    let why = check_why(c);
    // 人の確認には、`--serve` のときだけ「通った」「落ちた」のボタンを付ける（記録し直しもできる）
    let actions = match token {
        Some(tok) if c.mode == Mode::Manual => format!("<div class=\"actions\">{}</div>", check_forms(tok, scenario, &c.id, false).concat()),
        _ => String::new(),
    };
    format!(
        "<div class=\"check\"><div class=\"check-head\"><span class=\"st {cls}\">{label}</span> <span class=\"check-title\">{}</span> <span class=\"cid\">{kind}</span></div><details class=\"raw\"><summary>手順を見る</summary><div class=\"cid\">ID: {}</div><div class=\"raw-text\">{}</div></details>{}{actions}</div>\n",
        check_title(script, scenario, &c.id, &c.text),
        escape_html(&c.id),
        inline(&c.text),
        if why.is_empty() { String::new() } else { format!("<div class=\"why\">{why}</div>") },
    )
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

/// 一覧の行の状態の文（HTML）。人の確認待ちのときの「人の確認 n 件があなた待ち」は、`jump`（そのシナリオの
/// カードのうち「あなたがやること」で一番上のものの id）があれば、そこに飛ぶリンクにする。無ければ文字のまま。
fn status_note(v: &ScenarioView, jump: Option<&str>) -> String {
    match v.status {
        Status::Failed => format!("止まっている · {} 件が落ちた", v.counts.failed),
        Status::ReadyForManual => {
            let n = v
                .steps
                .iter()
                .flat_map(|s| s.checks.iter())
                .filter(|c| c.mode == Mode::Manual && matches!(c.status, CheckStatus::Pending | CheckStatus::Stale))
                .count();
            let wait = format!("人の確認 {n} 件があなた待ち");
            match jump {
                Some(id) => format!(
                    "人の確認待ち · <a class=\"jump\" href=\"#{}\" title=\"「あなたがやること」のカードに飛ぶ\">{wait}</a>",
                    escape_html(id)
                ),
                None => format!("人の確認待ち · {wait}"),
            }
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
    anchors: &TodoAnchors,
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
    // そのシナリオのカードのうち「あなたがやること」で一番上のもの（まとめた 1 枚を含む）。
    let row_jump = anchors
        .iter()
        .filter(|((sc, _), _)| sc == &e.id)
        .min_by_key(|(_, (i, _))| *i)
        .map(|(_, (_, id))| id.as_str());
    let _ = write!(sub, " · {}", status_note(v, row_jump));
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
            // 要件ごとに、要件の文・状態・確かめる確認の数。開くと各確認の見出し・結果・根拠が出て、
            // 確認の ID とコマンドの全文は「手順を見る」を開いたときだけ出る。
            let checks: Vec<&CheckView> = v.steps.iter().flat_map(|s| s.checks.iter()).collect();
            let covers_of = |c: &CheckView| -> Vec<String> { check_def(script, &e.id, &c.id).map(|d| d.covers.clone()).unwrap_or_default() };
            h.push_str("<h4>要件</h4>\n");
            for r in &d.requirements {
                let mine: Vec<&CheckView> = checks.iter().copied().filter(|c| covers_of(c).iter().any(|x| x == &r.id)).collect();
                let (label, cls) = requirement_state(v, &mine);
                // あなた待ちなら、残りの人の確認のカードのうち「あなたがやること」で一番上のものに飛べるリンクにする。
                // 飛ぶ先のカードが無ければリンクにしない（行き先の無いリンクを出さない）。
                let jump = (cls == "wait")
                    .then(|| {
                        mine.iter()
                            .filter(|c| c.status != CheckStatus::Passed)
                            .filter_map(|c| anchors.get(&(e.id.clone(), c.id.clone())))
                            .min_by_key(|(i, _)| *i)
                            .map(|(_, id)| id.clone())
                    })
                    .flatten();
                let state = match jump {
                    Some(id) => format!(
                        "<a class=\"st {cls} jump\" href=\"#{}\" title=\"「あなたがやること」のカードに飛ぶ\">{label}</a>",
                        escape_html(&id)
                    ),
                    None => format!("<span class=\"st {cls}\">{label}</span>"),
                };
                let _ = writeln!(
                    h,
                    "<details class=\"req\"><summary><span class=\"req-text\">{}</span> {state} <span class=\"req-n\">確認 {}</span></summary>",
                    inline(&r.text),
                    mine.len()
                );
                for c in &mine {
                    h.push_str(&check_item(script, &e.id, c, token));
                }
                h.push_str("</details>\n");
            }
            let loose: Vec<&CheckView> = checks
                .iter()
                .copied()
                .filter(|c| !covers_of(c).iter().any(|x| d.requirements.iter().any(|r| &r.id == x)))
                .collect();
            if !loose.is_empty() {
                let _ = writeln!(
                    h,
                    "<details class=\"req\"><summary><span class=\"req-text\">要件にひもづかない確認</span> <span class=\"req-n\">確認 {}</span></summary>",
                    loose.len()
                );
                for c in &loose {
                    h.push_str(&check_item(script, &e.id, c, token));
                }
                h.push_str("</details>\n");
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

/// 見出しの下の、空でない行を揃えた形（前後の空白を落とす）。
fn norm_lines(lines: &[String]) -> Vec<&str> {
    lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect()
}

/// 承認したときの中身 `approved` から変わった見出し（足した見出しを含む）。
fn changed_sections(now: &[(String, Vec<String>)], approved: &str) -> Vec<String> {
    let old = persona_sections(approved);
    now.iter()
        .filter(|(h, lines)| match old.iter().find(|(oh, _)| oh == h) {
            Some((_, ol)) => norm_lines(ol) != norm_lines(lines),
            None => true,
        })
        .map(|(h, _)| h.clone())
        .collect()
}

/// 見出しごとの、承認したときから変わった所。
#[derive(Default)]
struct SectionChange {
    /// 承認したときに無かった行（足した行・書き換えた行）の位置（`lines` の添字）。
    added: Vec<usize>,
    /// 承認したときにあって、いまは無い行の数。
    removed: usize,
}

/// 見出し `name` の行 `lines` のうち、承認したときの中身 `approved` に無かった行と、消えた行の数。
fn section_change(name: &str, lines: &[String], approved: &[(String, Vec<String>)]) -> SectionChange {
    let old: Vec<&str> = approved.iter().find(|(h, _)| h == name).map(|(_, l)| norm_lines(l)).unwrap_or_default();
    let now: Vec<&str> = lines.iter().map(|l| l.trim()).collect();
    let added = now.iter().enumerate().filter(|(_, l)| !l.is_empty() && !old.contains(l)).map(|(i, _)| i).collect();
    let removed = old.iter().filter(|l| !now.contains(l)).count();
    SectionChange { added, removed }
}

const CHANGED_LINE: &str = "<span class=\"tag t-chg\" title=\"前回の承認から変わった\">変更</span>";

/// 見出しの下の行を、段落と箇条書きだけの素朴な HTML にする。`marked` の位置の行には、変わった印を付ける。
fn section_html(lines: &[String], marked: &[usize]) -> String {
    let mut out = String::new();
    let mut in_list = false;
    let mut para: Vec<String> = Vec::new();
    let flush = |out: &mut String, para: &mut Vec<String>| {
        if !para.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", para.join(" "));
            para.clear();
        }
    };
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        let item = t.strip_prefix("- ").or_else(|| t.strip_prefix("* "));
        let mark = |html: String| -> String {
            if marked.contains(&i) { format!("<span class=\"changed\">{html}</span> {CHANGED_LINE}") } else { html }
        };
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
            let _ = writeln!(out, "<li>{}</li>", mark(inline(item.trim())));
        } else {
            if in_list {
                out.push_str("</ul>\n");
                in_list = false;
            }
            para.push(mark(inline(t)));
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

/// ペルソナのモーダルの id。
fn persona_dialog_id(id: &str) -> String {
    format!("persona-dlg-{}", escape_html(id))
}

fn approval_badge(approval: ApprovalStatus) -> &'static str {
    match approval {
        ApprovalStatus::Approved => "<span class=\"badge-ok\">承認済み</span>",
        ApprovalStatus::Changed => "<span class=\"badge-pending\">承認待ち · 前回の承認から書き換わった</span>",
        ApprovalStatus::Unapproved => "<span class=\"badge-pending\">承認待ち · まだ承認していない</span>",
    }
}

/// ペルソナの欄の 1 行（名前と承認の印と「読む」のボタン）。中身はモーダル（[`persona_dialog`]）に入れる。
fn persona_row(p: &Persona, approval: ApprovalStatus) -> String {
    let pending = approval != ApprovalStatus::Approved;
    format!(
        "<div class=\"card persona-row{}\"><strong>{}</strong> <span class=\"sc-sub\">@{}</span> {} <span class=\"push\"><button type=\"button\" class=\"btn\" data-open-dialog=\"{}\">読む</button></span></div>\n",
        if pending { " pending" } else { "" },
        escape_html(&p.name),
        escape_html(&p.id),
        approval_badge(approval),
        persona_dialog_id(&p.id)
    )
}

/// ペルソナのモーダル（`<dialog>`）。人物像と我慢できないことを先に出し、残りは開いて読む。
/// 承認したときから変わった行に印を付け、承認待ちなら開いたまま承認できる（`--out` のときは承認のコマンド）。
fn persona_dialog(script: &Script, p: &Persona, approval: ApprovalStatus, approved: Option<&str>, token: Option<&str>) -> String {
    let pending = approval != ApprovalStatus::Approved;
    let sections = persona_sections(&p.raw);
    // 承認したときの中身（承認の後に書き換わって、中身が見つかったときだけ）
    let old: Option<Vec<(String, Vec<String>)>> = match (approval, approved) {
        (ApprovalStatus::Changed, Some(text)) => Some(persona_sections(text)),
        _ => None,
    };
    let change_of = |name: &str, lines: &[String]| -> SectionChange {
        old.as_ref().map(|o| section_change(name, lines, o)).unwrap_or_default()
    };
    // 見出し: 行が消えただけの見出しには、見出しに印を付ける（足した・書き換えた行は行に印を付ける）
    let heading = |name: &str, c: &SectionChange| -> String {
        if c.removed > 0 && c.added.is_empty() {
            format!("{} <span class=\"tag t-chg\" title=\"前回の承認から行が消えた\">行が消えた</span>", escape_html(name))
        } else {
            escape_html(name)
        }
    };
    let used: Vec<&str> = script.active_scenarios().filter(|e| e.personas.iter().any(|x| x == &p.id)).map(|e| e.id.as_str()).collect();

    let mut h = String::new();
    let _ = writeln!(h, "<dialog id=\"{}\" class=\"persona-dlg\" aria-label=\"ペルソナ「{}」\">", persona_dialog_id(&p.id), escape_html(&p.name));
    h.push_str("<div class=\"dlg-body\">\n");
    let _ = writeln!(h, "<h3>{}</h3>", escape_html(&p.name));
    let _ = writeln!(h, "<div class=\"sc-sub\">@{} · 使うシナリオ {} 本 · {}</div>", escape_html(&p.id), used.len(), approval_badge(approval));
    if approval == ApprovalStatus::Changed {
        match &old {
            None => h.push_str("<div class=\"why\">承認したときの中身が手元の記録にも git の履歴にも見つからないので、変わった行の印は付けていません。</div>\n"),
            Some(_) => {
                let changed = changed_sections(&sections, approved.unwrap_or_default());
                if !changed.is_empty() {
                    let _ = writeln!(h, "<div class=\"why\">前回の承認から変わった所（{}）に「変更」の印を付けています。</div>", escape_html(&changed.join("・")));
                }
            }
        }
    }
    let find = |name: &str| sections.iter().find(|(h, _)| h == name);
    if let Some((name, lines)) = find(PERSONA_TOP) {
        let c = change_of(name, lines);
        let _ = writeln!(h, "<h4 class=\"plabel\">{}</h4>\n<div class=\"ptop\">{}</div>", heading(name, &c), section_html(lines, &c.added));
    }
    if let Some((name, lines)) = find(PERSONA_HATE) {
        let c = change_of(name, lines);
        let _ = writeln!(h, "<div class=\"hate\"><h4>{}</h4>\n{}</div>", heading(name, &c), section_html(lines, &c.added));
    }
    let rest: Vec<&(String, Vec<String>)> = sections.iter().filter(|(h, _)| h != PERSONA_TOP && h != PERSONA_HATE).collect();
    if !rest.is_empty() {
        let names: Vec<&str> = rest.iter().map(|(h, _)| h.as_str()).collect();
        let parts: Vec<(String, bool)> = rest
            .iter()
            .map(|(name, lines)| {
                let c = change_of(name, lines);
                let changed = !c.added.is_empty() || c.removed > 0;
                (format!("<div><h4>{}</h4>\n{}</div>", heading(name, &c), section_html(lines, &c.added)), changed)
            })
            .collect();
        // 変わった所があれば、開いた状態で出す（印が隠れないように）
        let open = if parts.iter().any(|(_, c)| *c) { " open" } else { "" };
        let _ = writeln!(h, "<details class=\"folded\"{open}><summary>{}を開く ▸</summary>\n<div class=\"cols\">", escape_html(&names.join("・")));
        for (part, _) in parts {
            h.push_str(&part);
            h.push('\n');
        }
        h.push_str("</div>\n</details>\n");
    }
    if !used.is_empty() {
        let _ = writeln!(h, "<div class=\"more\">このペルソナが使うシナリオ：{}</div>", escape_html(&used.join("、")));
    }
    h.push_str("</div>\n<div class=\"dlg-foot\">");
    h.push_str("<button type=\"button\" class=\"btn\" data-close-dialog=\"1\">閉じる</button>");
    if pending {
        match token {
            Some(tok) => h.push_str(&approve_form(tok, &p.id)),
            None => {
                let _ = write!(h, "<div class=\"cmd\">承認するとき: <code>daihon approve persona {}</code></div>", escape_html(&p.id));
            }
        }
    }
    h.push_str("</div>\n</dialog>\n");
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
.chg-note { font-size: 13px; margin-top: 2px; }
.chg-ids summary { font-size: 12px; color: var(--faint); cursor: pointer; }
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
.check { padding: 6px 0; border-bottom: 1px dashed var(--line); }
.check:last-child { border-bottom: 0; }
.cid { font-size: 11px; color: var(--faint); }
.st { font-size: 12px; font-weight: 700; }
.st.ok { color: var(--ok); } .st.bad { color: var(--bad); } .st.wait { color: var(--wait); } .st.none { color: var(--none); }
a.st.jump { text-decoration: underline; text-underline-offset: 2px; cursor: pointer; }
.sc-sub a.jump { color: inherit; text-decoration: underline; text-underline-offset: 2px; cursor: pointer; }
section.todo .task { scroll-margin-top: 16px; }
section.todo .task:target { outline: 3px solid var(--wait); outline-offset: 2px; }
.why { font-size: 12px; color: var(--sub); }
details.folded > summary { list-style: none; cursor: pointer; font-size: 13px; color: var(--sub); padding: 8px 4px; }
details.folded > summary::-webkit-details-marker { display: none; }
.declined-row { padding: 8px 14px; border-bottom: 1px dashed var(--line); font-size: 14px; }
.declined-row:last-child { border-bottom: 0; }

.persona-row { padding: 12px 16px; margin-bottom: 8px; display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
.persona-row.pending { border: 2px solid var(--bad); }
.persona-row strong { font-size: 15px; }
.persona-row .push { margin-left: auto; }
dialog { border: 1px solid var(--line); border-radius: 14px; padding: 0; max-width: 720px; width: calc(100% - 32px); color: var(--ink); }
dialog::backdrop { background: rgba(0, 0, 0, .35); }
.dlg-body { padding: 18px 22px; max-height: 70vh; overflow: auto; }
.dlg-body h3 { margin: 0 0 4px; font-size: 17px; }
.dlg-foot { display: flex; justify-content: flex-end; align-items: center; gap: 8px; flex-wrap: wrap; padding: 12px 22px; border-top: 1px solid var(--line); }
.dlg-foot .cmd { margin: 0 auto 0 0; }
.changed { background: var(--work-bg); border-radius: 6px; padding: 0 4px; }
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
.rec { display: inline-flex; gap: 6px; align-items: center; margin: 0; }
.btn:disabled { opacity: .5; cursor: default; }
.toast { position: fixed; top: 16px; right: 16px; z-index: 50; max-width: min(420px, calc(100% - 32px)); background: var(--ink); color: #fff;
  border-radius: 10px; padding: 10px 14px; font-size: 14px; box-shadow: 0 6px 24px rgba(0,0,0,.18); opacity: 0; transform: translateY(-8px);
  transition: opacity .2s, transform .2s; pointer-events: none; }
.toast.show { opacity: 1; transform: none; pointer-events: auto; }
.toast.bad { background: var(--bad); }
.toast .undo { margin-left: 10px; padding: 1px 10px; background: transparent; color: #fff; border-color: rgba(255,255,255,.7); }
ol.steps { margin: 2px 0 0; padding-left: 22px; color: var(--ink); }
details.more, details.raw { margin-top: 8px; }
details.more > summary, details.raw > summary { cursor: pointer; font-size: 12px; color: var(--sub); }
details.more[open], details.raw[open] { background: var(--bg); border-radius: 8px; padding: 6px 10px; }
details.req { border-bottom: 1px dashed var(--line); padding: 4px 0; }
details.req > summary { cursor: pointer; display: flex; gap: 10px; align-items: baseline; flex-wrap: wrap; }
details.req > div.check { margin-left: 18px; }
.req-text { font-weight: 600; }
.req-n { font-size: 12px; color: var(--sub); }
.check-head { display: flex; gap: 10px; align-items: baseline; flex-wrap: wrap; }
.check-title { font-weight: 500; }
.t-human { background: #f3e8ff; color: #6b21a8; }
.agent-mark { color: var(--accent); font-weight: 700; }
.btn { font: inherit; font-size: 13px; font-weight: 600; border-radius: 8px; padding: 3px 12px; cursor: pointer; border: 1px solid var(--line); background: #fff; color: var(--ink); }
.btn.ok { background: var(--ok); border-color: var(--ok); color: #fff; }
.btn.bad { background: #fff; border-color: var(--bad); color: var(--bad); }
.btn.later { color: var(--sub); }
.btn.choice { display: inline-flex; flex-direction: column; align-items: flex-start; text-align: left; max-width: 100%; padding: 5px 12px; }
.btn.choice .choice-hint { font-weight: 400; font-size: 12px; color: var(--sub); }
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
  // ペルソナのモーダル: 「読む」「読んで承認する」で、ページを動かさずにその場で開く
  Array.prototype.forEach.call(document.querySelectorAll('[data-open-dialog]'), function (b) {
    b.addEventListener('click', function () {
      var d = document.getElementById(b.getAttribute('data-open-dialog'));
      if (!d) return;
      if (typeof d.showModal === 'function') d.showModal(); else d.setAttribute('open', '');
    });
  });
  Array.prototype.forEach.call(document.querySelectorAll('[data-close-dialog]'), function (b) {
    b.addEventListener('click', function () {
      var d = b.closest('dialog');
      if (!d) return;
      if (typeof d.close === 'function') d.close(); else d.removeAttribute('open');
    });
  });
  Array.prototype.forEach.call(document.querySelectorAll('dialog'), function (d) {
    // 枠の外（背景）を押したら閉じる
    d.addEventListener('click', function (ev) { if (ev.target === d && typeof d.close === 'function') d.close(); });
  });
})();
(function () {
  // あなたがやることの件数を、画面に残っている項目の数に合わせる（空になれば今日の確認は終わり。取り消しで戻れば元の文に）
  var todoNote = document.querySelector('section.todo .todo-head span');
  var todoNoteText = todoNote ? todoNote.textContent : '';
  function recount() {
    var sec = document.querySelector('section.todo');
    if (!sec) return;
    var n = 0;
    Array.prototype.forEach.call(sec.querySelectorAll('.task'), function (t) { if (t.style.display !== 'none') n++; });
    var head = sec.querySelector('.todo-head strong');
    if (head) head.textContent = 'あなたがやること ' + n + ' 件';
    var note = sec.querySelector('.todo-head span');
    if (n === 0) {
      sec.classList.add('empty');
      if (note) note.textContent = '今日の確認は終わりです';
    } else if (sec.classList.contains('empty') && sec.querySelector('.task')) {
      sec.classList.remove('empty');
      if (note) note.textContent = todoNoteText;
    }
  }
  function drop(t) { if (t) { t.style.display = 'none'; recount(); } }
  // 「あとで」: 何も記録せず、その項目をこの画面から畳むだけ（開き直すとまた出る）
  Array.prototype.forEach.call(document.querySelectorAll('[data-later]'), function (b) {
    b.addEventListener('click', function () { drop(b.closest('.task')); });
  });

  // 記録のボタン（`--serve` のときだけ）: ページを切り替えず、裏で /record へ送り、結果は右上の知らせに出す
  var page = document.body.getAttribute('data-token');
  var box = document.getElementById('toast');
  if (!page || !box) return;
  var timer = null;
  var wait = 3500;
  function hide() { box.className = 'toast'; }
  // 知らせを出す。`undo` があれば（記録の口の応答に取り消しの印があれば）「取り消す」を並べる
  function tell(text, bad, undo) {
    box.innerHTML = '';
    var msg = document.createElement('span');
    msg.textContent = text;
    box.appendChild(msg);
    if (undo) {
      var u = document.createElement('button');
      u.type = 'button';
      u.className = 'btn undo';
      u.textContent = '取り消す';
      u.addEventListener('click', function () { undoIt(undo, u); });
      box.appendChild(u);
    }
    box.className = 'toast show' + (bad ? ' bad' : '');
    wait = undo ? 10000 : (bad ? 7000 : 3500);
    if (timer) clearTimeout(timer);
    timer = setTimeout(hide, wait);
  }
  // 知らせの上にいるあいだは消さない
  box.addEventListener('mouseenter', function () { if (timer) clearTimeout(timer); });
  box.addEventListener('mouseleave', function () { if (box.className.indexOf('show') >= 0) timer = setTimeout(hide, wait); });
  function post(p) {
    p.set('token', page);
    return fetch('/record', {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: p.toString(),
      credentials: 'same-origin'
    }).then(reply);
  }
  // 「取り消す」: その押下で付いた記録を押す前の形に戻し、消したカードと件数も戻す（ページは切り替えない）
  function undoIt(undo, u) {
    u.disabled = true;
    var p = new URLSearchParams();
    p.set('do', 'undo');
    p.set('undo', undo.id);
    post(p).then(function (j) {
      if (j && j.ok) {
        undo.restore();
        tell(j.message || '取り消しました', false);
      } else {
        u.disabled = false;
        tell((j && (j.message || j.error)) || '取り消せませんでした', true);
      }
    }, function () {
      u.disabled = false;
      tell('記録の口につながりませんでした。取り消していません', true);
    });
  }
  function reply(res) {
    return res.json().then(function (j) { return j; }, function () {
      var j = {};
      j.ok = false;
      j.message = '記録の口から読めない応答が返りました（' + res.status + '）';
      return j;
    });
  }
  // 記録したあとの片づけ。戻り値は、取り消したときに画面を元に戻す関数
  function recorded(b) {
    var d = b.closest('dialog');
    if (d) {
      if (typeof d.close === 'function') d.close(); else d.removeAttribute('open');
      var who = b.getAttribute('data-persona');
      var hidden = [], off = [];
      Array.prototype.forEach.call(document.querySelectorAll('section.todo .task'), function (t) {
        if (who && t.getAttribute('data-persona') === who && t.style.display !== 'none') { t.style.display = 'none'; hidden.push(t); }
      });
      Array.prototype.forEach.call(d.querySelectorAll('button[data-do]'), function (x) { if (!x.disabled) { x.disabled = true; off.push(x); } });
      recount();
      return function () {
        hidden.forEach(function (t) { t.style.display = ''; });
        off.forEach(function (x) { x.disabled = false; });
        recount();
      };
    }
    var t = b.closest('section.todo .task');
    if (t) { drop(t); return function () { t.style.display = ''; recount(); }; }
    var row = b.closest('.actions');
    if (row) {
      var saved = row.innerHTML;
      var done = document.createElement('span');
      done.className = 'why';
      done.textContent = '記録しました（開き直すと結果に反映されます）';
      row.innerHTML = '';
      row.appendChild(done);
      return function () { row.innerHTML = saved; };
    }
    return function () {};
  }
  document.addEventListener('click', function (ev) {
    var b = ev.target.closest ? ev.target.closest('button[data-do]') : null;
    if (!b || b.disabled) return;
    ev.preventDefault();
    var p = new URLSearchParams();
    Object.keys(b.dataset).forEach(function (k) { p.set(k, b.dataset[k]); });
    var wrap = b.closest('.rec');
    var input = wrap ? wrap.querySelector('input.reason') : null;
    if (input) {
      var why = input.value.trim();
      if (!why) {
        tell((input.getAttribute('placeholder') || '理由') + 'を書いてから押してください', true);
        input.focus();
        return;
      }
      p.set('reason', why);
    }
    b.disabled = true;
    post(p).then(function (j) {
      b.disabled = false;
      if (j && j.ok) {
        var restore = recorded(b);
        tell(j.message || '記録しました', false, j.undo ? { id: j.undo, restore: restore } : null);
      } else {
        tell((j && (j.message || j.error)) || '記録できませんでした', true);
      }
    }, function () {
      b.disabled = false;
      tell('記録の口につながりませんでした（サーバが止まっていないか確かめてください）。何も記録していません', true);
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
    // 前回見たときと比べるときだけ、そのあいだに付いた人の記録を出す
    let last_visit = matches!(base, Base::LastVisit { .. });
    let changes_of_human: Vec<HumanChange<'_>> = match &base {
        Base::LastVisit { script: b, .. } => human_changes(b, script),
        _ => Vec::new(),
    };
    let times: Option<&[AgentTimeRecord]> = last_visit.then_some(meta.agent_times.as_slice());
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
    let bucket_of = |e: &ScenarioEntry| views.get(e.id.as_str()).map_or(Bucket::Pending, |v| Bucket::of(script, v));
    let count = |b: Bucket| active.iter().filter(|e| bucket_of(e) == b).count();
    let tasks = collect_tasks(script, &report, token, &meta.approved_personas);
    let anchors = todo_anchors(&tasks);

    let mut h = String::new();
    h.push_str("<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n");
    h.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(h, "<title>{} の台本</title>", escape_html(&script.title()));
    let _ = writeln!(h, "<style>{STYLE}</style>\n</head>");
    match token {
        // `--serve`: 記録の送信に付ける合言葉はページに 1 つだけ埋め込む（ボタンの中のスクリプトが読む）
        Some(tok) => {
            let _ = writeln!(h, "<body data-record=\"{RECORD_PATH}\" data-token=\"{}\">", escape_html(tok));
            h.push_str("<div id=\"toast\" class=\"toast\" role=\"status\" aria-live=\"polite\"></div>\n");
        }
        None => h.push_str("<body>\n"),
    }
    h.push_str("<div class=\"wrap\">\n");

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
            "承認・人の確認・判断は、各項目のボタンでその場で記録できます（台本の中身は書き換えません）"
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
    let n_changes = entries.len() + changes_of_state.len() + changes_of_human.len();
    let list_changes = |h: &mut String| {
        h.push_str("<div class=\"card changes\">\n");
        for d in &entries {
            h.push_str(&change_item(d, script, base_script));
        }
        for c in &changes_of_state {
            h.push_str(&state_change_item(c, script, times));
        }
        for c in &changes_of_human {
            h.push_str(&human_change_item(c, script, &meta.agent_times));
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
    for b in [Bucket::Done, Bucket::Work, Bucket::Need, Bucket::Pending, Bucket::Undetailed] {
        let n = count(b);
        if n > 0 {
            let _ = writeln!(h, "<div style=\"width:{:.1}%;background:{}\"></div>", n as f64 * 100.0 / total as f64, b.fill());
        }
    }
    h.push_str("</div>\n<div class=\"legend\">\n");
    for b in [Bucket::Done, Bucket::Work, Bucket::Need, Bucket::Pending, Bucket::Undetailed] {
        let swatch = if b == Bucket::Undetailed { "#e7e5df" } else { b.fill() };
        let _ = writeln!(h, "<span><i style=\"background:{swatch}\"></i>{} <b>{}</b></span>", b.label(), count(b));
    }
    // 修正ループの順番待ち（空なら何も出さない）。
    let queued = crate::fix_queue::fix_queue(script).len();
    if queued > 0 {
        let _ = writeln!(h, "<span class=\"queue\" title=\"kantoku fix --queue で見られます\">修正ループの順番待ち <b>{queued}</b> 件</span>");
    }
    let _ = writeln!(h, "<span style=\"margin-left:auto\">見送り {} 本</span>", declined.len());
    h.push_str("</div>\n</div>\n");

    // CI の記録（by: ci の先行調査の結果と、state/ci-runs.json の組ごとの最新）。人の記録とは別の欄に出す。
    let ci_spikes: Vec<&SpikeView> = report.spikes.iter().filter(|s| s.ci_basis.is_some()).collect();
    if !ci_spikes.is_empty() || !report.ci_runs.is_empty() {
        let _ = writeln!(
            h,
            "<h2>{} <span class=\"count\">{}</span></h2>",
            crate::ci::CI_LABEL,
            ci_spikes.len() + report.ci_runs.len()
        );
        let _ = writeln!(
            h,
            "<p class=\"none\">CI の run を読んだ人やエージェントが残した記録です。{}ので、run の URL を開いて確かめられます。</p>",
            crate::ci::NOT_CHECKED_LABEL
        );
        h.push_str("<div class=\"card changes\">\n");
        for s in &ci_spikes {
            let _ = writeln!(
                h,
                "<div class=\"change\"><span class=\"tag t-spike\">先行調査</span><div>{} · {} · {}</div></div>",
                escape_html(&s.id),
                s.status.label(),
                escape_html(s.ci_basis.as_deref().unwrap_or_default())
            );
        }
        for r in &report.ci_runs {
            let who = r.actor.as_deref().map(|a| format!(" · {}", escape_html(a))).unwrap_or_default();
            let _ = writeln!(
                h,
                "<div class=\"change\"><span class=\"tag\">CI</span><div>{} · {} · {}{who} · {}</div></div>",
                escape_html(&r.repo),
                escape_html(&r.workflow),
                escape_html(&r.basis_text()),
                escape_html(&short_time(&r.at))
            );
        }
        h.push_str("</div>\n");
    }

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
    for b in [Bucket::Need, Bucket::Work, Bucket::Pending, Bucket::Undetailed, Bucket::Done] {
        let rows: Vec<&&ScenarioEntry> = active.iter().filter(|e| bucket_of(e) == b).collect();
        if active.is_empty() {
            break;
        }
        let title = format!("<span class=\"dot\" style=\"background:{}\"></span>{} {}", b.color(), b.label(), rows.len());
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
                h.push_str(&scenario_row(script, e, v, order_of(&e.id), &marks, token, &anchors));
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
            h.push_str(&persona_row(p, *a));
        }
    }
    if !approved.is_empty() {
        let _ = writeln!(h, "<div class=\"group-title\"><span class=\"dot\" style=\"background:var(--ok)\"></span>承認済み {}</div>", approved.len());
        for p in &approved {
            h.push_str(&persona_row(p, ApprovalStatus::Approved));
        }
    }
    h.push_str("</div>\n");
    // ペルソナのモーダル（「読む」「読んで承認する」で、ページを動かさずにその場で開く）
    for (p, a) in &pending {
        h.push_str(&persona_dialog(script, p, *a, meta.approved_personas.get(&p.id).map(String::as_str), token));
    }
    for p in &approved {
        h.push_str(&persona_dialog(script, p, ApprovalStatus::Approved, None, token));
    }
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
        for bad in ["http://", "https://", "<form", "<script src", "<link"] {
            assert!(!lower.contains(bad), "{bad} が入っている");
        }
        // ボタンは開閉（「読む」「閉じる」）だけで、記録のボタンは無い
        for word in ["承認する", "通った", "落ちた", "作り直しを頼む"] {
            assert!(!html.contains(&format!(">{word}</button>")), "記録のボタン「{word}」がある");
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
    fn persona_is_one_row_and_its_dialog_puts_top_and_hate_first_and_folds_the_rest() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let html = render_page(&p.script, Base::Script(&p.script), &meta());
        // 欄は 1 人 1 行（中身はその場に広げない）
        let section = between(&html, "<h2 id=\"persona\">", "<dialog");
        assert!(section.contains("承認待ち · まだ承認していない"));
        assert!(section.contains("data-open-dialog=\"persona-dlg-solo\">読む</button>"));
        assert!(!section.contains("ひとりで作る人。") && !section.contains("待たされること"));
        // 中身はモーダルの中
        let dlg = between(&html, "<dialog id=\"persona-dlg-solo\"", "</dialog>");
        let top = dlg.find("ひとりで作る人。").unwrap();
        let hate = dlg.find("待たされること").unwrap();
        let det = dlg.find("<details").unwrap();
        assert!(top < det && hate < det);
        let folded = &dlg[det..];
        assert!(folded.contains("<h4>前提知識</h4>") && folded.contains("<code>git</code> が分かる"));
        assert!(folded.contains("<h4>しないこと</h4>") && folded.contains("設定を書くこと"));
        // 書き出したページ（--out）では、モーダルに承認のボタンは無く、コマンドが出る
        assert!(dlg.contains("<code>daihon approve persona solo</code>") && !dlg.contains("<form"));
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

    fn load_with_detail(detail: &str) -> Project {
        let mut mem = MemSource::default();
        mem.insert("daihon/spec.md", "---\ndaihon: 2\nproject: demo\n---\n\n## 目的\n- 試す\n");
        mem.insert(
            "daihon/personas/solo.md",
            "---\nid: solo\nname: ひとり\n---\n\n## 人物像\nひとりで作る人。\n\n## 前提知識\n- `git` が分かる\n\n## 我慢できないこと\n- 待たされること\n\n## しないこと\n- 設定を書くこと\n",
        );
        mem.insert("daihon/scenarios.md", "## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        mem.insert("daihon/scenarios/a-b.md", detail);
        Project::load(&mem).unwrap()
    }

    const DETAIL_BASE: &str = "---\nid: a-b\n---\n\n## 概要\n試す。\n\n## 要件\n- r1: 動く\n\n## ステップ\n\n### Step 1: 試す\n- [auto] s1-c1: a を打つ → b が出る\n  - covers: r1\n- [auto] s1-c2: c を打つ → d が出る\n  - covers: r1\n";

    #[test]
    fn steps_change_reads_as_note_and_counts_with_ids_folded() {
        let old_detail = format!("{DETAIL_BASE}\n## 変更の要約\n- 2026-12-01: 最初の確認を書いた\n");
        let new_detail = format!(
            "{}\n## 変更の要約\n- 2026-12-01: 最初の確認を書いた\n- 2026-12-04: 出る文字を絞り、確認を足した\n- 2026-12-04: 二つ目の行\n- 崩れた行\n",
            DETAIL_BASE.replace("b が出る", "b だけが出る").replace(
                "  - covers: r1\n- [auto] s1-c2",
                "  - covers: r1\n- [auto] s1-c3: e を打つ → f が出る\n  - covers: r1\n- [auto] s1-c2"
            )
        );
        let old = load_with_detail(&old_detail);
        let new = load_with_detail(&new_detail);
        assert_eq!(new.script.scenario("a-b").unwrap().detail.as_ref().unwrap().change_notes.len(), 3);
        let html = render_page(&new.script, Base::Script(&old.script), &meta());
        let sec = between(&html, "<h2>HEAD と比べた変更", "<h2>進み具合");
        assert!(sec.contains("出る文字を絞り、確認を足した") && sec.contains("二つ目の行"), "{sec}");
        assert!(!sec.contains("最初の確認を書いた"), "{sec}");
        assert!(sec.contains("確認 1 個を追加、1 個を変更"), "{sec}");
        // ID は閉じた <details> の中にだけ
        let det = sec.find("<details class=\"chg-ids\">").unwrap();
        for id in ["s1-c1", "s1-c3"] {
            assert!(sec.find(id).unwrap() > det, "{id} が <details> の外にある: {sec}");
        }

        // 1 行を書かずに変えたときは件数だけ
        let plain = load_with_detail(&DETAIL_BASE.replace("d が出る", "d と e が出る"));
        let base = load_with_detail(DETAIL_BASE);
        let html = render_page(&plain.script, Base::Script(&base.script), &meta());
        let sec = between(&html, "<h2>HEAD と比べた変更", "<h2>進み具合");
        assert!(sec.contains("確認 1 個を変更") && !sec.contains("個を追加") && !sec.contains("chg-note"), "{sec}");
        assert!(sec.find("s1-c2").unwrap() > sec.find("<details class=\"chg-ids\">").unwrap());
    }

    #[test]
    fn change_notes_do_not_touch_hashes_or_diff() {
        let base = load_with_detail(DETAIL_BASE);
        let noted = load_with_detail(&format!("{DETAIL_BASE}\n## 変更の要約\n- 2026-12-04: 確認を足した\n"));
        assert_eq!(format!("{:?}", base.report.issues), format!("{:?}", noted.report.issues));
        assert!(diff(&base.script, &noted.script).is_empty());
        let hashes = |p: &Project| {
            p.script.scenario("a-b").unwrap().detail.as_ref().unwrap().steps.iter().flat_map(|s| s.checks.iter().map(|c| c.def_hash.clone())).collect::<Vec<_>>()
        };
        assert_eq!(hashes(&base), hashes(&noted));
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
        // フォームは使わず、ボタンの data-* と、ページに 1 つだけ埋め込んだ合言葉を、スクリプトが /record へ裏で送る
        assert!(!html.contains("<form"));
        assert!(html.contains("data-token=\"tok123\""));
        assert!(html.contains("fetch('/record'") && html.contains("role=\"status\""));
        assert!(html.contains("data-do=\"approve\" data-persona=\"solo\">承認する</button>"));
        assert!(!html.contains("<script src="));
        assert!(!html.contains("<code>daihon approve persona solo</code>"));
        // 承認のカードの「読んで承認する」で、ペルソナのモーダルが開き、その中でも承認できる
        assert!(html.contains("data-open-dialog=\"persona-dlg-solo\">読んで承認する</button>"));
        assert!(between(&html, "<dialog id=\"persona-dlg-solo\"", "</dialog>").contains(">承認する</button>"));
        let out = render_page(&p.script, Base::FirstVisit, &meta());
        assert!(!out.contains("<form"));
        for word in ["承認する", "通った", "落ちた", "作り直しを頼む"] {
            assert!(!out.contains(&format!(">{word}</button>")), "書き出したページに記録のボタン「{word}」がある");
        }
        assert!(out.contains("data-open-dialog=\"persona-dlg-solo\">読む</button>"));
        assert!(out.contains("daihon approve persona solo"));
    }

    #[test]
    fn changed_persona_marks_only_changed_lines() {
        let p = load("## シナリオ\n- `a-b` [P1] @solo: 試す\n");
        let persona = p.script.persona("solo").unwrap();
        // 行を消しただけの見出しは、見出しに印
        let approved = persona.raw.replace("- 設定を書くこと\n", "- 設定を書くこと\n- 古い行\n");
        let now = persona_sections(&persona.raw);
        assert_eq!(changed_sections(&now, &approved), vec!["しないこと".to_string()]);
        let dlg = persona_dialog(&p.script, persona, ApprovalStatus::Changed, Some(&approved), None);
        assert!(dlg.contains("<h4>しないこと <span class=\"tag t-chg\""));
        assert!(dlg.contains("<h4>前提知識</h4>"));
        assert!(dlg.contains("前回の承認から書き換わった"));
        assert!(dlg.contains("<details class=\"folded\" open>"));
        // 足した行には、その行にだけ印
        let approved = persona.raw.replace("- 設定を書くこと\n", "");
        let dlg = persona_dialog(&p.script, persona, ApprovalStatus::Changed, Some(&approved), None);
        assert_eq!(dlg.matches("t-chg").count(), 1, "{dlg}");
        assert!(dlg.contains("<li><span class=\"changed\">設定を書くこと</span> <span class=\"tag t-chg\""));
        assert!(dlg.contains("<h4>しないこと</h4>"));
    }

    #[test]
    fn split_and_inline() {
        assert_eq!(split_check("a を打つ → b が出る"), ("a を打つ", Some("b が出る")));
        assert_eq!(inline("`a<b` と `c"), "<code>a&lt;b</code> と `c");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
