//! CI の run を根拠にした記録（仕様 18.1 の `by: ci` と 18.8 の `state/ci-runs.json`）。
//!
//! * CI の run を読んで分かったことを、人の確認とは見分けがつく形（`by: ci`）で、run の URL と
//!   commit つきで残す。道具（Daihon）は run を確かめない（GitHub を見に行かない）ので、記録には
//!   いつも `run_checked: false` が付き、見せるときは「道具は run を確かめていない」と出す。
//! * テストの数（通過と失敗）は、打った人がログの `test result:` を読んで渡したときだけ残す。
//!   数が無い記録は「テストの数は読んでいない」と出し、結論の `success` をテストが通ったとは言わない。
//! * 打てるのは、人（目印なし）と、目印 `DAIHON_AGENT` のあるエージェント。`actor` は目印の値、
//!   目印が無ければ `owner`。中から呼ばれた印 [`INSIDE_RUN_ENV`] があるときは断る（何も書かない）。
//! * CI の記録は人の記録ではないので、人の記録の控え（[`crate::human_log`]）には足さない。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::common::{atomic_write, is_rfc3339, now_rfc3339};
use crate::project::{CoreError, CoreResult, Project};
use crate::script::Version;
use crate::state::{By, Evidence, to_json_string};

/// CI の記録のファイル（`state/` からの相対パス）。
pub const CI_RUNS_FILE: &str = "ci-runs.json";

/// 中から呼ばれた印の環境変数（Kantoku が、見張りや修正ループの中で動かすプロセスに付ける）。
/// 空でなければ、CI の記録は断る。
pub const INSIDE_RUN_ENV: &str = "GEKIDAN_INSIDE_RUN";

/// CI の記録であることを示す語（`daihon ci list`・`daihon status`・ページで必ず出す）。
pub const CI_LABEL: &str = "CI の記録";
/// 道具が run を確かめていないことを示す語。
pub const NOT_CHECKED_LABEL: &str = "道具は run を確かめていない";
/// テストの数が無い記録に出す語。
pub const NO_TESTS_LABEL: &str = "テストの数は読んでいない";

/// テストの数（ログの `test result:` を読んで、打った人が渡す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiTests {
    pub passed: u64,
    pub failed: u64,
}

impl CiTests {
    /// `<通過>,<失敗>`（どちらも 0 以上の整数）を読む。
    pub fn parse(s: &str) -> Result<Self, String> {
        let bad = || format!("テストの数は `<通過>,<失敗>`（どちらも 0 以上の整数。例: 96,0）で渡してください（実際: {s}）");
        let (a, b) = s.split_once(',').ok_or_else(bad)?;
        let num = |t: &str| {
            let t = t.trim();
            if t.is_empty() || !t.bytes().all(|c| c.is_ascii_digit()) {
                return Err(bad());
            }
            t.parse::<u64>().map_err(|_| bad())
        };
        Ok(Self { passed: num(a)?, failed: num(b)? })
    }

    pub fn label(&self) -> String {
        format!("テスト 通過 {}・失敗 {}", self.passed, self.failed)
    }
}

/// テストの数の見せ方（無ければ「テストの数は読んでいない」）。
pub fn tests_label(tests: Option<&CiTests>) -> String {
    tests.map_or_else(|| NO_TESTS_LABEL.to_string(), CiTests::label)
}

fn is_name_part(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

/// run の URL（`https://github.com/<所有者>/<名前>/actions/runs/<数字>`）から `<所有者>/<名前>` を読む。
pub fn parse_run_url(url: &str) -> Result<String, String> {
    let bad = || format!("run の URL は `https://github.com/<所有者>/<名前>/actions/runs/<数字>` の形で渡してください（実際: {url}）");
    let rest = url.strip_prefix("https://github.com/").ok_or_else(bad)?;
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [owner, name, "actions", "runs", id]
            if is_name_part(owner) && is_name_part(name) && !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()) =>
        {
            Ok(format!("{owner}/{name}"))
        }
        _ => Err(bad()),
    }
}

/// commit が 7〜40 桁の 16 進か。
pub fn is_commit(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn check_commit(s: &str) -> Result<(), String> {
    if is_commit(s) {
        Ok(())
    } else {
        Err(format!("commit は 7〜40 桁の 16 進で渡してください（実際: {s}）"))
    }
}

/// 結論とテストの数の組み合わせ（`success` なのにテストの失敗が 1 以上なら断る）。
fn check_conclusion(conclusion: &str, tests: Option<&CiTests>) -> Result<(), String> {
    if conclusion.is_empty() || !conclusion.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
        return Err(format!("結論は CI の結論の語（success・failure・cancelled など）で渡してください（実際: {conclusion}）"));
    }
    if conclusion == "success"
        && let Some(t) = tests
        && t.failed > 0
    {
        return Err(format!(
            "結論が success なのにテストの失敗が {} 件あります（ログの test result: を読み直してください。テストが落ちても成功になる CI は、結論ではなく数を信じます）",
            t.failed
        ));
    }
    Ok(())
}

