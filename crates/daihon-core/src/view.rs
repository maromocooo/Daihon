//! 相手ごとの見せ方（仕様 10.2）。作業エージェント向けと Yakusha 向けの抜き出し。

use serde::Serialize;

use crate::derive::{CheckStatus, Status, StepView, status_report};
use crate::project::{CoreError, CoreResult};
use crate::script::{Dependency, Mode, Priority, Script};

/// 作業エージェントに渡すもの: spec の目的、担当シナリオの行と詳細（要件・手順）、そのシナリオの状態の要約。
#[derive(Debug, Clone, Serialize)]
pub struct WorkerContext {
    pub project: String,
    pub purpose: Option<String>,
    pub scenario: String,
    pub summary: String,
    pub priority: Option<Priority>,
    pub personas: Vec<String>,
    pub status: Status,
    pub overview: String,
    pub requirements: Vec<(String, String)>,
    pub steps: Vec<StepView>,
    pub blocked_by: Vec<Dependency>,
}

impl WorkerContext {
    /// Markdown にする。
    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("# 担当シナリオ: {} — {}\n\n", self.scenario, self.summary));
        out.push_str(&format!("- プロジェクト: {}\n", self.project));
        if let Some(p) = self.priority {
            out.push_str(&format!("- 優先度: {p}\n"));
        }
        if !self.personas.is_empty() {
            out.push_str(&format!("- ペルソナ: {}\n", self.personas.iter().map(|p| format!("@{p}")).collect::<Vec<_>>().join(" ")));
        }
        out.push_str(&format!("- 状態: {}\n", self.status.label()));
        if !self.blocked_by.is_empty() {
            out.push_str(&format!(
                "- 依存待ち: {}（結果が出るまで着手しない）\n",
                self.blocked_by.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
            ));
        }
        if let Some(purpose) = &self.purpose {
            out.push_str(&format!("\n## プロジェクトの目的\n{purpose}\n"));
        }
        out.push_str(&format!("\n## 概要\n{}\n", self.overview));
        if !self.requirements.is_empty() {
            out.push_str("\n## 要件\n");
            for (id, text) in &self.requirements {
                out.push_str(&format!("- {id}: {text}\n"));
            }
        }
        out.push_str("\n## ステップ（チェックの状態つき）\n");
        for step in &self.steps {
            out.push_str(&format!("\n### Step {}: {}（{}）\n", step.number, step.title, step.status));
            for c in &step.checks {
                let mode = match c.mode {
                    Mode::Manual if c.reasons.is_empty() => "manual".to_string(),
                    Mode::Manual => format!("manual:{}", c.reasons.join(",")),
                    m => m.as_str().to_string(),
                };
                out.push_str(&format!("- [{mode}] {}: {} — {}\n", c.id, c.text, c.status.label()));
                if c.status == CheckStatus::Failed
                    && let Some(s) = c.record.as_ref().and_then(|r| r.evidence.summary.as_ref())
                {
                    out.push_str(&format!("  - 失敗の理由: {s}\n"));
                }
            }
        }
        out.push_str("\n（チェックを付けるのは Kantoku の見張り役だけ。作業エージェントは台本ディレクトリに書き込まない。）\n");
        out
    }
}

/// 作業エージェント向けの抜き出し。
pub fn worker_context(script: &Script, scenario: &str) -> CoreResult<WorkerContext> {
    let e = script.scenario(scenario).ok_or_else(|| CoreError::Invalid(format!("シナリオ `{scenario}` がありません")))?;
    let report = status_report(script);
    let view = report.scenario(scenario).cloned().ok_or_else(|| CoreError::Invalid(scenario.to_string()))?;
    let detail = e.detail.as_ref();
    Ok(WorkerContext {
        project: script.title(),
        purpose: script.spec.as_ref().map(|s| s.purpose.clone()),
        scenario: e.id.clone(),
        summary: e.summary.clone(),
        priority: e.priority,
        personas: e.personas.clone(),
        status: view.status,
        overview: detail.map(|d| d.overview.clone()).unwrap_or_default(),
        requirements: detail.map(|d| d.requirements.iter().map(|r| (r.id.clone(), r.text.clone())).collect()).unwrap_or_default(),
        steps: view.steps,
        blocked_by: view.blocked_by,
    })
}

/// Yakusha に渡すもの: ペルソナのファイルと、シナリオの行の説明と `## 概要` だけ。手順・要件・状態は渡さない。
#[derive(Debug, Clone, Serialize)]
pub struct YakushaContext {
    pub persona: String,
    /// ペルソナのファイル全体。
    pub persona_markdown: String,
    pub summary: String,
    pub overview: String,
}

impl YakushaContext {
    pub fn render_markdown(&self) -> String {
        format!(
            "# あなたが演じるペルソナ\n\n{}\n\n# やりたいこと\n\n{}\n\n{}\n",
            self.persona_markdown.trim_end(),
            self.summary,
            self.overview
        )
    }
}

/// Yakusha 向けの抜き出し。`persona` を省くと先頭のペルソナ（主なペルソナ）。
pub fn yakusha_context(script: &Script, scenario: &str, persona: Option<&str>) -> CoreResult<YakushaContext> {
    let e = script.scenario(scenario).ok_or_else(|| CoreError::Invalid(format!("シナリオ `{scenario}` がありません")))?;
    let pid = match persona {
        Some(p) if e.personas.iter().any(|x| x == p) => p.to_string(),
        Some(p) => return Err(CoreError::Invalid(format!("ペルソナ `{p}` は `{scenario}` の行にありません"))),
        None => e.primary_persona().map(str::to_string).ok_or_else(|| CoreError::Invalid(format!("`{scenario}` にペルソナがありません")))?,
    };
    let p = script.persona(&pid).ok_or_else(|| CoreError::Invalid(format!("ペルソナ `{pid}` のファイルがありません")))?;
    Ok(YakushaContext {
        persona: pid,
        persona_markdown: p.raw.clone(),
        summary: e.summary.clone(),
        overview: e.detail.as_ref().map(|d| d.overview.clone()).unwrap_or_default(),
    })
}

/// 次に着手するシナリオ（依存を満たし、詳細があり、まだ通っていないもののうち、優先度が高く一覧の上にあるもの）。
pub fn next_actionable(script: &Script) -> Option<String> {
    let report = status_report(script);
    let mut candidates: Vec<(u8, usize, String)> = report
        .scenarios
        .iter()
        .enumerate()
        .filter(|(_, v)| v.blocked_by.is_empty())
        .filter(|(_, v)| matches!(v.status, Status::Failed | Status::InProgress | Status::Pending))
        .map(|(i, v)| (v.priority.map_or(9, |p| p as u8), i, v.id.clone()))
        .collect();
    candidates.sort();
    candidates.into_iter().next().map(|c| c.2)
}
