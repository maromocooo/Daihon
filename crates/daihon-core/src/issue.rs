//! 形式チェックの指摘と、規則コード・重さの表（仕様 20 章）。
//!
//! 重さはこの表だけで決める。仮決めを覆すときはここを直す。

use std::fmt;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Error => "エラー",
            Severity::Warning => "警告",
        })
    }
}

/// 規則 1 つ。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Rule {
    pub code: &'static str,
    pub severity: Severity,
    pub summary: &'static str,
}

use Severity::{Error as E, Warning as W};

const fn r(code: &'static str, severity: Severity, summary: &'static str) -> Rule {
    Rule { code, severity, summary }
}

/// 規則の表。
pub const RULES: &[Rule] = &[
    r("V1-FORMAT", E, "v1 の形式エラー（1〜7 章）"),
    r("V1-LENIENT", W, "v1 として寛容に読んだ（仕様にない記号や書き方）"),
    r("V2-LAYOUT-VERSION", E, "spec.md の daihon がない、または 2 でない"),
    r("V2-LAYOUT-MISSING", E, "scenarios.md がない"),
    r("V2-LAYOUT-V1-LEFTOVER", W, "v2 なのに v1 の scenarios_dir に .md が残っている"),
    r("V2-LAYOUT-UNKNOWN", W, "仕様にないファイルがある"),
    r("V2-SPEC-FM", E, "spec.md の front matter が不正"),
    r("V2-SPEC-PURPOSE", E, "## 目的 がない・空"),
    r("V2-PERSONA-FM", E, "ペルソナの front matter が不正"),
    r("V2-PERSONA-SECTION", E, "ペルソナの必須の見出しがない・空"),
    r("V2-PERSONA-UNUSED", W, "どの稼働中のシナリオからも参照されないペルソナ"),
    r("V2-LIST-SYNTAX", E, "一覧に許されない見出し・行・front matter"),
    r("V2-LIST-ROW", E, "一覧の行の文法に合わない"),
    r("V2-LIST-SUBLINE", E, "一覧の補助行が不正"),
    r("V2-LIST-DUP-ID", E, "シナリオの id が重複している、または先行調査の id と重なる"),
    r("V2-LIST-PERSONA", E, "ペルソナがない・存在しない・重複している"),
    r("V2-LIST-REASON", E, "見送りの行に reason がない"),
    r("V2-LIST-RISK", E, "未知のリスクフラグ"),
    r("V2-LIST-AFTER", E, "依存先がない・自分自身・循環"),
    r("V2-LIST-AFTER-DECLINED", W, "見送ったシナリオに依存している"),
    r("V2-LIST-RISK-NOSPIKE", W, "リスクフラグがあるのに先行調査への依存がない"),
    r("V2-LIST-LONG", W, "説明が 80 文字を超える"),
    r("V2-LIST-EMPTY", W, "稼働中のシナリオが 1 つもない"),
    r("V2-DETAIL-ORPHAN", E, "一覧にない id の詳細ファイル"),
    r("V2-DETAIL-FM", E, "詳細ファイルの front matter が不正"),
    r("V2-DETAIL-SECTION", E, "詳細ファイルの見出しが不正"),
    r("V2-DETAIL-REQ", E, "要件の行が不正"),
    r("V2-DETAIL-STEP", E, "ステップが不正"),
    r("V2-DETAIL-OVERVIEW-CODE", W, "## 概要 にインラインコードがある（操作手順を書いていないか）"),
    r("V2-CHECK-SYNTAX", E, "チェック行の文法"),
    r("V2-CHECK-DUP-ID", E, "シナリオの中でチェック・要件の id が重複している"),
    r("V2-CHECK-ARROW", E, "操作と期待の区切りが 1 つでない、どちらかが空"),
    r("V2-CHECK-MODE", E, "人が要る理由・foundation の付け方が不正"),
    r("V2-CHECK-COVERS", E, "covers が存在しない要件を指す、補助行が不正"),
    r("V2-CHECK-SPIKE", E, "spike の補助行が manual 以外のチェックにある、存在しない先行調査を指す"),
    r("V2-CHECK-STEPS", E, "steps・ok が自動の確認にある、steps が 3 手を超える、title・steps・ok の値が空"),
    r("V2-CHECK-TITLE", W, "見出し（title）の無い人の確認"),
    r("V2-CHECK-MANUAL-REASON", W, "理由のない [manual]"),
    r("V2-CHECK-TESTONLY", W, "テストがあることだけを確かめる文"),
    r("V2-REQ-UNCOVERED", W, "どのチェックにも覆われない要件"),
    r("V2-RISK-IMPLIED", W, "当然立つはずのリスクフラグがない"),
    r("V2-SPIKE-FM", E, "先行調査の front matter が不正"),
    r("V2-SPIKE-SECTION", E, "先行調査の見出しが不正"),
    r("V2-SPIKE-QUESTION", W, "問いが疑問の形で終わっていない"),
    r("V2-SPIKE-UNUSED", W, "どの稼働中のシナリオからも依存されない先行調査"),
    r("V2-TRIAGE-ROW", E, "仕分けの行が不正"),
    r("V2-TRIAGE-REF", E, "applied の反映先がない・存在しない"),
    r("V2-TRIAGE-UNKNOWN", W, "発見ファイルのない id を仕分けている"),
    r("V2-STATE-JSON", E, "状態の JSON が不正"),
    r("V2-STATE-RECORD", E, "記録が不正"),
    r("V2-STATE-MANUAL-PASS", E, "[manual] のチェックを human・legacy 以外が passed にしている"),
    r("V2-STATE-FOUNDATION", E, "土台確認の記録が不正"),
    r("V2-STATE-SPIKE", E, "先行調査の結果が不正"),
    r("V2-STATE-SPIKE-NOUNMET", W, "no_go なのに unmet の合格条件がない"),
    r("V2-STATE-APPROVAL", E, "approvals.json が不正"),
    r("V2-STATE-FINDING", E, "発見が不正"),
    r("V2-STATE-ORPHAN", W, "中身にないものの状態がある"),
    r("V2-STATE-SCRIPT", W, "再実行用スクリプトがない・見出し行がない・古い"),
    r("V2-CONTENT-TODO", W, "中身に TODO(sakka) が残っている"),
];