/// いまのプロセスに中から呼ばれた印があれば、断る理由を返す（理由には印の名前が入る）。
pub fn refuse_if_inside_run(what: &str) -> Result<(), String> {
    match std::env::var(INSIDE_RUN_ENV).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
        Some(v) => Err(format!(
            "{what}は記録しませんでした: 環境変数 {INSIDE_RUN_ENV}={v} が付いています（見張りや修正ループの中から呼ばれた）。\
             CI の記録は、中からは付けません。外の端末で打ってください"
        )),
        None => Ok(()),
    }
}

/// CI の記録の `actor`（目印 `DAIHON_AGENT` の値、無ければ `owner`）。
pub fn ci_actor() -> String {
    crate::human_log::agent_mark().unwrap_or_else(|| "owner".to_string())
}

/// CI の run を根拠にした根拠（`evidence`）の、CI の欄だけを確かめて埋める（先行調査の結果に使う）。
/// 確かめるのは r2 と同じ: run の URL・commit・テストの数。
pub fn ci_evidence(summary: &str, run_url: &str, commit: &str, tests: Option<&str>) -> Result<Evidence, String> {
    parse_run_url(run_url)?;
    check_commit(commit)?;
    let tests = tests.map(CiTests::parse).transpose()?;
    Ok(Evidence {
        summary: Some(summary.to_string()),
        run_url: Some(run_url.to_string()),
        commit: Some(commit.to_string()),
        tests,
        run_checked: Some(false),
        ..Default::default()
    })
}

/// `by: ci` の記録の根拠の不足と形の誤り（`V2-STATE-RECORD` に出す文）。`by` が `ci` でなければ空。
pub fn ci_evidence_problems(by: By, ev: &Evidence) -> Vec<String> {
    if by != By::Ci {
        return Vec::new();
    }
    let mut out = Vec::new();
    match ev.run_url.as_deref() {
        None => out.push("by: ci の記録には evidence.run_url が必要です".to_string()),
        Some(u) => {
            if let Err(e) = parse_run_url(u) {
                out.push(format!("evidence.run_url: {e}"));
            }
        }
    }
    match ev.commit.as_deref() {
        None => out.push("by: ci の記録には evidence.commit が必要です".to_string()),
        Some(c) if !is_commit(c) => out.push(format!("evidence.commit は 7〜40 桁の 16 進です（実際: {c}）")),
        Some(_) => {}
    }
    if ev.run_checked.is_none() {
        out.push("by: ci の記録には evidence.run_checked が必要です".to_string());
    }
    out
}

/// CI の根拠を 1 行で見せる文（「CI の記録」・run の URL・commit の頭 7 文字・結論・テストの数・道具が確かめたか）。
/// HTML にするときは呼ぶ側でエスケープする。
pub fn basis_text(run_url: Option<&str>, commit: Option<&str>, conclusion: Option<&str>, tests: Option<&CiTests>, run_checked: Option<bool>) -> String {
    let mut parts = vec![CI_LABEL.to_string()];
    if let Some(u) = run_url {
        parts.push(u.to_string());
    }
    if let Some(c) = commit {
        parts.push(format!("commit {}", short_commit(c)));
    }
    if let Some(c) = conclusion {
        parts.push(format!("結論 {c}"));
    }
    parts.push(tests_label(tests));
    parts.push(if run_checked == Some(true) { "道具が run を確かめた".to_string() } else { NOT_CHECKED_LABEL.to_string() });
    parts.join(" · ")
}

/// `by: ci` の根拠を 1 行で見せる文（先行調査の結果など）。
pub fn evidence_basis_text(ev: &Evidence) -> String {
    basis_text(ev.run_url.as_deref(), ev.commit.as_deref(), None, ev.tests.as_ref(), ev.run_checked)
}

/// commit の頭 7 文字。
pub fn short_commit(c: &str) -> &str {
    c.get(..7).unwrap_or(c)
}

