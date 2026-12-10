<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/daihon-logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/daihon-logo-light.svg">
    <img alt="Daihon" src="assets/daihon-logo-light.svg" width="320">
  </picture>
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>日本語</strong>
</p>

# Daihon（シナリオ駆動開発の台本の形式）

[![CI](https://github.com/maromocooo/Daihon/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/maromocooo/Daihon/actions/workflows/ci.yml)

Daihon は、コーディングエージェントとの開発を進める台本（プロジェクトの仕様、想定されるシナリオ、要件、操作手順とチェック、ペルソナ）の**形式**と、**仕様・シナリオ・実装がどこまで進んだか**を管理するものです。

Daihon がするのはそれだけです。[Gekidan](https://github.com/maromocooo/Gekidan) の中での分担は次のとおりです。

| | 担当 | 台本に書き込める範囲 |
| :--- | :--- | :--- |
| **Daihon** | 形式と進み具合の管理（`validate`・`status`・`context`・`check`・`diff`・TUI） | — |
| **Sakka** | ユーザーと対話しながら台本を書く（`sakka write`・`sakka add "…"`） | 中身（仕様・シナリオ・要件・手順・ペルソナ） |
| **Kantoku** | 見張り・デーモン・修正ループ・通知（`kantoku watch`・`kantoku daemon`・`kantoku notify`） | 状態（チェックの結果）だけ |
| 作業エージェント | 実装 | 書き込めない |

人が実機で確かめた結果は、人が `daihon check`（または TUI）で記録します。
形式の正確な仕様は [docs/scenario-format.md](docs/scenario-format.md)（v1・v2）です。台本を読み、形式チェックをし、状態を導出するクレート [`daihon-core`](crates/daihon-core/README.md) は Kantoku と Sakka も使います（形式を解釈するコードを 1 か所にするため）。

## インストール

Rust / Cargo の 1.89 以上が要ります（`rust-version = "1.89"`、edition 2024）。

```bash
git clone git@github.com:maromocooo/Daihon.git
cd Daihon
cargo install --path .
```

## 最小の手順（v2）

```bash
cd /path/to/your-project
daihon init --v2                     # .daihon.toml と daihon/spec.md・daihon/scenarios.md の雛形
daihon init-integration claude       # agy / codex も可。作業エージェント向けのスキルと常時ルール
sakka write                          # Sakka と対話して台本を書く
daihon validate                      # 形式チェック
daihon status                        # 進み具合（1 シナリオ 1 行、チェックごとの根拠）
daihon context                       # 次に着手するシナリオの手順とチェック（作業エージェント向け）
kantoku watch --root .               # 見張りは Kantoku
daihon check <シナリオ> <チェック> --pass --device "内蔵キーボード"   # 人が実機で確かめた結果
daihon approve persona <id>          # ペルソナの承認（オーナーだけ）
daihon diff --since HEAD~1           # シナリオ一覧の変化
daihon view --serve                  # やることと進み具合を 127.0.0.1:8787 でブラウザに出し、承認と人の確認をボタンで記録する（別の Mac からは ssh -N -L で転送）
daihon tui                           # 進み具合を見て、[manual] のチェックを記録する
```

v1 の台本（`scenarios/*.md`）は移さなくてもそのまま使えます。`validate`・`status`・`context`・`check`（本文に書き戻す）・TUI は今までどおり読みます。v2 に移すときは `daihon migrate` で v2 の台本を作れます（v1 のファイルは消しません）。

## コマンド

| コマンド | 役割 |
| :--- | :--- |
| `daihon init [--v2 [--project <id>] [--title <名前>]]` | `.daihon.toml` と台本の置き場所（v1 は `scenarios/`、v2 は `daihon/`）を作り、`.gitignore` に `.daihon/` を足す |
| `daihon validate [path] [--json]` | 形式と状態の整合性をチェックする（v1・v2） |
| `daihon status [--json]` | シナリオ一覧と進み具合（v2: ペルソナ・シナリオ 1 行・根拠・先行調査・人の確認・未仕分けの発見） |
| `daihon context [--scenario <id>] [--for worker\|yakusha] [--json]` | 次のシナリオについて、作業エージェント（または Yakusha）に渡すもの |
| `daihon check <シナリオ> <チェック> --pass\|--fail\|--reset` | 人が確かめた結果を記録する（v2 は `state/` に `by: human`、v1 は本文に書き戻す）。`daihon check spike <id> --go\|--conditional <条件>\|--no-go --reason <根拠> [--unmet p1,p2]` で先行調査の結果（`--unmet` は満たせなかった合格条件） |
| `daihon ci record --run <URL> --workflow <ファイル名> --commit <commit> --conclusion <結論> [--tests <通過>,<失敗>]` | CI の run の記録を `state/ci-runs.json` に足す（v2。`by: ci`。下の「CI の記録」） |
| `daihon ci list [--all] [--json]` | CI の記録を読む（既定はリポジトリとワークフローの組ごとに最新の 1 件、`--all` は全部を古い順に） |
| `daihon approve persona <id>` | ペルソナを承認する（v2）。`daihon check` と同じく、エージェントの目印（空でない環境変数 `DAIHON_AGENT`。Kantoku が修正ループの開発役に付ける）のある環境からは断り、状態を変えない（`daihon view --serve` のページの記録も同じ）。人の記録を書いたら、書いたファイルのハッシュを git の管理フォルダの `daihon/human-records.log` に控える（開発役が動いているあいだの人の記録を、Kantoku が失格に数えないため） |
| `daihon diff [--since <ref>] [--json]` | git の 2 つの時点のシナリオ一覧を比べる（v2） |
| `daihon view [--out <file>\|--serve [--port 8787]] [--since <ref>] [--visit-gap 30m]` | 1 枚の HTML にする（v2）。一番上に「あなたがやること」（承認・人の確認・判断）、続いて前回見たときからの変更（足した・変えた・見送ったシナリオと、落ちた確認・先行調査の結果。commit していないものも含む）、進み具合、シナリオ、ペルソナ。既定では前回ページを見た回の最後と比べる（前にページを出してから `--visit-gap`（既定 30 分）あいたら新しい回。見た時点は手元の `.daihon/` にだけ覚える）。`--since <ref>` ならその版と比べる。`--out` のページにはボタンが無く記録のコマンドが出る。`--serve` は 127.0.0.1 だけで待ち受け、開き直すたびに読み直し、承認と人の確認をボタンで記録できる（ページに埋め込んだ合言葉があるときだけ受け付け、書くのは状態だけ）。ページと記録の受け口は daihon-core の `page`・`viewserve`・`visit` にある |
| `daihon spec` | 形式の仕様を出す |
| `daihon migrate [--dry-run]` | v1 の台本から v2 の台本を作る（v1 のファイルは残す） |
| `daihon tui` | 台本と進み具合を見て、`[manual]` のチェックを記録する（v1・v2） |
| `daihon init-integration <agy\|codex\|claude> [--no-rules]` | 作業エージェント向けのスキルと常時ルールを入れる（ライフサイクルのフックは入れない） |
| `daihon build-info [--json]` | 実行ファイルを作ったときの commit とソースのハッシュを出し、いまのソースと比べる（下の「ビルドの情報」。`DAIHON_BUILD_SOURCE` で比べる場所を差し替えられる） |

## CI の記録

CI の run を読んで分かったことは、人の記録ではなく CI の記録（`by: ci`）として、run の URL と commit つきで残します。人が実機で確かめた記録と見分けがつくようにするためです。

- `daihon ci record --run https://github.com/<所有者>/<名前>/actions/runs/<数字> --workflow ci.yml --commit <7〜40 桁の 16 進> --conclusion success --tests 96,0` で `state/ci-runs.json` の後ろに 1 件足します（前の記録は消しません）。先行調査の結果を CI で確かめたときは `daihon check spike <id> --go|--conditional <条件>|--no-go --reason <根拠> --ci-run <URL> --commit <commit> [--tests <通過>,<失敗>]` で記録します（前の結果は履歴に残ります）。
- 道具は run を確かめません（GitHub を見に行かず、記録にはいつも `run_checked: false` が付きます）。打つ人が run のログの `test result:` を読んで、テストの数を `--tests` で渡します。CI の結論が成功でもテストが落ちていることがあるので、数の無い記録は「テストの数は読んでいない」と出し、結論の成功をテストが通ったとは言いません。結論が `success` なのに失敗が 1 以上の入力は断ります。
- run の URL の形が違う、commit が 7〜40 桁の 16 進でない、テストの数が `<通過>,<失敗>` の形でない入力も断り、何も書きません。
- 人も、目印 `DAIHON_AGENT` のあるエージェントも打てます（`actor` は目印の値、無ければ `owner`）。中から呼ばれた印 `GEKIDAN_INSIDE_RUN` があるときは断り、何も書きません。CI の記録は `human-records.log` に足しません。`--ci-run` の無い `daihon check` は、目印つきでは今までどおり断ります。
- `daihon status`・`daihon ci list`・`daihon view` のページは、「CI の記録」と「道具は run を確かめていない」の語と、run の URL と commit の頭 7 文字つきで出します。
- 記録の形・読み書き・形式チェックは daihon-core の `ci` にあります。`by: ci` の記録に `evidence.run_url`・`evidence.commit`・`evidence.run_checked` が無ければ `V2-STATE-RECORD` のエラーです。

## ビルドの情報

`daihon build-info [--json]` は、実行ファイルを作ったときの commit（git が無ければ分からないと出す）、作ったときのソースの場所（`daihon-core` を含むリポジトリ全体）、作ったときのソースのハッシュ、いまのソースのハッシュ、いまのソースと同じか（同じ／違う／比べられない）を出します。`kantoku build-info` と同じ形なので、Kantoku の修正ループが判定の前に、実行ファイルが古くないかを確かめられます。

- `--json` では、キーがちょうど `name`（`daihon`）・`version`（`daihon --version` の版と同じ。`--version` は今までどおり `daihon <版>` の 1 行）・`commit`（40 桁の 16 進数か `null`）・`source`・`source_hash`（`sha256:` と 64 桁の 16 進数）・`source_hash_now`（同じ形か `null`）・`source_check`（`same`・`different`・`unknown`）の 1 つのオブジェクトを出します。終了コードは 0 です。
- ソースのハッシュは、ソースの場所の中のファイルのうち、`.git` と `target/` と git が無視するものを除いた全部（`.rs` 以外も。git の管理下にないときは `.git` と `target/` を除いた全部）の、場所（ソースの場所からの相対）と中身から作ります。ファイルの時刻と権限は入らないので、merge・ブランチの切り替え・stash で時刻だけが変わっても `same` のままです。作り直すたびに、そのときのソースのハッシュが実行ファイルに入ります（`.rs` 以外のファイルだけが変わったときも）。
- 環境変数 `DAIHON_BUILD_SOURCE` に場所を渡すと、`daihon build-info` はそこをいまのソースとして比べ、`source` にもその場所が出ます。その場所が無いときは `source_check` が `unknown`、`source_hash_now` が `null` で、終了コードは 0 のままです。

## 状態のファイルを書く瞬間のロック

`daihon check`・`daihon approve persona`・`daihon view --serve` のページのボタンは、状態のファイルを書く瞬間だけ、リポジトリのルートの `.daihon/state.lock` に OS のファイルロック（`flock` の排他ロック、`LOCK_EX`）を取ります。ほかが持っていれば少し待ってから書き、5 秒待っても取れないときは状態を変えずに断ります（ページのボタンには 503 と理由の JSON が返ります）。Kantoku の見張りのロックとは別なので、見張りが動いていても記録は断りません。

ほかの道具から同じロックをつかむときは、同じファイルに `flock` の排他ロックを取ります（例: `perl -MFcntl=:flock -e 'open my $f, ">>", ".daihon/state.lock" or die; flock($f, LOCK_EX) or die; sleep 2'`）。

人の記録（人の確認・ペルソナの承認）を付けた時点で、同じリポジトリで Kantoku の見張りか修正ループが動いていたら、git の管理フォルダの `daihon/agent-time-records.jsonl` に控え、`daihon view` の「前回見たときからの変更」でその記録に印を付けます（見張りは `.kantoku/watch/watch.lock`、修正ループは `.kantoku/fix/running.lock` をつかんでいるかで見分けます）。

## 承認をその場で commit する

デーモンだけが回すプロジェクトでは、`.daihon.toml` に次を書くと、承認を書いたその場で、承認した人の機械で承認の記録が commit されます。

```toml
[commit]
approvals = true
```

このとき `daihon approve persona <id>` は、承認を記録したあと、台本の `state/approvals.json` だけを（まだ git に無い最初の承認でも）、いま checkout されているブランチに、その機械の git の名義で commit します。題名に `daihon approve persona <id>` が入り、push はしません。出力に commit の id と承認の記録のパスが出ます。index に積んであるほかのファイルや commit していないほかの変更はそのまま残ります（一時的な index で commit を作り、ブランチを進めたあとで、使う人の index の承認の記録の行だけをそろえます）。commit のフックは走りません。

設定が無い（既定）・`false`・真偽値でない値のときは commit せず、ほかのコマンドも今までどおり動きます。commit しない・できないとき（設定が無効、git のリポジトリの中でない、承認の記録が `.gitignore` に当たる、HEAD がブランチを指していない、git の名義が無くて commit に失敗した、Kantoku の修正ループが回っている。修正ループは、`.kantoku/auto-fix-running.json` の `pid` のプロセスが動いているか、`.kantoku/fix/running.lock` をほかのプロセスが握っているかで見分け、`pid` のプロセスが動いていない古い印は回していないとみなす）は、承認を今までどおり記録して終了コード 0 で終わり、commit しなかった理由と、自分で commit するコマンド（`git add -- <パス> && git commit -m "daihon approve persona <id>" -- <パス>`）を出します。commit に失敗しても、index と作業中のフォルダは元のままです。エージェントの目印（`DAIHON_AGENT`）があるときは今までどおり断り、承認の記録も git も変えません。

## 移ったコマンド

以前の Daihon は、登録・見張り・修正ループ・通知もしていました。これらは Sakka と Kantoku に移りました。古い名前は今も受け付け、代わりのコマンドを案内します。

| 以前 | 今 |
| :--- | :--- |
| `daihon register "…"`・`daihon togaki …`・TUI の `t` / `n` | `sakka add "…"`・`sakka write` |
| `daihon watch`（`--background`・`--interval`・`--stop`） | `kantoku watch --root .`（`--interval 15m`・`--stop`）・`kantoku daemon start` |
| `daihon hook install`（git の post-commit） | `kantoku watch --root . --interval 15m` か Kantoku のデーモン |
| `daihon fix` | `kantoku fix` |
| `daihon notify test` | `kantoku notify --root . --test`・`kantoku manual --root . --notify` |
| `daihon hook-event …`（エージェントのフック） | なし（何もせず終了コード 0） |

人が打った場合は終了コード 2 です。以前の版が入れたフックの形（git の post-commit からの `daihon watch --background --if-changed`、エージェントの設定からの `daihon hook-event …`）は終了コード 0 なので、既存のプロジェクトのコミットやエージェントの起動は失敗しません。`.daihon.toml` に残っている古いキー（`[agents]`・`[watcher]`・`[drift]`・`[environment]`・`[loop_policy]`・`[notify]`）は読み飛ばします。

## ドキュメント

- **導入と日常の使い方**: [docs/getting-started.md](docs/getting-started.md)
- **台本の形式の仕様**: [docs/scenario-format.md](docs/scenario-format.md)
- **daihon-core（Kantoku・Sakka の実装者向け）**: [crates/daihon-core/README.md](crates/daihon-core/README.md)

## 開発・テスト

```bash
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```

## ライセンス

次のどちらかのライセンスを選んで使えます。

- MIT License（[LICENSE-MIT](LICENSE-MIT)）
- Apache License, Version 2.0（[LICENSE-APACHE](LICENSE-APACHE)）

とくに断りがない限り、このプロジェクトに取り込まれることを意図して送られた貢献（Apache-2.0 のライセンスで定めるもの）は、追加の条件なしに、上の 2 つのライセンスの両方で提供されるものとします。
