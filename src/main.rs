use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use chrono::Local;
use clap::{Parser, Subcommand};
use serde::Serialize;

use daihon::config::{DEFAULT_CONFIG_FILE, HarnessConfig};
use daihon::integrations::{
    InstallOptions, IntegrationTarget, install_integration_with_options,
};
use daihon::model::{
    CheckState, Priority, ScenarioKind, ScenarioStatus, StepStatus, load_scenarios_from_dir,
    load_scenarios_tree, validate_path,
};
use daihon::tui::{run_tui, run_tui_v2};
use daihon::{moved, v1, v2cmd};

mod build_info;
mod source_hash;

#[derive(Debug, Parser)]
#[command(
    name = "daihon",
    version,
    about = "Daihon — 台本（仕様・シナリオ・チェック）の形式と、仕様・シナリオ・実装の進み具合を管理する CLI",
    after_help = "台本を書くのは Sakka（`sakka write` / `sakka add`）、見張り・修正ループ・通知は Kantoku（`kantoku watch` / `kantoku daemon` / `kantoku notify`）です。\n以前の `daihon register`・`togaki`・`watch`・`fix`・`notify`・`hook` は、代わりのコマンドを案内するだけになりました。"
)]
struct Cli {
    /// 作業対象リポジトリのルートディレクトリ（既定: カレントディレクトリ）
    #[arg(long, global = true)]
    workdir: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// プロジェクトに設定ファイル（.daihon.toml）と scenarios/ を初期作成し、.gitignore に .daihon/ を追記する
    Init {
        /// 既存の設定ファイルを上書きする
        #[arg(long)]
        force: bool,

        /// （使われません。以前の版との互換のために受け付けるだけ。エージェントの設定は Kantoku 側）
        #[arg(long, hide = true)]
        register: Option<String>,

        /// （使われません。互換のため）
        #[arg(long, hide = true)]
        developer: Option<String>,

        /// （使われません。互換のため）
        #[arg(long, hide = true)]
        watcher: Option<String>,

        /// .gitignore への `.daihon/` 自動追記をスキップする
        #[arg(long)]
        no_gitignore: bool,

        /// v2 の台本の雛形（spec.md・scenarios.md）を台本ディレクトリ（script_dir）に作る
        #[arg(long)]
        v2: bool,

        /// v2: プロジェクトの id（kebab-case。既定: ディレクトリ名）
        #[arg(long, requires = "v2")]
        project: Option<String>,

        /// v2: プロジェクトの表示名
        #[arg(long, requires = "v2")]
        title: Option<String>,
    },

    /// 台本の形式と状態の整合性をチェックする（v1・v2。v2 は script_dir を自動で判定）
    Validate {
        /// 検証対象のファイルまたはディレクトリ（既定: v2 の script_dir、なければ v1 の scenarios_dir）
        path: Option<PathBuf>,

        /// 結果を JSON 形式で出力する
        #[arg(long)]
        json: bool,
    },

    /// 最小の TUI で台本と進み具合を見て、人が実機で確かめた結果を記録する（v1・v2）
    Tui {
        /// シナリオディレクトリ（既定: 設定の scenarios_dir）
        #[arg(long)]
        dir: Option<PathBuf>,
    },

    /// シナリオ一覧と通過状況を表示する（v2: ペルソナ・シナリオ 1 行・進み具合・根拠・先行調査・人の確認・未仕分けの発見）
    Status {
        /// シナリオディレクトリ（既定: 設定の scenarios_dir）
        #[arg(long)]
        dir: Option<PathBuf>,

        /// JSON 形式で出力する
        #[arg(long)]
        json: bool,
    },

    /// 開発役エージェントへ渡す現在地を出力する（v2: 作業エージェント向け・Yakusha 向けの抜き出し）
    Context {
        /// シナリオディレクトリ（既定: 設定の scenarios_dir）
        #[arg(long)]
        dir: Option<PathBuf>,

        /// 対象のシナリオ ID（v2。省略時は次に着手するシナリオ）
        #[arg(long)]
        scenario: Option<String>,

        /// 誰に渡すか（worker = 作業エージェント | yakusha = ペルソナ役。v2）
        #[arg(long = "for", default_value = "worker")]
        audience: String,

        /// Yakusha が演じるペルソナ（省略時はシナリオの主なペルソナ）
        #[arg(long)]
        persona: Option<String>,

        /// JSON 形式で出力する（v2）
        #[arg(long)]
        json: bool,
    },