/// CI の run の記録 1 件（`state/ci-runs.json` の `runs` の要素）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CiRun {
    /// `<所有者>/<名前>`（run の URL から読む）。
    pub repo: String,
    /// ワークフローのファイル名（例: `ci.yml`）。
    pub workflow: String,
    pub run_url: String,
    pub commit: String,
    /// CI の結論（`success`・`failure` など）。
    pub conclusion: String,
    /// テストの数（渡したときだけ）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<CiTests>,
    /// いつも `ci`。
    pub by: By,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub at: String,
    /// 道具が run を確かめたか（いまの道具は確かめないので、いつも `false`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_checked: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CiRun {
    /// 1 行で見せる文。
    pub fn basis_text(&self) -> String {
        basis_text(Some(&self.run_url), Some(&self.commit), Some(&self.conclusion), self.tests.as_ref(), self.run_checked)
    }

    /// 記録の形の誤り（`V2-STATE-RECORD` に出す文）。
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.by != By::Ci {
            out.push(format!("CI の記録の by は ci です（実際: {}）", self.by));
        }
        match parse_run_url(&self.run_url) {
            Ok(repo) if repo != self.repo => out.push(format!("repo `{}` が run の URL の `{repo}` と違います", self.repo)),
            Ok(_) => {}
            Err(e) => out.push(e),
        }
        if let Err(e) = check_commit(&self.commit) {
            out.push(e);
        }
        if self.workflow.trim().is_empty() {
            out.push("workflow が空です".to_string());
        }
        if let Err(e) = check_conclusion(&self.conclusion, self.tests.as_ref()) {
            out.push(e);
        }
        if !is_rfc3339(&self.at) {
            out.push(format!("`at`（{}）は時差つきの RFC 3339 で書いてください", self.at));
        }
        if self.run_checked.is_none() {
            out.push("CI の記録には run_checked が必要です".to_string());
        }
        out
    }
}

fn two() -> u32 {
    2
}

/// `state/ci-runs.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CiRuns {
    #[serde(default = "two")]
    pub daihon: u32,
    /// 古い順。前の記録は消さずに後ろに足す。
    #[serde(default)]
    pub runs: Vec<CiRun>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for CiRuns {
    fn default() -> Self {
        Self { daihon: 2, runs: Vec::new(), extra: Map::new() }
    }
}

impl CiRuns {
    /// リポジトリとワークフローの組ごとに最新の 1 件（組がはじめて出た順）。
    pub fn latest(&self) -> Vec<&CiRun> {
        let mut out: Vec<&CiRun> = Vec::new();
        for r in &self.runs {
            match out.iter_mut().find(|x| x.repo == r.repo && x.workflow == r.workflow) {
                Some(slot) => *slot = r,
                None => out.push(r),
            }
        }
        out
    }
}

/// CI の run の記録の入力（`daihon ci record`）。
#[derive(Debug, Clone, Default)]
pub struct CiRunInput {
    pub run_url: String,
    pub workflow: String,
    pub commit: String,
    pub conclusion: String,
    /// `<通過>,<失敗>`。
    pub tests: Option<String>,
    /// 省略時は [`ci_actor`]。
    pub actor: Option<String>,
    /// 省略時は今の日時。
    pub at: Option<String>,
}

impl CiRunInput {
    /// 入力を確かめて、記録 1 件にする（書かない）。
    pub fn to_run(&self) -> Result<CiRun, String> {
        let repo = parse_run_url(&self.run_url)?;
        let workflow = self.workflow.trim();
        if workflow.is_empty() || workflow.contains(char::is_whitespace) || workflow.contains('/') {
            return Err(format!("ワークフローはファイル名（例: ci.yml）で渡してください（実際: {}）", self.workflow));
        }
        check_commit(&self.commit)?;
        let tests = self.tests.as_deref().map(CiTests::parse).transpose()?;
        check_conclusion(&self.conclusion, tests.as_ref())?;
        let at = self.at.clone().unwrap_or_else(now_rfc3339);
        if !is_rfc3339(&at) {
            return Err("at は時差つきの RFC 3339 で書いてください".into());
        }
        Ok(CiRun {
            repo,
            workflow: workflow.to_string(),
            run_url: self.run_url.clone(),
            commit: self.commit.clone(),
            conclusion: self.conclusion.clone(),
            tests,
            by: By::Ci,
            actor: Some(self.actor.clone().unwrap_or_else(ci_actor)),
            at,
            run_checked: Some(false),
            extra: Map::new(),
        })
    }
}

impl Project {
    fn ci_runs_rel(&self) -> String {
        format!("{}/{CI_RUNS_FILE}", self.script.state_dir())
    }

