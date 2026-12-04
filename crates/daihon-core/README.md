# daihon-core

Daihon の台本（v1・v2）を読み書きする共通クレートです。台本の形式を解釈するコードはここにだけ置き、Kantoku と Sakka は自前のパーサを持ちません。形式の仕様は [`docs/scenario-format.md`](../../docs/scenario-format.md) です（`daihon_core::SPEC_MARKDOWN` にも同じ本文が入っています）。

```toml
[dependencies]
daihon-core = { git = "https://github.com/maromocooo/Daihon", branch = "dev" }
```

UI・HTTP のクレートには依存しません（serde・serde_json・serde_norway・toml・sha2・chrono・anyhow だけ）。

## API の要約

| やりたいこと | 使うもの |
| :--- | :--- |
| 台本を探して読む（9.2 の版の判定。寛容に読み、モデルと指摘の両方を返す） | `Project::open(root)`、`Project::load(&dyn ScriptSource)`、`Project::open_path(path)`、`detect`、`find_v2_dir` |
| 読み出し元を差し替える（git の過去の時点など） | `FsSource`、`MemSource`、`ScriptSource`。git の過去の時点は `git_source_at(root, rev, script_dir)`（外部コマンドの `git` を呼ぶ） |
| 形式チェックの結果 | `project.report`（`Report`: `errors()`・`warnings()`・`issues`）。規則の表は `RULES`（コード・重さ・要約） |
| 中身のモデル | `project.script`（`Script`: `spec`・`personas`・`scenarios`（`ScenarioEntry`）・`spikes`・`triage`・`state`） |
| 状態の導出（19 章） | `status_report(&script)` → `StatusReport`（`scenarios: Vec<ScenarioView>`・`spikes`・`personas`・`untriaged`）。`derive::check_status`、`derive::derive_statuses`、`spike_status`、`approval_status` |
| チェックの結果を記録する | `project.record_check(scenario, check, CheckRecord)`（v2 は `state/` の JSON、v1 は本文に最小差分で書き戻す） |
| そのほかの記録（v2 だけ） | `record_foundation`・`record_spike(SpikeResultInput)`・`approve_persona`・`add_finding(Finding)`・`add_rehearsal(Rehearsal)`・`add_virtual_gap(VirtualGap)`・`mark_notified`（v1 は `notified_pass_at`） |
| 再実行用スクリプト | `project.script_path(scenario, check)`（ルートからの相対パス）、`project.script_is_current(scenario, check)` |
| 作業エージェント・Yakusha に渡すもの（10.2） | `worker_context(&script, id)`、`yakusha_context(&script, id, persona)`（どちらも `render_markdown()` つき）、`next_actionable(&script)` |
| 一覧レベルの差分（21 章） | `diff(&old.script, &new.script)` → `Vec<DiffEntry>`、`render_diff`。比べる相手は `Project::at_git_rev(root, rev, dir)`（その時点に v2 の台本がなければ空の台本）、`Project::load_v2_or_empty(&src, dir)`、`Project::empty_v2(dir)` |
| 未仕分けの発見 | `untriaged_findings(&script)`（`StatusReport::untriaged` にも入る） |
| 台本を作る | `scaffold::init_v2`、`scaffold::migrate_v1`、`scaffold::write_scaffold`、v1 のシナリオの新規作成 `scaffold::render_v1_scenario`・`append_v1_steps`・`create_new_file` |
| 従来の v1 の厳密な読み書き | `daihon_core::model`（`validate_path`・`validate_str`・`Scenario` など。従来の `daihon::model`） |

書き込みの API は、受け付ける前に仕様の規則を確かめます（`by` ごとの必須の根拠、`failed` の理由、「`[manual]` を `passed` にできるのは `human` と `legacy` だけ」、土台確認は `[foundation]` のチェックだけ、など）。だめなときは `CoreError::Invalid`、v1 で v2 だけの操作をしたときは `CoreError::Unsupported` を返し、何も書きません。書き込みは一時ファイルからの rename で行い、JSON の未知のキーは保持します。