    /// （Sakka に移りました）シナリオの登録は `sakka add` / `sakka write`
    #[command(hide = true, disable_help_flag = true)]
    Register {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// （Sakka に移りました）ト書きの追加は `sakka add` / `sakka write`
    #[command(hide = true, disable_help_flag = true)]
    Togaki {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// （Kantoku に移りました）見張りは `kantoku watch`
    #[command(hide = true, disable_help_flag = true)]
    Watch {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// 人が実機で確かめた結果を記録する（v2: state/ に by: human で記録。`daihon check spike <id> --go|--conditional <条件>|--no-go --reason <根拠> [--unmet p1,p2]` で先行調査の結果）
    Check {
        /// 対象のシナリオ ID（先行調査の結果を記録するときは `spike`）
        scenario_id: String,

        /// 対象のチェック項目 ID（例: s1-c3）、または先行調査の ID
        check_id: String,

        /// 通過（[x]）にする
        #[arg(long, conflicts_with_all = ["fail", "reset"])]
        pass: bool,

        /// 失敗（[!]）にする
        #[arg(long, conflicts_with_all = ["pass", "reset"])]
        fail: bool,

        /// 未検証（[ ]）に戻す
        #[arg(long, conflicts_with_all = ["pass", "fail"])]
        reset: bool,

        /// 失敗時の理由メモ（先行調査では根拠）
        #[arg(long)]
        reason: Option<String>,

        /// シナリオディレクトリ（既定: 設定の scenarios_dir）
        #[arg(long)]
        dir: Option<PathBuf>,

        /// （使われません。以前の版との互換のために受け付けるだけ。通知は Kantoku 側）
        #[arg(long, hide = true)]
        dry_run_notify: bool,

        /// v2: 確かめた人（既定: owner。人名は書かない）
        #[arg(long)]
        actor: Option<String>,

        /// v2: 実機の説明（例: 内蔵キーボード）
        #[arg(long)]
        device: Option<String>,

        /// v2: 土台確認として記録する（[foundation] のチェックだけ）
        #[arg(long)]
        foundation: bool,

        /// v2: 土台確認で何を確かめたか（先行調査の箱のパス。既定: product）
        #[arg(long, requires = "foundation")]
        target: Option<String>,

        /// v2: 仮想で通ったのに実機で落ちた記録を残す（仮想側のチェック ID。--fail と一緒に）
        #[arg(long, requires = "fail")]
        gap: Option<String>,

        /// v2: 先行調査の結果「可」
        #[arg(long, conflicts_with_all = ["no_go", "conditional", "pass", "fail", "reset"])]
        go: bool,

        /// v2: 先行調査の結果「条件つき可」（値は条件）
        #[arg(long, conflicts_with_all = ["go", "no_go", "pass", "fail", "reset"])]
        conditional: Option<String>,

        /// v2: 先行調査の結果「不可」
        #[arg(long, conflicts_with_all = ["go", "conditional", "pass", "fail", "reset"])]
        no_go: bool,

        /// v2: 先行調査で満たせなかった合格条件の id（カンマ区切り。例: p1,p3。--no-go か --conditional と一緒に）
        #[arg(long, value_delimiter = ',', num_args = 1.., conflicts_with_all = ["go", "pass", "fail", "reset"])]
        unmet: Vec<String>,

        /// v2: 先行調査の再現できる箱の場所
        #[arg(long = "box")]
        box_path: Option<String>,

        /// v2: 先行調査の結果を CI の記録（by: ci）として残す。CI の run の URL（https://github.com/<所有者>/<名前>/actions/runs/<数字>）。
        /// 目印 DAIHON_AGENT のあるエージェントも打てる（actor は目印の値、無ければ owner）。道具は run を確かめない
        #[arg(long, requires = "commit")]
        ci_run: Option<String>,

        /// v2: --ci-run の run の commit（7〜40 桁の 16 進）
        #[arg(long, requires = "ci_run")]
        commit: Option<String>,

        /// v2: --ci-run の run のログの `test result:` で読んだテストの数（<通過>,<失敗>。例: 96,0）
        #[arg(long, requires = "ci_run")]
        tests: Option<String>,
    },

    /// CI の run を根拠にした記録（by: ci）を残し、読む（v2。道具は run を確かめない）
    Ci {
        #[command(subcommand)]
        action: CiAction,
    },

    /// 承認を記録する（v2。人だけが使う）
    Approve {
        #[command(subcommand)]
        action: ApproveAction,
    },

    /// 2 つの時点の台本を一覧レベルで比べる（v2。既定: HEAD と作業ツリー）
    Diff {
        /// 比べる古い時点（git の ref）
        #[arg(long, default_value = "HEAD")]
        since: String,

        /// JSON 形式で出力する
        #[arg(long)]
        json: bool,
    },

    /// 自分がやることと台本の進み具合を 1 枚の HTML にする（v2）。
    ///
    /// 一番上に「あなたがやること」（承認・人の確認・判断）、続いて前回見たときからの変更、進み具合、シナリオ、ペルソナが出る。
    /// --out で書き出したページは見るだけ（記録のコマンドを添える）。--serve で出したページでは、承認と人の確認をボタンで記録できる。
    /// --out も --serve も無いときは、HTML を標準出力に出す。見た時点は手元の .daihon/ にだけ覚える（台本ディレクトリには書かない）。
    #[command(after_help = "使い方:\n  daihon view --out view.html          1 枚の HTML に書き出す（見るだけ）\n  daihon view --serve [--port 8787]    127.0.0.1 だけで出す（承認と人の確認をボタンで記録できる）\n  daihon view --since HEAD~1           その版と比べた変更を出す（省くと前回ページを見た時点と比べる）\n  daihon view --visit-gap 10m          前にページを出してから 10 分あいたら、新しい見た回にする（既定 30 分）\n\n別の Mac から見るとき:\n  1. この Mac で `daihon view --serve` を動かす（127.0.0.1 だけで待ち受け、LAN には出さない）\n  2. 別の Mac のターミナルで `ssh -N -L 8787:127.0.0.1:8787 <ユーザー名>@<この Mac のホスト名か IP>` を打ち、つないだままにする\n  3. 別の Mac のブラウザで localhost の 8787 番（--port を変えたらその番号）を開く\nページは開き直すたびに台本を読み直します。止めるときは Ctrl-C。")]
    View {
        /// 1 枚の HTML ファイルに書き出す先（例: view.html）。書き出したページに記録のボタンは無い
        #[arg(long, value_name = "FILE", conflicts_with = "serve")]
        out: Option<PathBuf>,

        /// 127.0.0.1 だけで待ち受けてページを出す（開き直すたびに台本を読み直す。承認と人の確認をボタンで記録できる。Ctrl-C で止まる）
        #[arg(long)]
        serve: bool,

        /// 待ち受けるポート（--serve のとき。既定 8787）
        #[arg(long, default_value_t = daihon::viewcmd::DEFAULT_PORT)]
        port: u16,

        /// 比べる版（git の ref。例: HEAD・HEAD~1）。省くと、前回ページを見た回の最後に出した時点と比べる（はじめてなら比べる相手が無いと出る）
        #[arg(long, value_name = "REF")]
        since: Option<String>,

        /// 見た回の区切り。前にページを出してからこれだけあいたら、新しい見た回にする（既定 30 分。例: 30m・10m・2s・1h）
        #[arg(long, value_name = "間", default_value = "30m", value_parser = parse_visit_gap)]
        visit_gap: std::time::Duration,
    },

    /// 台本の形式仕様（docs/scenario-format.md）を出力する
    Spec,

    /// v1 の台本（scenarios/*.md）から v2 の台本を作る（v1 のファイルは消さない）
    Migrate {
        /// プロジェクトの id（kebab-case。既定: ディレクトリ名）
        #[arg(long)]
        project: Option<String>,

        /// 書かずに、作るファイルと注意だけを表示する
        #[arg(long)]
        dry_run: bool,
    },

    /// 実行ファイルを作ったときの commit とソースのハッシュを出し、いまのソースと同じかを比べる（DAIHON_BUILD_SOURCE で比べる場所を差し替えられる）
    BuildInfo {
        /// 1 つの JSON のオブジェクトで出す（name・version・commit・source・source_hash・source_hash_now・source_check）
        #[arg(long)]
        json: bool,
    },

    /// （Kantoku に移りました）git フックの設置
    #[command(hide = true, disable_help_flag = true)]
    Hook {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// （以前の版が入れたエージェントのフック用。何もせず終了コード 0）
    #[command(hide = true, disable_help_flag = true)]
    HookEvent {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// （Kantoku に移りました）修正ループは `kantoku fix`
    #[command(hide = true, disable_help_flag = true)]
    Fix {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// （Kantoku に移りました）通知は `kantoku notify`
    #[command(hide = true, disable_help_flag = true)]
    Notify {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// agy / codex / claude 向けのスキルと常時ルール（進み具合の見方と、台本に書き込まない決まり）を入れる
    InitIntegration {
        /// 導入先のコマンド（agy | codex | claude）
        target: IntegrationTarget,

        /// 導入先プロジェクトディレクトリ（既定: workdir）
        #[arg(long)]
        project: Option<PathBuf>,

        /// AGENTS.md / CLAUDE.md への Always-On ルール追記をスキップする
        #[arg(long)]
        no_rules: bool,

        /// （使われません。ライフサイクルのフックはもう入れません。互換のため受け付けるだけ）
        #[arg(long, hide = true)]
        no_hooks: bool,
    },
}

#[derive(Debug, Subcommand)]
enum CiAction {
    /// CI の run の記録を state/ci-runs.json の後ろに足す（人も、目印 DAIHON_AGENT のあるエージェントも打てる）。
    ///
    /// 道具は run を確かめない（GitHub を見に行かない）。テストの数は、打つ人がログの `test result:` を読んで --tests で渡す。
    /// 数が無い記録は「テストの数は読んでいない」と出し、結論の success をテストが通ったとは言わない。
    Record {
        /// CI の run の URL（https://github.com/<所有者>/<名前>/actions/runs/<数字>）
        #[arg(long)]
        run: String,

        /// ワークフローのファイル名（例: ci.yml）
        #[arg(long)]
        workflow: String,

        /// run の commit（7〜40 桁の 16 進）
        #[arg(long)]
        commit: String,

        /// CI の結論（success・failure・cancelled など）
        #[arg(long)]
        conclusion: String,

        /// ログの `test result:` で読んだテストの数（<通過>,<失敗>。例: 96,0）
        #[arg(long)]
        tests: Option<String>,
    },

    /// CI の run の記録を読む（既定: リポジトリとワークフローの組ごとに最新の 1 件）
    List {
        /// 全部を古い順に出す
        #[arg(long)]
        all: bool,

        /// JSON の配列で出す
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ApproveAction {
    /// ペルソナを承認する（中身のハッシュを記録する。変わったら未承認に戻る）
    Persona {
        /// ペルソナの ID
        id: String,

        /// 承認した人（既定: owner。人名は書かない）
        #[arg(long, default_value = "owner")]
        by: String,
    },
}

#[derive(Debug, Serialize)]
struct StatusSummaryRow {
    id: String,
    kind: ScenarioKind,
    parent: Option<String>,
    blocked_by_parent: Option<String>,
    priority: Priority,
    status: ScenarioStatus,
    title: String,
    passed_steps: usize,
    total_steps: usize,
    stopped_step: Option<usize>,
    failed_check: Option<String>,
    last_checked_at: Option<String>,
    last_checked_by: Option<String>,
    path: PathBuf,
    /// daihon-core で導出したステップとチェック（根拠つき）。v1 の行に足した欄。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    steps: Vec<daihon_core::derive::StepView>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("エラー: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let workdir = match cli.workdir {
        Some(dir) => dir,
        None => std::env::current_dir().context("カレントディレクトリを取得できません")?,
    };

    // Moved commands answer before reading the workdir or the config, so that old hooks and
    // scripts never fail on a missing directory or an old `.daihon.toml`.
    match &cli.command {
        Commands::HookEvent { args } => return Ok(hook_event(args)),
        Commands::Register { args } => return Ok(moved::run("register", args)),
        Commands::Togaki { args } => return Ok(moved::run("togaki", args)),
        Commands::Watch { args } => return Ok(moved::run("watch", args)),
        Commands::Fix { args } => return Ok(moved::run("fix", args)),
        Commands::Notify { args } => return Ok(moved::run("notify", args)),
        Commands::Hook { args } => return Ok(moved::run("hook", args)),
        Commands::BuildInfo { json } => {
            build_info::run(*json);
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }

    if !matches!(cli.command, Commands::Init { .. }) && !workdir.exists() {
        bail!(
            "作業ディレクトリが存在しません: {}（先にディレクトリを作成するか `daihon --workdir ... init` を実行してください）",
            workdir.display()
        );
    }
    let config = HarnessConfig::load_from_dir(&workdir)?;

    match cli.command {
        Commands::Init {
            force,
            register: _,
            developer: _,
            watcher: _,
            no_gitignore,
            v2,
            project,
            title,
        } => {
            fs::create_dir_all(&workdir).with_context(|| {
                format!("作業ディレクトリを作成できません: {}", workdir.display())
            })?;
            if v2 {
                return cmd_init_v2(&workdir, force, no_gitignore, project, title);
            }
            let cfg_path = workdir.join(DEFAULT_CONFIG_FILE);
            if cfg_path.exists() && !force {
                println!(
                    "既存の設定ファイルを維持しました: {}（上書きは --force）",
                    cfg_path.display()
                );
            } else {
                fs::write(&cfg_path, HarnessConfig::render_init_toml())?;
                println!("設定ファイルを作成しました: {}", cfg_path.display());
            }
            let sc_dir = config.resolve_scenarios_dir(&workdir, None);
            fs::create_dir_all(&sc_dir)?;
            println!("シナリオディレクトリを準備しました: {}", sc_dir.display());

            if !no_gitignore && ensure_gitignore_has_daihon(&workdir)? {
                println!(
                    ".gitignore に `.daihon/` を追記しました: {}",
                    workdir.join(".gitignore").display()
                );
            }
            Ok(ExitCode::SUCCESS)
        }

        Commands::Validate { path, json } => {
            let v2_target = match &path {
                Some(p) => {
                    let abs = if p.is_absolute() { p.clone() } else { workdir.join(p) };
                    daihon_core::find_v2_dir(&abs).map(|_| abs)
                }
                None => v2cmd::open_if_v2(&workdir).map(|_| workdir.clone()),
            };
            if let Some(target) = v2_target {
                let project = if path.is_some() {
                    daihon_core::Project::open_path(&target)?
                } else {
                    daihon_core::Project::open(&target)?
                };
                let ok = v2cmd::print_report(&project, &project.report, json);
                return Ok(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            let target = config.resolve_scenarios_dir(&workdir, path.as_deref());
            Ok(cmd_validate(&target, json))
        }

        Commands::Tui { dir } => {
            if dir.is_none() && v2cmd::open_if_v2(&workdir).is_some() {
                run_tui_v2(&workdir)?;
                return Ok(ExitCode::SUCCESS);
            }
            let scenarios_dir = config.resolve_scenarios_dir(&workdir, dir.as_deref());
            run_tui(&scenarios_dir)?;
            Ok(ExitCode::SUCCESS)
        }

        Commands::Status { dir, json } => {
            if dir.is_none()
                && let Some(project) = v2cmd::open_if_v2(&workdir)
            {
                v2cmd::print_status(&project, json);
                return Ok(ExitCode::SUCCESS);
            }
            let scenarios_dir = config.resolve_scenarios_dir(&workdir, dir.as_deref());
            let state_dir = config.resolve_state_dir(&workdir);
            cmd_status(&scenarios_dir, &state_dir, json)?;
            Ok(ExitCode::SUCCESS)
        }

        Commands::Context { dir, scenario, audience, persona, json } => {
            let v2_project = if dir.is_none() { v2cmd::open_if_v2(&workdir) } else { None };
            if v2_project.is_some() || scenario.is_some() || audience != "worker" {
                let project = match v2_project {
                    Some(p) => p,
                    None => daihon_core::Project::open(&workdir)?,
                };
                return cmd_context_core(&project, scenario, &audience, persona.as_deref(), json);
            }
            let scenarios_dir = config.resolve_scenarios_dir(&workdir, dir.as_deref());
            let ctx = v1::render_agent_context(&scenarios_dir)?;
            if !ctx.is_empty() {
                println!("{ctx}");
            }
            Ok(ExitCode::SUCCESS)
        }

        Commands::HookEvent { .. }
        | Commands::Register { .. }
        | Commands::Togaki { .. }
        | Commands::Watch { .. }
        | Commands::Fix { .. }
        | Commands::Notify { .. }
        | Commands::Hook { .. }
        | Commands::BuildInfo { .. } => unreachable!(),

        Commands::Check {
            scenario_id,
            check_id,
            pass,
            fail,
            reset,
            reason,
            dir,
            dry_run_notify: _,
            actor,
            device,
            foundation,
            target,
            gap,
            go,
            conditional,
            no_go,
            unmet,
            box_path,
            ci_run,
            commit,
            tests,
        } => {
            if ci_run.is_some() {
                // CI の記録は人の記録ではないので、目印のあるエージェントも打てる。中から呼ばれたときだけ断る。
                if let Err(msg) = daihon_core::ci::refuse_if_inside_run("CI の記録") {
                    bail!(msg);
                }
            } else if let Err(msg) = daihon_core::human_log::refuse_if_agent("チェックの結果") {
                // 開発役（エージェント）の目印のある環境からは、人の記録を付けない。
                bail!(msg);
            }
            if dir.is_none()
                && let Some(mut project) = v2cmd::open_if_v2(&workdir)
            {
                let args = v2cmd::CheckArgs {
                    scenario: scenario_id,
                    check: check_id,
                    pass,
                    fail,
                    reset,
                    reason,
                    actor,
                    device,
                    foundation,
                    target,
                    gap,
                    go,
                    conditional,
                    no_go,
                    unmet,
                    r#box: box_path,
                    ci_run,
                    commit,
                    tests,
                };
                // 状態のファイルを書く瞬間だけロックを取り、取れてから読み直して書く（見張りが動いていても断らない）
                let root = project.root.clone();
                let _lock = daihon_core::statelock::lock_state(&root, daihon_core::statelock::STATE_LOCK_WAIT)
                    .map_err(|m| anyhow::anyhow!(m))?;
                project.reload()?;
                println!("{}", v2cmd::run_check(&mut project, &args)?);
                return Ok(ExitCode::SUCCESS);
            }
            if foundation || gap.is_some() || go || no_go || conditional.is_some() || !unmet.is_empty() || ci_run.is_some() {
                bail!("--foundation・--gap・--go・--conditional・--no-go・--unmet・--ci-run は v2 の台本だけで使えます");
            }
            let new_state = if pass {
                CheckState::Passed
            } else if fail {
                CheckState::Failed
            } else if reset {
                CheckState::Pending
            } else {
                bail!("--pass / --fail / --reset のいずれかを指定してください");
            };

            let scenarios_dir = config.resolve_scenarios_dir(&workdir, dir.as_deref());
            let loaded = load_scenarios_from_dir(&scenarios_dir)?;
            let target = loaded
                .into_iter()
                .find(|s| s.scenario.front_matter.id == scenario_id)
                .ok_or_else(|| anyhow::anyhow!("シナリオ `{scenario_id}` が見つかりません"))?;

            let updated = v1::record_manual_check(&target.path, &check_id, new_state, reason)?;
            println!(
                "更新完了: {} / {} -> 全体状態: {}",
                updated.front_matter.id, check_id, updated.front_matter.status
            );
            Ok(ExitCode::SUCCESS)
        }

        Commands::Approve { action } => match action {
            ApproveAction::Persona { id, by } => {
                if let Err(msg) = daihon_core::human_log::refuse_if_agent("ペルソナの承認") {
                    bail!(msg);
                }
                let mut project = v2cmd::open_if_v2(&workdir)
                    .ok_or_else(|| anyhow::anyhow!("ペルソナの承認は v2 の台本だけで使えます"))?;
                let root = project.root.clone();
                let _lock = daihon_core::statelock::lock_state(&root, daihon_core::statelock::STATE_LOCK_WAIT)
                    .map_err(|m| anyhow::anyhow!(m))?;
                project.reload()?;
                project.approve_persona(&id, &by, None)?;
                println!("ペルソナ `{id}` を承認しました（中身が変わったら未承認に戻ります）");
                // 設定で有効なら、承認の記録だけをその場で commit する（できなくても承認は失敗にしない）
                let rel = format!("{}/approvals.json", project.script.state_dir());
                let outcome = daihon::approve_commit::commit_approval(&root, &rel, &id);
                println!("{}", outcome.message(&rel));
                Ok(ExitCode::SUCCESS)
            }
        },

        Commands::Ci { action } => match action {
            CiAction::Record { run, workflow, commit, conclusion, tests } => {
                if let Err(msg) = daihon_core::ci::refuse_if_inside_run("CI の記録") {
                    bail!(msg);
                }
                let mut project = v2cmd::open_if_v2(&workdir)
                    .ok_or_else(|| anyhow::anyhow!("CI の記録は v2 の台本だけで使えます"))?;
                let input = daihon_core::ci::CiRunInput { run_url: run, workflow, commit, conclusion, tests, actor: None, at: None };
                // 書く前に入力を確かめる（誤っていれば何も書かない）
                input.to_run().map_err(|m| anyhow::anyhow!(m))?;
                let root = project.root.clone();
                let _lock = daihon_core::statelock::lock_state(&root, daihon_core::statelock::STATE_LOCK_WAIT)
                    .map_err(|m| anyhow::anyhow!(m))?;
                project.reload()?;
                let rec = project.record_ci_run(&input)?;
                println!("CI の記録を足しました: {} {}  {}", rec.repo, rec.workflow, rec.basis_text());
                Ok(ExitCode::SUCCESS)
            }
            CiAction::List { all, json } => {
                let project = v2cmd::open_if_v2(&workdir)
                    .ok_or_else(|| anyhow::anyhow!("CI の記録は v2 の台本だけで使えます"))?;
                let runs: Vec<&daihon_core::ci::CiRun> = if all {
                    project.script.state.ci_runs.runs.iter().collect()
                } else {
                    project.script.state.ci_runs.latest()
                };
                print!("{}", v2cmd::render_ci_runs(&runs, json));
                Ok(ExitCode::SUCCESS)
            }
        },

        Commands::Diff { since, json } => cmd_diff(&workdir, &since, json),
        Commands::View { out, serve, port, since, visit_gap } => cmd_view(&workdir, out, serve, port, since, visit_gap),

        Commands::Spec => {
            print!("{}", daihon_core::SPEC_MARKDOWN);
            Ok(ExitCode::SUCCESS)
        }

        Commands::Migrate { project, dry_run } => cmd_migrate(&workdir, project, dry_run),

        Commands::InitIntegration {
            target,
            project,
            no_rules,
            no_hooks: _,
        } => {
            let dest = project.unwrap_or(workdir);
            let files = install_integration_with_options(
                target,
                &dest,
                InstallOptions {
                    include_rules: !no_rules,
                },
            )?;
            println!("{target} 連携ファイルを設置しました:");
            for f in files {
                println!("  - {}", f.display());
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// `daihon hook-event <event>`: called by agent lifecycle hooks that older versions installed.
/// Does nothing and exits with 0 so that agent sessions never fail. Antigravity (agy) hooks
/// expect a JSON reply on stdout, so they get the neutral one ("allow"); nothing else is printed.
fn hook_event(args: &[String]) -> ExitCode {
    // Drain stdin (the hook payload) so the caller never sees a broken pipe, but never wait
    // for it: a caller that keeps stdin open must not hang the hook. Read on a side thread and
    // give up after a short while; exiting the process ends the thread.
    if !std::io::IsTerminal::is_terminal(&io::stdin()) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = io::stdin().read_to_end(&mut sink);
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(std::time::Duration::from_millis(500));
    }
    match args.first().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("agy-session-start") => println!("{{}}"),
        Some("agy-stop") => println!(r#"{{"decision":"allow"}}"#),
        _ => {}
    }
    ExitCode::SUCCESS
}

fn cmd_validate(path: &Path, as_json: bool) -> ExitCode {
    let report = validate_path(path);

    if as_json {
        match serde_json::to_string_pretty(&report) {
            Ok(out) => println!("{out}"),
            Err(err) => {
                eprintln!("JSON シリアライズに失敗しました: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        for file in &report.files {
            if file.valid {
                let id = file.scenario_id.as_deref().unwrap_or("-");
                println!("OK  {} (id: {})", file.path.display(), id);
            } else {
                println!("NG  {}", file.path.display());
                for issue in &file.issues {
                    println!("    - {issue}");
                }
            }
        }

        for issue in &report.cross_file_issues {
            println!("NG  {issue}");
        }

        if report.is_ok() {
            println!("\n形式チェック完了: {} 件すべて OK", report.files.len());
        } else {
            eprintln!(
                "\n形式チェック失敗: {} 件のエラーが見つかりました",
                report.total_issues()
            );
        }
    }

    if report.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn cmd_status(scenarios_dir: &Path, state_dir: &Path, as_json: bool) -> Result<()> {
    let tree = load_scenarios_tree(scenarios_dir)?;
    let mut rows = Vec::with_capacity(tree.len());
    let mut tree_meta: Vec<(usize, bool)> = Vec::with_capacity(tree.len());

    for entry in tree {
        let sc = entry.loaded.scenario;
        let passed_steps = sc
            .steps
            .iter()
            .filter(|s| matches!(s.status, StepStatus::Passed | StepStatus::ReadyForManual))
            .count();
        let stopped = sc.steps.iter().find(|s| s.status == StepStatus::Failed);
        tree_meta.push((entry.depth, entry.is_last_sibling));
        rows.push(StatusSummaryRow {
            id: sc.front_matter.id,
            kind: sc.front_matter.kind,
            parent: sc.front_matter.parent,
            blocked_by_parent: entry.blocked_by_parent,
            priority: sc.front_matter.priority,
            status: sc.front_matter.status,
            title: sc.front_matter.title,
            passed_steps,
            total_steps: sc.steps.len(),
            stopped_step: stopped.map(|s| s.number),
            failed_check: stopped.and_then(|s| s.failed_check.clone()),
            last_checked_at: sc.front_matter.last_checked_at,
            last_checked_by: sc.front_matter.last_checked_by,
            path: entry.loaded.path,
            steps: Vec::new(),
        });
    }

    // daihon-core の導出（根拠つき）を足す。
    let core_report = core_v1_report(scenarios_dir);
    if let Some(report) = &core_report {
        for row in &mut rows {
            if let Some(v) = report.scenario(&row.id) {
                row.steps = v.steps.clone();
            }
        }
    }

    if as_json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }

    if rows.is_empty() {
        println!(
            "シナリオはまだ登録されていません（{}）",
            scenarios_dir.display()
        );
        return Ok(());
    }

    if let Some(report) = &core_report {
        print!("{}", v2cmd::render_status(report));
        let next_task = state_dir.join("NEXT_TASK.md");
        if next_task.exists() && rows.iter().any(|r| r.status == ScenarioStatus::Failed) {
            println!("\n次の優先タスク要約: {}", next_task.display());
        }
        return Ok(());
    }

    for (row, (depth, is_last)) in rows.iter().zip(tree_meta.iter()) {
        let prefix = if *depth > 0 {
            let indent = "  ".repeat(depth - 1);
            let branch = if *is_last { "└─ " } else { "├─ " };
            format!("{indent}{branch}")
        } else {
            String::new()
        };

        let badge = if row.blocked_by_parent.is_some() {
            "親待"
        } else {
            match row.status {
                ScenarioStatus::Passed => "PASS",
                ScenarioStatus::Failed => "FAIL",
                ScenarioStatus::ReadyForManual => "WAIT",
                ScenarioStatus::InProgress => "RUN ",
                ScenarioStatus::Pending => "TODO",
            }
        };
        let kind_tag = if row.kind == ScenarioKind::Togaki {
            "[ト書き] "
        } else {
            ""
        };
        let extra_note = if let Some(ref pid) = row.blocked_by_parent {
            format!("  [親待ち: {pid}]")
        } else {
            match (row.stopped_step, &row.failed_check) {
                (Some(step), Some(cid)) => format!("  [停止: Step {step} / {cid}]"),
                (Some(step), None) => format!("  [停止: Step {step}]"),
                _ => String::new(),
            }
        };
        println!(
            "{prefix}[{badge}] {} ({}/{}) {kind_tag}{} — {}{extra_note}",
            row.priority, row.passed_steps, row.total_steps, row.id, row.title
        );
    }

    let next_task = state_dir.join("NEXT_TASK.md");
    if next_task.exists() && rows.iter().any(|r| r.status == ScenarioStatus::Failed) {
        println!("\n次の優先タスク要約: {}", next_task.display());
    }
    Ok(())
}

fn ensure_gitignore_has_daihon(workdir: &Path) -> Result<bool> {
    let gitignore_path = workdir.join(".gitignore");
    let existing = if gitignore_path.exists() {
        fs::read_to_string(&gitignore_path)?
    } else {
        String::new()
    };
    let already_ignored = existing
        .lines()
        .map(str::trim)
        .any(|line| line == ".daihon/" || line == ".daihon" || line == "/.daihon/" || line == "/.daihon");
    if already_ignored {
        return Ok(false);
    }

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(".daihon/\n");
    fs::write(&gitignore_path, updated)?;
    Ok(true)
}

fn cmd_init_v2(
    workdir: &Path,
    force: bool,
    no_gitignore: bool,
    project: Option<String>,
    title: Option<String>,
) -> Result<ExitCode> {
    let cfg_path = workdir.join(DEFAULT_CONFIG_FILE);
    if cfg_path.exists() && !force {
        println!("既存の設定ファイルを維持しました: {}（上書きは --force）", cfg_path.display());
    } else {
        let toml = v2cmd::with_script_dir(
            &HarnessConfig::render_init_toml(),
            daihon_core::config::DEFAULT_SCRIPT_DIR,
        );
        fs::write(&cfg_path, toml)?;
        println!("設定ファイルを作成しました: {}", cfg_path.display());
    }
    let core_cfg = daihon_core::CoreConfig::load(&daihon_core::FsSource::new(workdir));
    let dir_name = fs::canonicalize(workdir)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "project".into());
    let project_id = project.unwrap_or_else(|| daihon_core::scaffold::kebab_from(&dir_name));
    let scaffold = daihon_core::scaffold::init_v2(&core_cfg.script_dir, &project_id, title.as_deref())?;
    let written = daihon_core::scaffold::write_scaffold(workdir, &scaffold, false)?;
    for path in written {
        println!("作成しました: {}", path.display());
    }
    if !no_gitignore && ensure_gitignore_has_daihon(workdir)? {
        println!(".gitignore に `.daihon/` を追記しました: {}", workdir.join(".gitignore").display());
    }
    for note in scaffold.notes {
        println!("次に: {note}");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_context_core(
    project: &daihon_core::Project,
    scenario: Option<String>,
    audience: &str,
    persona: Option<&str>,
    json: bool,
) -> Result<ExitCode> {
    let sid = match scenario {
        Some(s) => s,
        None => daihon_core::next_actionable(&project.script)
            .ok_or_else(|| anyhow::anyhow!("着手できるシナリオがありません（--scenario で指定できます）"))?,
    };
    match audience {
        "worker" => {
            let ctx = daihon_core::worker_context(&project.script, &sid)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&ctx)?);
            } else {
                print!("{}", ctx.render_markdown());
            }
        }
        "yakusha" => {
            let ctx = daihon_core::yakusha_context(&project.script, &sid, persona)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&ctx)?);
            } else {
                print!("{}", ctx.render_markdown());
            }
        }
        other => bail!("--for は worker か yakusha です（実際: {other}）"),
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_diff(workdir: &Path, since: &str, json: bool) -> Result<ExitCode> {
    let project = v2cmd::open_if_v2(workdir)
        .ok_or_else(|| anyhow::anyhow!("`daihon diff` は v2 の台本だけで使えます"))?;
    let (old, unborn) = daihon_core::Project::at_git_rev_or_unborn(workdir, since, &project.script.dir)?;
    let entries = daihon_core::diff(&old.script, &project.script);
    let against = if unborn { "commit がまだ無いので、空の台本と比べて".to_string() } else { format!("{since} と比べて") };
    if json {
        // 標準出力は JSON だけにする。空と比べた知らせは標準エラーへ。
        if unborn {
            eprintln!("{against}");
        }
        println!("{}", serde_json::to_string_pretty(&entries)?);
    } else if entries.is_empty() {
        println!("変更なし（{against}）");
    } else {
        if unborn {
            println!("{against}:");
        }
        print!("{}", daihon_core::render_diff(&entries));
    }
    Ok(ExitCode::SUCCESS)
}

/// `--visit-gap` の値を読む（読み方は daihon-core に任せる）。
fn parse_visit_gap(s: &str) -> std::result::Result<std::time::Duration, String> {
    daihon_core::parse_visit_gap(s).map_err(|e| e.to_string())
}

fn cmd_view(
    workdir: &Path,
    out: Option<PathBuf>,
    serve: bool,
    port: u16,
    since: Option<String>,
    visit_gap: std::time::Duration,
) -> Result<ExitCode> {
    use daihon::viewcmd;
    let since = since.as_deref();
    if serve {
        viewcmd::serve(workdir, since, visit_gap, port)?;
    } else if let Some(out) = out {
        viewcmd::write_out(workdir, since, visit_gap, &out)?;
        println!("書き出しました: {}", out.display());
    } else {
        print!("{}", viewcmd::build(workdir, since, visit_gap)?);
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_migrate(workdir: &Path, project: Option<String>, dry_run: bool) -> Result<ExitCode> {
    if v2cmd::open_if_v2(workdir).is_some() {
        bail!("すでに v2 の台本があります（移行は v1 のプロジェクトだけ）");
    }
    let v1 = daihon_core::Project::open(workdir)?;
    if v1.version() != daihon_core::Version::V1 {
        bail!("v1 の台本が見つかりません");
    }
    let dir_name = fs::canonicalize(workdir)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "project".into());
    let project_id = project.unwrap_or_else(|| daihon_core::scaffold::kebab_from(&dir_name));
    let now = Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let src = daihon_core::FsSource::new(workdir);
    let plan = daihon_core::scaffold::migrate_v1(&src, &v1.script, &v1.config.script_dir, &project_id, &now)?;
    for rel in plan.files.keys() {
        println!("{}{rel}", if dry_run { "作る予定: " } else { "作成: " });
    }
    if !dry_run {
        daihon_core::scaffold::write_scaffold(workdir, &plan, false)?;
    }
    for note in &plan.notes {
        println!("注意: {note}");
    }
    if !dry_run {
        println!("次に: daihon validate で確かめ、Sakka に TODO(sakka) と区切りのないチェックを直してもらう");
    }
    Ok(ExitCode::SUCCESS)
}

/// v1 のシナリオの置き場所を daihon-core で読み、導出した状態を返す（読めなければ `None`）。
fn core_v1_report(scenarios_dir: &Path) -> Option<daihon_core::StatusReport> {
    let canon = fs::canonicalize(scenarios_dir).ok()?;
    let base = canon.parent()?.to_path_buf();
    let rel = canon.file_name()?.to_string_lossy().into_owned();
    let src = daihon_core::FsSource::new(&base);
    let cfg = daihon_core::CoreConfig { scenarios_dir: rel.clone(), ..daihon_core::CoreConfig::default() };
    let project = daihon_core::Project::load_v1(&src, &cfg, &rel);
    Some(daihon_core::status_report(&project.script))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn ensure_gitignore_has_daihon_creates_appends_and_is_idempotent() {
        let dir = TempDir::new().unwrap();
        assert!(ensure_gitignore_has_daihon(dir.path()).unwrap());
        assert_eq!(
            fs::read_to_string(dir.path().join(".gitignore")).unwrap(),
            ".daihon/\n"
        );
        // Second call is idempotent.
        assert!(!ensure_gitignore_has_daihon(dir.path()).unwrap());

        // Appending to existing file without trailing newline adds newline cleanly.
        let dir2 = TempDir::new().unwrap();
        fs::write(dir2.path().join(".gitignore"), "target/").unwrap();
        assert!(ensure_gitignore_has_daihon(dir2.path()).unwrap());
        assert_eq!(
            fs::read_to_string(dir2.path().join(".gitignore")).unwrap(),
            "target/\n.daihon/\n"
        );

        // The init config holds only where the script lives.
        let toml = HarnessConfig::render_init_toml();
        assert!(toml.contains("scenarios_dir = \"scenarios\""));
        assert!(!toml.lines().any(|l| l.trim() == "[agents]"));
    }
}
