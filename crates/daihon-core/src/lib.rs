//! Daihon の台本形式（v1・v2）を解釈する共通クレート。
//!
//! - 版の判定と読み込み: [`Project`]（寛容に読み、モデルと指摘の両方を返す）
//! - 形式チェック: [`Report`]・[`RULES`]（規則コードと重さの表）
//! - 状態の導出: [`status_report`]
//! - 状態の読み書き: [`Project::record_check`] など（`record` モジュール）
//! - 修正ループの順番待ち（`state/fix-queue.json`）: [`fix_queue`]・[`Project::enqueue_fix`]・[`Project::enqueue_build`]・[`Project::dequeue_fix`]
//! - 相手ごとの見せ方: [`worker_context`]・[`yakusha_context`]
//! - 差分: [`diff`]。git の過去の時点の台本は [`git_source_at`]・[`Project::at_git_rev`]、比べる相手がないときは [`Project::empty_v2`]
//! - ブラウザで見る 1 枚のページ: [`build_page`]・[`render_page`]・[`page_from_root`]（`daihon view` と Kantoku のアプリが使う）。
//!   見た回の記録は [`visit`]、`--serve` の受け口（合言葉の確かめと記録の書き込み）は [`viewserve`]
//! - CI の run を根拠にした記録（`by: ci`・`state/ci-runs.json`）: [`ci`]・[`Project::record_ci_run`]
//! - 人の記録の控えと、エージェントの目印（人の記録を断る）: [`human_log`]
//! - 原本の場所（試験台・見本の原本）の指紋と、変わった原本の場所のファイル: [`originals`]
//! - 仕様の本文: [`SPEC_MARKDOWN`]
//!
//! `model` は v1（1 ファイル 1 シナリオ）の厳密な読み書きと形式チェック（従来の `daihon::model`）。

pub mod choice;
pub mod ci;
pub mod common;
pub mod config;
pub mod derive;
pub mod diff;
pub mod fix_queue;
pub mod git;
pub mod human_log;
pub mod issue;
pub mod legacy;
pub(crate) mod md;
pub mod model;
pub mod originals;
pub mod page;
pub mod project;
pub mod record;
pub mod scaffold;
pub mod script;
pub mod source;
pub mod state;
pub mod statelock;
pub mod v2;
pub(crate) mod validate;
pub mod view;
pub mod viewserve;
pub mod visit;

pub use config::CoreConfig;
pub use derive::{
    ApprovalStatus, CheckStatus, ScenarioView, SpikeStatus, Status, StatusReport, approval_status, spike_status,
    status_report, status_report_at, untriaged_findings,
};
pub use diff::{DiffEntry, DiffKind, diff, render_diff};
pub use fix_queue::{Enqueued, FixQueue, FixQueueEntry, FixReason, QueuedCheck, QueuedScenario, failure_reason, fix_queue};
pub use git::git_source_at;
pub use page::{Base, DEFAULT_SINCE, PageMeta, PageOptions, RECORD_PATH, build_page, page_from_root, render_page};
pub use issue::{Issue, RULES, Report, Rule, Severity};
pub use project::{CoreError, CoreResult, Detected, Project, detect, find_v2_dir};
pub use record::{CheckRecord, SpikeResultInput};
pub use script::{Check, Dependency, Detail, Mode, Persona, ScenarioEntry, Script, Spike, Version};
pub use source::{FsSource, MemSource, ScriptSource};
pub use state::{By, Evidence, Finding, FindingFrom, Outcome, Record, RecordState, Rehearsal, SpikeVerdict, VirtualGap};
pub use viewserve::{RecordAction, ServeOptions, ViewRequest, ViewResponse, apply_record, handle_request, new_page_token, verify_page_token};
pub use visit::{DEFAULT_VISIT_GAP, parse_visit_gap};
pub use view::{WorkerContext, YakushaContext, next_actionable, worker_context, yakusha_context};

/// 台本の形式仕様（`docs/scenario-format.md`）の本文。Sakka がプロンプトに差し込むときに使う。
pub const SPEC_MARKDOWN: &str = include_str!("../../../docs/scenario-format.md");