    /// CI の run の記録を `state/ci-runs.json` の後ろに足す。入力が誤っていれば何も書かずに断る。
    /// 書く前にディスクから読み直す（ほかの書き手が足した記録を消さないため）。
    pub fn record_ci_run(&mut self, input: &CiRunInput) -> CoreResult<CiRun> {
        if self.script.version != Version::V2 {
            return Err(CoreError::Unsupported("CI の記録は v2 の台本だけで使えます".into()));
        }
        if self.root.as_os_str().is_empty() {
            return Err(CoreError::Unsupported("メモリから読んだ台本には書き込めません".into()));
        }
        let run = input.to_run().map_err(CoreError::Invalid)?;
        let rel = self.ci_runs_rel();
        let path = self.abs(&rel);
        let mut runs = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<CiRuns>(&text)
                .map_err(|e| CoreError::Invalid(format!("{rel} を読めません（直してから記録してください）: {e}")))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => CiRuns::default(),
            Err(e) => return Err(CoreError::Io(format!("{rel}: {e}"))),
        };
        runs.runs.push(run.clone());
        atomic_write(&path, &to_json_string(&runs)).map_err(|e| CoreError::Io(format!("{rel}: {e}")))?;
        self.script.state.ci_runs = runs;
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_run_urls() {
        assert_eq!(parse_run_url("https://github.com/example/sample-cli/actions/runs/1001").unwrap(), "example/sample-cli");
        for bad in [
            "https://example.com/runs/1001",
            "https://github.com/example/sample-cli/actions/runs/",
            "https://github.com/example/sample-cli/actions/runs/12a",
            "https://github.com/example/actions/runs/1",
            "http://github.com/example/sample-cli/actions/runs/1",
            "https://github.com/example/sample-cli/actions/runs/1/attempts/2",
        ] {
            assert!(parse_run_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_commits_and_tests() {
        assert!(is_commit("0123456"));
        assert!(is_commit("0123456789abcdef0123456789abcdef01234567"));
        assert!(!is_commit("012345"));
        assert!(!is_commit("xyz"));
        assert!(!is_commit("0123456789abcdef0123456789abcdef012345678"));
        assert_eq!(CiTests::parse("96,0").unwrap(), CiTests { passed: 96, failed: 0 });
        assert!(CiTests::parse("96").is_err());
        assert!(CiTests::parse("-1,0").is_err());
        assert!(CiTests::parse("1,2,3").is_err());
    }

    #[test]
    fn refuses_success_with_failed_tests() {
        let input = CiRunInput {
            run_url: "https://github.com/example/sample-cli/actions/runs/1001".into(),
            workflow: "ci.yml".into(),
            commit: "0123456".into(),
            conclusion: "success".into(),
            tests: Some("95,1".into()),
            actor: Some("t".into()),
            at: None,
        };
        assert!(input.to_run().is_err());
        let ok = CiRunInput { conclusion: "failure".into(), ..input };
        let run = ok.to_run().unwrap();
        assert_eq!(run.by, By::Ci);
        assert_eq!(run.run_checked, Some(false));
        assert!(run.problems().is_empty());
    }

    #[test]
    fn latest_per_repo_and_workflow() {
        let mk = |n: u32, wf: &str| {
            CiRunInput {
                run_url: format!("https://github.com/example/sample-cli/actions/runs/{n}"),
                workflow: wf.into(),
                commit: "0123456".into(),
                conclusion: "success".into(),
                tests: None,
                actor: Some("t".into()),
                at: None,
            }
            .to_run()
            .unwrap()
        };
        let runs = CiRuns { runs: vec![mk(1, "ci.yml"), mk(2, "ci.yml"), mk(3, "quick-start.yml")], ..Default::default() };
        let latest: Vec<&str> = runs.latest().iter().map(|r| r.run_url.as_str()).collect();
        assert_eq!(latest, vec!["https://github.com/example/sample-cli/actions/runs/2", "https://github.com/example/sample-cli/actions/runs/3"]);
        assert!(runs.latest()[1].basis_text().contains(NO_TESTS_LABEL));
    }

    #[test]
    fn ci_evidence_must_have_url_commit_and_checked() {
        let ev = ci_evidence("x", "https://github.com/example/sample-cli/actions/runs/1", "0123456", Some("1,0")).unwrap();
        assert!(ci_evidence_problems(By::Ci, &ev).is_empty());
        let mut missing = ev.clone();
        missing.run_url = None;
        assert_eq!(ci_evidence_problems(By::Ci, &missing).len(), 1);
        assert!(ci_evidence_problems(By::Human, &missing).is_empty());
        assert!(evidence_basis_text(&ev).contains(NOT_CHECKED_LABEL));
    }
}