/// コードから規則を引く。
pub fn rule(code: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.code == code)
}

/// 指摘 1 つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub severity: Severity,
    /// リポジトリのルートからの相対パス。
    pub path: Option<String>,
    pub line: Option<usize>,
    pub message: String,
}

impl Issue {
    /// 規則の表から重さを決めて指摘を作る。表にないコードはエラーとして扱う。
    pub fn new(code: &'static str, path: Option<&str>, line: Option<usize>, message: impl Into<String>) -> Self {
        debug_assert!(rule(code).is_some(), "unknown rule code {code}");
        let severity = rule(code).map_or(Severity::Error, |r| r.severity);
        Self {
            code,
            severity,
            path: path.map(str::to_string),
            line,
            message: message.into(),
        }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.path, self.line) {
            (Some(p), Some(l)) => write!(f, "{p}:{l}: ")?,
            (Some(p), None) => write!(f, "{p}: ")?,
            (None, Some(l)) => write!(f, "line {l}: ")?,
            (None, None) => {}
        }
        write!(f, "{} [{}] {}", self.severity, self.code, self.message)
    }
}

/// 指摘の一覧。
#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn errors(&self) -> usize {
        self.issues.iter().filter(|i| i.is_error()).count()
    }

    pub fn warnings(&self) -> usize {
        self.issues.len() - self.errors()
    }

    pub fn is_ok(&self) -> bool {
        self.errors() == 0
    }

    /// 指定したコードの指摘の数。
    pub fn count(&self, code: &str) -> usize {
        self.issues.iter().filter(|i| i.code == code).count()
    }

    pub(crate) fn sort(&mut self) {
        self.issues.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then(a.line.unwrap_or(0).cmp(&b.line.unwrap_or(0)))
                .then(a.code.cmp(b.code))
                .then(a.message.cmp(&b.message))
        });
        self.issues.dedup();
    }
}