## 使い方の例

### 読み込み → 導出 → チェックの記録（Kantoku の見張り）

```rust
use daihon_core::{By, CheckRecord, Evidence, Project, RecordState, Status, status_report};

let mut project = Project::open("/path/to/repo")?;          // v1 でも v2 でも
if project.report.errors() > 0 {
    // 形式エラーがある台本では新しい検証を始めない、など（Kantoku の方針）
}
let report = status_report(&project.script);
for s in &report.scenarios {
    if s.status == Status::Declined || !s.blocked_by.is_empty() {
        continue;
    }
    for c in s.steps.iter().flat_map(|st| &st.checks) {
        // c.status: Pending / Stale / Passed / Failed、c.record: 今の記録（by・evidence）
    }
}

// スクリプトを再実行して通った
let ev = Evidence {
    script: Some(project.script_path("session-start", "s1-c1")),
    exit_code: Some(0),
    log: Some("initialized session: demo".into()),
    ..Default::default()
};
project.record_check("session-start", "s1-c1", CheckRecord::new(RecordState::Passed, By::Script).evidence(ev))?;

// 強いモデルが手順を踏んで落ちた
project.record_check(
    "session-start",
    "s1-c3",
    CheckRecord::new(RecordState::Failed, By::Model).actor("claude").summary("一覧に日時が出ない"),
)?;
```

### Yakusha に渡すもの（手順は渡さない）

```rust
let ctx = daihon_core::yakusha_context(&project.script, "session-start", None)?; // 主なペルソナ
let prompt = ctx.render_markdown(); // ペルソナのファイル＋行の説明＋## 概要 だけ
```

### 差分（Sakka が「今回足した・変えたシナリオ」を見せる）

```rust
use daihon_core::{Project, diff, render_diff};

let now = Project::open(repo)?;
// git の HEAD の時点の台本（その時点に台本がなければ空の台本なので、全部「足した」になる）
let before = Project::at_git_rev(repo, "HEAD", &now.script.dir)?;
print!("{}", render_diff(&diff(&before.script, &now.script)));
// + quiet-hours [P3] @solo-dev: 夜は通知を止める
// ~ session-start: チェック変更 s1-c2
```

### 未仕分けの発見（Sakka が対話の始めに見せる）

```rust
for f in daihon_core::untriaged_findings(&project.script) {
    println!("{} {} {}", f.id, f.kind, f.summary);
}
```

## Kantoku の自前パーサから切り替えるとき

| Kantoku の `daihon/` | daihon-core |
| :--- | :--- |
| `parse_scenario`・`split_frontmatter`・`FmValue` | `legacy::parse_v1_file`（`ScenarioEntry` と状態）。front matter の全キーは `entry.legacy.front_matter`（`kantoku_plan_id` も入る） |
| `read_scenarios(root)`・`configured_dirs` | `Project::open(root)`（`.daihon.toml` の `scenarios_dir`・`script_dir` を読む） |
| `CheckState::Skipped`（`[-]`・`[~]`） | 未検証として導出し、記号は `entry.legacy.markers` に残る（書き戻しで変えない） |
| `CheckMode::Other` | `Mode::Other`（導出では auto として扱う） |
| `mark_check_in_files` | `Project::record_check`（v1 は本文に最小差分で書き戻す） |
| `render_scenario_markdown`・`append_approved_capabilities_to_empty_scenario` | `scaffold::render_v1_scenario`・`scaffold::append_v1_steps`・`scaffold::create_new_file` |
| `passed_steps`・`stopped_step`・`failed_check` | `ScenarioView::steps`（`StepView::status`・`failed_check`）から数える |
| `parse_next_task`・`read_runs`（`.daihon/` の見張りの出力） | 持たない（見張りは Kantoku に移るため） |
