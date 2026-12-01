# 台本の形式仕様（v1・v2）

本ドキュメントは、Daihon の台本（シナリオ駆動開発の台本）の保存形式を定義します。

- **第 1 部（1〜7 章）: v1**。1 ファイル 1 シナリオの Markdown に、状態（`[x]`・`status`）も書き込む形式です。今も有効で、v1 のプロジェクトはこのまま読み書きできます。
- **第 2 部（8〜23 章）: v2**。v1 の拡張です。プロジェクトの仕様・ペルソナ・シナリオ一覧・要件・先行調査を足し、中身（定義）と状態（検証結果）を別のファイルに分けます。

v2 のシナリオ詳細ファイル（15 章）は、v1 のシナリオファイルから状態の記述を除き、要件と「操作 → 期待」の形のチェックを足したものです。v1 の状態の整合性ルール（5 章）は、v2 では状態を導出する規則として引き継ぎます（19 章）。

---

# 第 1 部 v1（シナリオ保存形式）

本部は、台本を書く側（Sakka）・見張る側（Kantoku）・表示する側（Daihon の `status`・TUI など）の共通の約束となる、v1 のシナリオファイルの保存形式を定義します。

## 1. 配置とファイル名

- 対象プロダクトのリポジトリ内（既定: `scenarios/`）に Markdown ファイル（`.md`）として配置します。
- 推奨ファイル名: `<連番2桁>-<id>.md`（例: `01-rio-herdr-cross-machine.md`）。
- 1 ファイルにつき 1 シナリオを記述します。ユーザーはファイルを足すだけでシナリオを何本でも追加でき、既存ファイルは壊れません。

## 2. 全体構造

シナリオファイルは **YAML front matter** と **Markdown 本文** から構成されます。
自然言語の本文（`## 概要`）の下に、検証可能なステップ（`## ステップ`）と各ステップの OK 条件チェック項目が並びます。

```markdown
---
id: <kebab-case-id>
title: <シナリオの短い題名>
priority: P0
status: pending
last_checked_at: null
last_checked_by: null
notified_pass_at: null
tags:
  - core-workflow
---

## 概要
このシナリオで実現したい使い方・目的を自然言語で書きます。
エージェントによる状態書き戻し時、このセクションは一切改変されません。

## ステップ

### Step 1: <ステップの題名>
- status: pending

- [ ] [auto] s1-c1: <コマンドや SSH 等で自動検証できる OK 条件>
- [ ] [manual] s1-c2: <実機 GUI や操作感など人が確認する OK 条件>
```

## 3. YAML Front Matter 仕様

| フィールド | 必須 | 型 / 値 | 説明 |
| :--- | :---: | :--- | :--- |
| `id` | 必須 | kebab-case 文字列 (`^[a-z0-9]+(-[a-z0-9]+)*$`) | シナリオ識別子。同一ディレクトリ内で一意であること。 |
| `title` | 必須 | 非空文字列 | 一覧や通知に表示するシナリオ名。 |
| `kind` | 任意 | `scenario`（既定） \| `togaki` | 本筋シナリオ（`scenario`）か、親にぶら下がる枝葉・品質要件のト書き（`togaki`）か。 |
| `parent` | 条件付き必須 | kebab-case シナリオ ID | `kind: togaki` のとき必須。同一ディレクトリ内の親シナリオ ID を指定する（循環禁止）。 |
| `attach_step` | 任意 | 1 以上の整数 | `kind: togaki` が親シナリオの特定ステップに紐づく場合に指定。 |
| `priority` | 必須 | `P0` \| `P1` \| `P2` \| `P3` | 優先度（`P0` が最優先）。 |
| `status` | 必須 | `pending` \| `in_progress` \| `passed` \| `failed` \| `ready_for_manual` | シナリオ全体の状態。 |
| `last_checked_at` | 任意 | `null` または RFC 3339 日時文字列 | 見張り役が最後に検証した日時（例: `2026-11-25T09:30:00+09:00`）。 |
| `last_checked_by` | 任意 | `null` または非空文字列 | 最後に検証した主体（例: `codex`, `agy`, `claude`, `manual`）。 |
| `notified_pass_at` | 任意 | `null` または RFC 3339 日時文字列 | 全ステップ通過（または確認待ち）の通知を送った日時。重複通知の防止に使用。 |
| `tags` | 任意 | 文字列配列 | 検索・重複検出の補助タグ（既定: `[]`）。 |
| `hosts` | 任意 | 文字列配列 | 複数マシン検証で対象となる SSH ホスト名一覧（例: `["mac-studio", "ubuntu-4090"]`）。見張り役プロンプトへ自動注入されます。 |

未定義の拡張キーが front matter に含まれていても形式エラーにせず、書き戻し時に保持します。

## 4. 本文セクション仕様

### 4.1 `## 概要`（必須）
- 1 行以上の自然言語による説明が必要です。
- ユーザーが本当に試したい使い方や背景を書きます。状態更新時に書き換えられません。

### 4.2 `## ステップ`（必須）
- `## 概要` の後に配置します。
- 1 つ以上のステップ見出し `### Step <N>: <タイトル>` を含みます。
  - `<N>` は `1` から始まる連番（`1, 2, 3, ...`）でなければなりません。
  - `<タイトル>` は非空文字列です。

### 4.3 ステップのメタデータ行
ステップ見出しの直後に `- <key>: <value>` 形式で記述します。

| キー | 必須 | 値 | 説明 |
| :--- | :---: | :--- | :--- |
| `status` | 必須 | `pending` \| `in_progress` \| `passed` \| `failed` \| `ready_for_manual` | このステップの状態。 |
| `failed_check` | 条件付き必須 | `<check-id>` | `status: failed` のとき必須。失敗したチェック項目 ID を指定する。 |
| `summary` | 任意 | 非空文字列 | ステップ結果の短い補足。 |

### 4.4 チェック項目（OK 条件）
各ステップに 1 つ以上のチェック項目を記述します。

```text
- [<state>] [<mode>] <check-id>: <OK条件の説明>
  - reason: <失敗理由や補足（任意・失敗時に推奨）>
```

- **`<state>`（状態記号）**
  - `[ ]`: `pending`（未検証／手動確認待ち）
  - `[x]`: `passed`（通過）
  - `[!]`: `failed`（失敗・停止）
- **`<mode>`（検証区分）**
  - `[auto]`: 見張り役エージェントがコマンド・テスト・SSH 等で自動検証する項目。
  - `[manual]`: GUI の描画や操作感など、実機で人が確認する項目。見張り役はスキップして既存の状態を保持する。
- **`<check-id>`（チェック項目 ID）**
  - `^[a-zA-Z0-9][a-zA-Z0-9_-]*$` に一致する文字列（推奨: `s1-c1`, `s2-c2`）。
  - 1 つのシナリオ内で一意であること。
- **`  - reason: ...`（任意）**
  - チェック項目行の直下に 2 スペース以上インデントして記述する。失敗原因や見張り役の所見を短く残すために使用する。

## 5. 状態の整合性ルール

形式チェッカ（`daihon validate`）は、チェック項目の状態とステップ・シナリオ全体の状態に矛盾がないことを検証します。

### ステップ状態
- **`failed`**: 1 つ以上の項目が `[!]` であり、かつ `failed_check` がそのステップ内の `[!]` 項目 ID を指していること。
- **`passed`**: ステップ内の全項目（`auto` / `manual` 問わず）が `[x]` であること。
- **`ready_for_manual`**: `[!]` 項目がなく、`auto` 項目がすべて `[x]` であり、かつ未確認（`[ ]`）の `manual` 項目が 1 つ以上残っていること。
- **`in_progress`**: `[!]` 項目がなく、一部の項目が `[x]` であり、かつ未検証（`[ ]`）の `auto` 項目が 1 つ以上残っていること。
- **`pending`**: 全項目が `[ ]` であること。

### シナリオ全体状態（front matter の `status`）
- **`failed`**: いずれかのステップが `failed` であること。
- **`passed`**: 全ステップが `passed` であること。
- **`ready_for_manual`**: `failed` のステップがなく、全ステップの `auto` 項目がすべて `[x]` であり、かつ未確認の `manual` 項目が 1 つ以上残っていること（全自動チェック通過・ドッグフーディング可能状態）。
- **`in_progress`**: `failed` のステップがなく、1 つ以上の項目が `[x]`（またはステップが `in_progress`）であり、かつ未検証の `auto` 項目が残っていること。
- **`pending`**: 全ステップが `pending` であること。

## 6. 状態書き戻しの原則

見張り役や手動チェックコマンドがシナリオファイルを更新する際は、以下を守ります。

1. `## 概要` およびその他の自由記述セクションは 1 文字も変更しない。
2. front matter の状態欄（`status`, `last_checked_at`, `last_checked_by`, `notified_pass_at`）と、ステップの状態行・チェック状態行・`reason` 行のみを最小差分で更新する。
3. 新規シナリオ登録時は既存シナリオファイルに触れない。

## 7. 形式チェックコマンド

```bash
# 既定ディレクトリ（scenarios/）または指定ファイル／ディレクトリを検証
daihon validate examples/scenarios
daihon validate examples/scenarios/01-rio-herdr-cross-machine.md
```

### 7.1 寛容に読むもの（daihon-core の読み込み）

形式チェック（`daihon validate`）は 1〜6 章のとおり厳密に行います。一方、状態の表示や記録のための読み込み（daihon-core の `Project`）は、これまで Kantoku が読めていたファイルを読めるように寛容に読み、仕様にない書き方は警告（`V1-LENIENT`）にします。

| 書き方 | 読み方 |
| :--- | :--- |
| front matter が YAML として読めない（`title: a: b` など） | 行ごとに `key: value` として読む |
| front matter に `id` がない | そのファイルを読み飛ばす |
| `priority`・`status`・ステップの `status` がない | なくても読む（状態はチェックの記号から導出する） |
| `## Summary`（大文字小文字は問わない） | `## 概要` と同じ |
| `### Step 1：…`（全角のコロン） | `### Step 1: …` と同じ |
| 状態記号 `[X]` | `[x]`（通過）と同じ |
| 状態記号 `[-]`・`[~]`、そのほかの記号 | 未検証と同じ（記号は書き換えない） |
| 検証区分がない、または未知の区分 | `auto` として扱う |

状態を記録するときは、6 章の原則どおり、変える必要のある行（そのチェックの行と直後の `reason` 行、ステップの `status`・`failed_check` の行、front matter の `status`・`last_checked_at`・`last_checked_by`）だけを書き換え、ほかの行は 1 文字も変えません。

---

# 第 2 部 v2（台本形式）

## 8. v2 の全体像

### 8.1 v1 から変わる点

| | v1 | v2 |
| :--- | :--- | :--- |
| 置き場所 | `scenarios/*.md` | `daihon/` 以下の複数のファイル |
| プロジェクトの仕様 | なし | `spec.md` |
| ペルソナ | なし | `personas/<persona-id>.md`（オーナーが読んで承認する） |
| シナリオの洗い出し | 1 本ずつファイルを作る | `scenarios.md` に 1 行 1 シナリオで全部並べる（**一覧が正本**） |
| 詳細（手順） | 全シナリオに必須 | 着手が近いシナリオだけ `scenarios/<scenario-id>.md` に書く |
| 要件 | なし | 詳細ファイルの `## 要件`（id つき） |
| チェックの書き方 | 自由文 | `操作 → 期待` |
| 人の確認 | `[manual]` | `[manual:<理由>]`。土台になる項目は `[foundation]` |
| リスク | なし | 一覧の `risk:` と、`spikes/` の先行調査 |
| 見送り | ファイルを消す | `## 見送り` に理由つきで残す |
| 状態 | 本文の `[x]`・`status` | `state/` の JSON。誰が何を根拠に付けたかを残す |
| Kantoku から Sakka への申し送り | なし | `state/findings/`（発見）と `triage.md`（仕分け） |

### 8.2 ファイル構成

```
<プロダクトのリポジトリ>/            ← リポジトリのルート（8.3）
  .daihon.toml                       設定（9 章）
  .daihon/                           実行時ディレクトリ（ログ・ロック・通知の記録。git に入れない）
  daihon/                            台本ディレクトリ（.daihon.toml の script_dir。既定 "daihon"）
    spec.md                          プロジェクトの仕様。front matter に daihon: 2（12 章）
    personas/<persona-id>.md         ペルソナ（13 章）
    scenarios.md                     シナリオ一覧（14 章）
    scenarios/<scenario-id>.md       シナリオの詳細: 概要・要件・リハーサルチェックリスト（15 章）
    spikes/<spike-id>.md             先行調査の定義（16 章）
    triage.md                        発見の仕分け（17 章）
    state/                           状態（18 章）。Kantoku と、人の daihon check・承認だけが書く
      scenarios/<scenario-id>.json   チェックごとの結果と根拠、通し稽古、仮想テストの穴
      spikes/<spike-id>.json         先行調査の結果
      approvals.json                 ペルソナの承認
      findings/<finding-id>.json     Kantoku（Yakusha を含む）から Sakka への発見
      scripts/<scenario-id>/<check-id>.sh   初回の検証で作った再実行用スクリプト
```

`state/` 以外（`spec.md`・`personas/`・`scenarios.md`・`scenarios/`・`spikes/`・`triage.md`）を **中身**、`state/` を **状態** と呼びます。中身には `[x]` も `status` も書きません。

### 8.3 用語

| 用語 | 意味 |
| :--- | :--- |
| リポジトリのルート | `.daihon.toml` のあるディレクトリ。ない場合は台本ディレクトリの親 |
| 台本ディレクトリ | `<ルート>/<script_dir>`。v2 の台本の置き場所 |
| 実行時ディレクトリ | `<ルート>/<state_dir>`（既定 `.daihon/`）。v1 からある、git に入れない作業用の置き場。v2 の `state/` とは別物 |
| 稼働中のシナリオ | `scenarios.md` の `## シナリオ` にある行 |
| 見送ったシナリオ | `scenarios.md` の `## 見送り` にある行 |
| 定義ハッシュ | チェックや先行調査の定義から計算するハッシュ（11.7）。状態が古くなったかを判定する |

## 9. 版の見分け方と設定

### 9.1 `.daihon.toml` のキー

| キー | 既定 | 説明 |
| :--- | :--- | :--- |
| `script_dir` | `"daihon"` | v2 の台本ディレクトリ（ルートからの相対パス） |
| `scenarios_dir` | `"scenarios"` | v1 のシナリオの置き場所（v1 から変わらない） |
| `state_dir` | `".daihon"` | 実行時ディレクトリ（v1 から変わらない）。v2 の `state/` の場所ではない |

v2 の `state/` の場所は常に `<台本ディレクトリ>/state/` で、設定では変えません。

### 9.2 判定の手順

1. `<ルート>/<script_dir>/spec.md` があれば **v2**。front matter の `daihon` が整数 `2` でなければ形式エラー（`V2-LAYOUT-VERSION`）。このとき v1 として読み直さない。`3` 以上はこの版の daihon-core では読めない、というエラーにする。
2. 1 に当たらず、`<ルート>/<scenarios_dir>/` に `.md` があれば **v1**（1〜7 章）。
3. どちらでもなければ「台本なし」。
4. v2 と判定したとき、`<ルート>/<scenarios_dir>/` に `.md` が残っていれば警告（`V2-LAYOUT-V1-LEFTOVER`）。v1 側は読まない。

`daihon validate <パス>` でパスを指定したときは次のとおりです。

- ディレクトリに `spec.md` があれば、そのディレクトリを v2 の台本ディレクトリとして検証する。
- ファイルを指定したときは、親をたどって `spec.md` のある台本ディレクトリを探す。見つかればその台本全体を v2 として検証し、指定したファイルに関する指摘だけを出す。見つからなければ v1 のファイルとして検証する。
- それ以外のディレクトリは v1 として検証する。

> 注意: macOS の既定のファイルシステムは大文字と小文字を区別しないので、`daihon/` と `Daihon/` は同じ場所になります。リポジトリに `Daihon/` というフォルダ（例: Daihon をサブモジュールとして持つリポジトリ）があるときは、`script_dir` を別の名前にします。

## 10. 誰が何を書き、誰に何を見せるか

### 10.1 書き手

| ファイル | 書く | 読む | 備考 |
| :--- | :--- | :--- | :--- |
| `.daihon.toml` | 人（初回は `daihon init`） | 全員 | |
| `spec.md` | Sakka | 全員（Yakusha を除く） | |
| `personas/<id>.md` | Sakka | オーナー、Kantoku、Yakusha（自分のペルソナだけ） | オーナーが読んで承認する |
| `scenarios.md` | Sakka | 全員（Yakusha は自分のシナリオの行の説明だけ） | オーナーが読むのはペルソナと、この 1 行まで |
| `scenarios/<id>.md` | Sakka | Kantoku、作業エージェント（Yakusha は `## 概要` だけ） | |
| `spikes/<id>.md` | Sakka | Kantoku、作業エージェント | |
| `triage.md` | Sakka | Kantoku、オーナー | |
| `state/scenarios/<id>.json` | Kantoku、人（`daihon check`） | 全員（Yakusha を除く） | |
| `state/spikes/<id>.json` | Kantoku、人（`daihon check`） | 全員（Yakusha を除く） | |
| `state/approvals.json` | 人だけ（`daihon approve`、または Kantoku の画面でオーナーが承認した操作） | Kantoku、Sakka | |
| `state/findings/<id>.json` | Kantoku（Yakusha モードを含む） | Sakka | |
| `state/scripts/**` | Kantoku | Kantoku | |
| `.daihon/`（実行時） | Kantoku、`daihon` コマンド | Kantoku | git に入れない |

- **中身は Sakka だけが書く。** オーナーが手で直すことは妨げない（同じ形式チェックを通す）。
- **状態は Kantoku と、人が使う `daihon check`・`daihon approve` だけが書く。** Sakka は状態を読むが書かない。
- **作業エージェントと Yakusha は台本ディレクトリのどのファイルも書かない。** Yakusha の結果は Kantoku が状態に記録し、発見は `state/findings/` に置く。
- 例外: v1 からの移行（`daihon migrate`、22.3）は、人が明示的に実行したときに限り中身と状態の両方を作る。
- 書き手は形式からは検証できない。Kantoku は「作業エージェントのブランチの差分に台本ディレクトリが含まれていたら統合しない」のように運用で守る。

人が記録に使うコマンド（v2）:

| コマンド | 書くもの |
| :--- | :--- |
| `daihon check <scenario-id> <check-id> --pass\|--fail\|--reset [--reason <文>] [--device <実機の説明>] [--actor <名前>]` | `state/scenarios/<id>.json` に `by: human` の記録（v1 のプロジェクトでは 6 章どおり本文に書き戻す） |
| `daihon check <scenario-id> <check-id> --fail --reason <文> --gap <仮想側のチェック id>` | 上に加えて、仮想テストの穴（18.2） |
| `daihon check <scenario-id> <check-id> --foundation --pass\|--fail [--target <箱のパス>]` | 土台確認の記録（18.2） |
| `daihon check spike <spike-id> --go\|--conditional <条件>\|--no-go --reason <根拠> [--unmet <合格条件 id,…>] [--box <箱の場所>]` | `state/spikes/<id>.json` に `by: human` の結果。`--unmet`（`--no-go`・`--conditional` のときだけ）に渡した合格条件は `criteria` に `unmet` として書く。定義にない id があれば終了コード 1 で、何も書かない |
| `daihon approve persona <persona-id> [--by <名前>]` | `state/approvals.json`（確認を求めずに記録する。ないペルソナは終了コード 1 で、何も書かない） |

読むだけのコマンド: `daihon validate [パス]`・`daihon status [--json]`・`daihon context [--scenario <id>] [--for worker|yakusha] [--persona <id>] [--json]`（10.2 の抜き出し）・`daihon diff [--since <git の ref>]`（21 章）・`daihon spec`（この文書を出力）。台本を作るコマンド: `daihon init --v2 [--project <id>] [--title <表示名>]`（雛形）・`daihon migrate [--project <id>] [--dry-run]`（22.3）。`.daihon.toml` は今いるディレクトリ（または `--workdir`）でだけ探し、親へは遡らない。

### 10.2 誰に何を見せるか

| 相手 | 見せるもの | 見せないもの |
| :--- | :--- | :--- |
| オーナー | ペルソナ、一覧の行、差分（21 章）、人の確認のリスト | 手順（見てもよいが、読む前提にしない） |
| Sakka | すべて（状態・発見・仕分けを含む） | |
| 作業エージェント | `spec.md`、担当シナリオの行と詳細（要件・手順）、そのシナリオの状態の要約 | 状態の履歴 |
| Kantoku | すべて | |
| Yakusha | 自分のペルソナのファイル、シナリオの行の説明と `## 概要` | `spec.md`、要件、ステップ、チェック、状態 |

Yakusha に手順を見せないのは、手順を知らないと辿り着けない箇所や、シナリオの間がつながっていない箇所（台本の穴）を見つけるためです。そのため Sakka は `## 概要` に操作手順（打つコマンド、押すボタン）を書きません。

## 11. 共通の約束

### 11.1 文字コードと改行
- UTF-8（BOM なし）。改行は LF。CRLF も読めるが、書くときは LF にする。

### 11.2 front matter
- v1 と同じく、ファイル先頭の `---` から次の `---` までを YAML のマッピングとして読む。
- 各章で定義していないキーは形式エラーにせず、書き換えるときも保持する（各章で禁止したキーを除く）。

### 11.3 id

| 種類 | 形 | 一意の範囲 |
| :--- | :--- | :--- |
| プロジェクト・シナリオ・ペルソナ・先行調査・発見 | `^[a-z0-9]+(-[a-z0-9]+)*$`（kebab-case） | シナリオと先行調査は合わせて台本内で一意。ペルソナはペルソナの中で、発見は発見の中で一意 |
| チェック・要件・合格条件・通し稽古 | `^[A-Za-z0-9][A-Za-z0-9_-]*$` | 1 つのシナリオ（または先行調査）の中で一意。チェックと要件は合わせて一意 |

- id は名前であって位置ではない。並べ替えや挿入で既存の id を付け替えない（状態は id でひもづくので、付け替えると状態が失われる）。ステップを挿入したら新しい id を付ける（例: Step 1 と 2 の間に入れても既存の `s2-c1` は `s2-c1` のまま）。
- 消した id を別の意味で使い回さない。
- 台本の外からチェックを指すときは `<scenario-id>/<check-id>` と書く。

### 11.4 日時
- 日時は RFC 3339 で、時差を必ず付ける（例: `2026-12-02T09:30:00+09:00`）。
- 日付だけの欄（先行調査の期限）は `YYYY-MM-DD`。その日の終わり（評価するマシンの現地時刻）までを指す。

### 11.5 パス
- 状態に書くパスは、リポジトリのルートからの相対パスで、区切りは `/`。`..` でルートの外に出ない。
- URL を許す欄では `https://` で始まる URL も書ける。

### 11.6 補助行の値の並び
- `- <key>: <value>` の値が並びのときは `,`（半角カンマ）で区切る。前後の空白は無視する。空の要素は形式エラー。

### 11.7 正規化とハッシュ

状態が「検証した時点の定義」と同じかを確かめるため、定義からハッシュを計算します。

- `norm_block(text)`: CRLF と CR を LF にする → 各行の末尾の空白（半角空白・タブ）を除く → 先頭と末尾の空行を除く。
- `norm_inline(text)`: 前後の空白を除き、連続する空白（半角空白・タブ・改行・全角空白 U+3000）を半角空白 1 つにする。
- ハッシュ: 下の正準文字列の UTF-8 のバイト列の SHA-256 を、小文字の 16 進数にして `sha256:` を前に付ける（例: `sha256:3f5a…`）。
- 正準文字列は各行を LF でつなぎ、末尾に LF を付けない。値が空でも `key: ` の後の半角空白 1 つは残す。

| 対象 | 正準文字列 |
| :--- | :--- |
| チェックの定義 | `daihon-check/2` ／ `mode: <auto または manual>` ／ `human: <manual の理由を辞書順に , でつないだもの。なければ空>` ／ `foundation: <true または false>` ／ `operation: <norm_inline(操作)>` ／ `expect: <norm_inline(期待)>` の 6 行 |
| 先行調査の定義 | `daihon-spike/2` ／ `question: <norm_inline(問い)>` ／ 合格条件ごとに書かれた順で `criterion <id>: <norm_inline(条件)>` |
| ペルソナ | `norm_block(ファイル全体)`（front matter を含む） |
| シナリオの目的（通し稽古用） | `daihon-purpose/2` ／ `summary: <norm_inline(一覧の行の説明)>` ／ `personas: <ペルソナ id を書かれた順に , でつないだもの>` ／ `overview: <norm_inline(## 概要 の本文)。詳細ファイルがなければ空>` |

チェックの例（``- [auto] s1-c1: `sample-cli list` を実行する → 出力に `demo` がある``）の正準文字列:

```text
daihon-check/2
mode: auto
human: 
foundation: false
operation: `sample-cli list` を実行する
expect: 出力に `demo` がある
```

チェックの id・`covers:`・ステップの題名・並び順はハッシュに入れません。これらを変えても状態は古くなりません。

## 12. `spec.md`（プロジェクトの仕様）

```markdown
---
daihon: 2
project: sample-cli
title: 試験台 CLI
---

# 試験台 CLI

## 目的
ターミナルで作業セッションを作り、別のマシンへ引き継いで続きから再開できるようにする小さな CLI。

## 対象外
- クラウドへの同期や、アカウントの登録が要る機能
```

front matter:

| キー | 必須 | 値 | 説明 |
| :--- | :---: | :--- | :--- |
| `daihon` | 必須 | 整数 `2` | 形式の版。これがあれば v2（9.2） |
| `project` | 必須 | kebab-case | プロジェクトの id |
| `title` | 任意 | 非空文字列 | 表示名。省略時は `project` |

本文:

- `## 目的`（必須・非空）: このプロダクトで何を実現するか。
- 推奨: `## 対象`（誰が使うか。詳しくは `personas/`）、`## 環境`（OS・端末など）、`## 対象外`、`## 制約`、`## 用語`。
- 最初の `## ` より前と、ほかの `## ` 見出しは自由記述。

## 13. `personas/<persona-id>.md`（ペルソナ）

```markdown
---
id: solo-dev
name: ひとりで開発する人
---

## 人物像
ひとりで小さなプロダクトを開発している。1 日の大半をターミナルで過ごす。

## 目的
作業の区切りごとに状態を残し、中断しても迷わずに続きへ戻りたい。

## 前提知識
- シェルの基本操作と終了コードは分かる
- sample-cli のサブコマンドは覚えていない
```

front matter:

| キー | 必須 | 説明 |
| :--- | :---: | :--- |
| `id` | 必須 | kebab-case。ファイル名（拡張子を除く）と同じ |
| `name` | 必須 | 表示名（非空） |

本文:

| 見出し | 必須 | 内容 |
| :--- | :---: | :--- |
| `## 人物像` | 必須 | どんな人か |
| `## 目的` | 必須 | このプロダクトで何をしたいか |
| `## 前提知識` | 必須 | 知っていること・知らないこと。Yakusha が「知らないはずの操作」をしないため |
| `## 環境` | 任意 | 使う機械・OS・入力デバイスなど |
| `## 我慢できないこと` | 任意 | 不満になること（待ち時間など）。AI のユーザー役は遅延や操作感の悪さを拾いにくいので、ここに書いておく |
| `## しないこと` | 任意 | このペルソナがしない操作（説明書を読む、など） |

- 実在の人物を書かない（公開リポジトリに置くため）。
- オーナーが読んで承認する（18.4）。承認したあとにファイルが変わると未承認に戻る。
- どの稼働中のシナリオからも参照されないペルソナは警告（`V2-PERSONA-UNUSED`）。

## 14. `scenarios.md`（シナリオ一覧）

一覧が正本です。シナリオの id・1 行の説明・優先度・ペルソナ・リスク・依存はここにだけ書きます。

### 14.1 全体の形

```markdown
# シナリオ一覧

## シナリオ

### セッション
- `session-start` [P0] @solo-dev: 作業セッションを作り、一覧で確かめる
- `session-handoff` [P0] @two-machine-dev: 別のマシン向けにセッションを引き継ぎ、そのマシンで続きから再開する
  - risk: multi-machine
  - after: session-start

## 見送り
- `cloud-sync` [P2] @two-machine-dev: セッションをクラウドに同期して、どのマシンからでも開く
  - reason: アカウントの登録と外部サービスへの送信が要り、spec.md の制約に反する
```

- front matter は置かない。
- 最初の `## ` 見出しより前は自由記述（題名や説明）。
- `## ` 見出しは `## シナリオ`（必須）・`## 見送り`（任意）・`## メモ`（任意、自由記述）の 3 つだけ。それ以外の `## ` 見出しは形式エラー（`V2-LIST-SYNTAX`）。
- `## シナリオ` と `## 見送り` の中に書けるのは、空行・グループ見出し（`### <名前>`）・行・補助行だけ。それ以外の行は形式エラー。
- 一覧の並びは表示の順。Kantoku は、依存を満たすものの中から、優先度の高い順、同じ優先度なら一覧の上から着手する。

### 14.2 行の文法

```text
- `<scenario-id>` [<priority>] @<persona-id> [@<persona-id> ...]: <説明>
```

稼働中の行の正規表現（行末の空白は除いてから当てる）:

```text
^- `([a-z0-9]+(?:-[a-z0-9]+)*)` \[(P[0-3])\] (@[a-z0-9]+(?:-[a-z0-9]+)*(?: @[a-z0-9]+(?:-[a-z0-9]+)*)*): (\S.*)$
```

見送りの行の正規表現（優先度とペルソナは任意）:

```text
^- `([a-z0-9]+(?:-[a-z0-9]+)*)`(?: \[(P[0-3])\])?((?: @[a-z0-9]+(?:-[a-z0-9]+)*)*): (\S.*)$
```

- 要素の間は半角空白 1 つ。区切りの `:` は半角。
- **説明**: ペルソナがすること・できることを、ユーザーから見える言葉で 1 行。80 文字を超えたら警告（`V2-LIST-LONG`）。
- **優先度**: `P0`〜`P3`（v1 と同じ。`P0` が最優先）。
- **ペルソナ**: 稼働中の行は 1 人以上必須（`V2-LIST-PERSONA`）。ペルソナだけが欠けた稼働中の行（``- `a` [P0]: …``）は、行の正規表現に合わなくても `V2-LIST-ROW` ではなく `V2-LIST-PERSONA` を出す（優先度が欠けた稼働中の行は `V2-LIST-ROW`）。`personas/<persona-id>.md` が存在すること。同じペルソナを 2 回書かない。先頭のペルソナを主なペルソナとする（通し稽古の既定）。
  - 「どのペルソナがどのシナリオで使うか」を答えられない機能は台本に入れない。そういう機能は `## 見送り` に理由つきで書く。
- 例:

```text
- `write-script` [P0] @solo-dev: Sakka と対話して台本を書き上げる
- `session-archive` [P3] @solo-dev @two-machine-dev: 終わったセッションを片づけて、一覧を短く保つ
```

### 14.3 補助行

行の直下に、半角空白 2 つ（またはタブ）でインデントして `- <key>: <value>` を書きます。

| キー | 稼働中 | 見送り | 値 |
| :--- | :---: | :---: | :--- |
| `risk` | 任意 | 任意 | リスクフラグの並び（14.4） |
| `after` | 任意 | 書けない | 依存先の並び（14.5） |
| `tags` | 任意 | 任意 | タグ（非空文字列）の並び |
| `reason` | 書けない | 必須 | 見送った理由（1 行、非空） |

- キーの順は自由。同じキーは 1 つの行に 1 回まで。未知のキーは形式エラー（`V2-LIST-SUBLINE`）。

### 14.4 リスクフラグ

課題になりそうな箇所を、見立てではなく機械的な条件で示します（LLM の難易度の見立ては楽観に寄るため）。

| フラグ | 立てる条件 |
| :--- | :--- |
| `os-permission` | OS の権限や許可の操作（アクセシビリティ、入力監視、画面収録、通知、カメラ、フルディスクアクセスなど）が要る |
| `input-device` | キーボード・マウス・IME・ゲームパッドなど、入力デバイスの扱いに依存する |
| `real-device` | 特定の実機・ハードウェア・物理環境でないと確かめられない |
| `multi-machine` | 2 台以上のマシンをまたぐ |
| `third-party-app` | 他社のアプリやサービスの挙動に依存する |
| `numeric-target` | 遅延・速度・容量などの数値目標がある |
| `no-prior-art` | 同じことをしている OSS が見つからない |

- モデル（Sakka・Yakusha・判定モデル・強いモデル）に頼ること自体は `third-party-app` に当たらない（プロダクトが他社のアプリやサービスに頼るときだけ立てる）。
- `x-` で始まる独自のフラグは書ける（中身は検証しない）。それ以外の未知の値は形式エラー（`V2-LIST-RISK`）。
- リスクフラグがあるのに `after:` に先行調査が 1 つもなければ警告（`V2-LIST-RISK-NOSPIKE`）。
- 立て忘れの検出（警告 `V2-RISK-IMPLIED`）: 詳細に `[manual:physical-input]` があるのに `input-device` がない／`[manual:os-dialog]` があるのに `os-permission` がない／詳細の `hosts` が 2 つ以上あるのに `multi-machine` がない。

### 14.5 依存（`after`）

「この先行調査・このシナリオの結果が出るまで着手しない」を書きます。

- `<scenario-id>`: 一覧（稼働中または見送り）にあること。自分自身や循環は形式エラー（`V2-LIST-AFTER`）。見送ったシナリオを指したら警告（`V2-LIST-AFTER-DECLINED`。満たされることがないため）。
- `spike:<spike-id>`: `spikes/<spike-id>.md` があること。
- 満たされたかの判定は 19.5。Kantoku はリスクフラグつきのシナリオが依存する先行調査を最初に片づけ、依存するシナリオには結果が出るまで着手しない。
- 例: `  - after: spike:global-hotkey, session-start`

### 14.6 見送り

- 見送った機能は消さずに `## 見送り` に移し、`reason:` を書く（ないと形式エラー `V2-LIST-REASON`）。
- 復活させるときは行を `## シナリオ` に戻す（id は同じ。ペルソナを書く）。
- 見送ったシナリオの詳細ファイルや状態は残っていてよい。Kantoku は検証しない。
- id は稼働中と見送りを合わせて一意（`V2-LIST-DUP-ID`）。

## 15. `scenarios/<scenario-id>.md`（シナリオの詳細）

着手が近いシナリオだけに書きます。v1 のシナリオファイルから状態の記述を除き、要件と「操作 → 期待」の形のチェックを足したものです。

### 15.1 例

```markdown
---
id: session-start
---

## 概要
作業を始めるときに名前をつけてセッションを作り、あとで一覧から見つけられるようにする。

## 要件
- r1: 名前を 1 つ渡すだけでセッションを作れる
- r2: 作ったセッションは一覧に名前で出る

## ステップ

### Step 1: セッションを作って一覧に出す
- [auto] s1-c1: 空の `SAMPLE_CLI_HOME` で `sample-cli init demo` を実行する → 終了コード 0 で `initialized session: demo` と出る
  - covers: r1
- [auto] s1-c2: 続けて `sample-cli list` を実行する → 出力の行に `demo` がある
  - covers: r2
```

### 15.2 front matter

| キー | 必須 | 説明 |
| :--- | :---: | :--- |
| `id` | 必須 | ファイル名（拡張子を除く）と同じ。一覧（稼働中または見送り）にあること。なければ形式エラー（`V2-DETAIL-ORPHAN`） |
| `hosts` | 任意 | v1 と同じ（検証に使うマシンの別名の並び）。公開リポジトリに実在のホスト名を書かない |

次のキーは書かない（形式エラー `V2-DETAIL-FM`）:

- `title`・`priority`（一覧に書く）
- `status`・`last_checked_at`・`last_checked_by`・`notified_pass_at`（状態は `state/` に書く）
- `kind`・`parent`・`attach_step`（依存は一覧の `after:` に書く）

### 15.3 本文の見出し

| 見出し | 必須 | 内容 |
| :--- | :---: | :--- |
| `## 概要` | 必須・非空 | 目的と背景。Yakusha に渡すので操作手順を書かない（インラインコードがあれば警告 `V2-DETAIL-OVERVIEW-CODE`） |
| `## 要件` | 任意 | 15.4 |
| `## ステップ` | 必須 | 15.5 |

- 順は `## 概要` → `## 要件` → `## ステップ`。同じ見出しが 2 回あれば形式エラー（`V2-DETAIL-SECTION`）。
- ほかの `## ` 見出し（`## メモ` など）は自由記述として保持し、解釈しない。
- コードフェンスの中の見出しは数えない（v1 と同じ）。

### 15.4 要件

```text
- <req-id>: <要件>
```

- 1 行 1 要件。`## 要件` を書いたら 1 つ以上。空行のほかはこの形の行だけ（`V2-DETAIL-REQ`）。
- 要件は「何を満たすか」。どう確かめるかはチェックに書く。
- どのチェックの `covers:` からも指されない要件は警告（`V2-REQ-UNCOVERED`）。
- 推奨 id: `r1`, `r2`, …

### 15.5 ステップ

- `### Step <N>: <タイトル>`。`<N>` は 1 から始まる連番（v1 と同じ）。
- ステップのメタデータ行（`- status:`・`- failed_check:`・`- summary:`）は書かない（形式エラー `V2-DETAIL-STEP`。状態は `state/` に書く）。
- 各ステップにチェックが 1 つ以上。ステップの中に書けるのは空行・チェック行・チェックの補助行だけ。

### 15.6 チェック行

```text
- [<mode>] [foundation] <check-id>: <操作> → <期待>
  - covers: <req-id>, <req-id>
```

正規表現（`[foundation]` は任意）:

```text
^- \[(auto|manual)(?::([a-z0-9-]+(?:,[a-z0-9-]+)*))?\](?: \[foundation\])? ([A-Za-z0-9][A-Za-z0-9_-]*): (\S.*)$
```

- **状態記号を書かない。** `- [ ] [auto] …`・`- [x] …`・`- [!] …` のように書かれていたら形式エラー（`V2-CHECK-SYNTAX`。状態は `state/` に記録する）。判定の手順: `- [` で始まる行の、最初の `]` までの中身が、空・半角空白 1 つ・`x`・`X`・`!`・`-`・`~` のどれかなら状態記号とみなしてエラーにし、その後ろの `[…]` を検証区分として読み続ける（ほかの指摘も出せるように）。
- **検証区分（mode）**

| 書き方 | 意味 |
| :--- | :--- |
| `[auto]` | Kantoku が仮想で検証する（スクリプト・判定モデル・強いモデル） |
| `[manual:<理由>,<理由>]` | 人が実機で確かめる。理由は下の表から 1 つ以上 |
| `[manual]` | v1 の書き方。v2 でも読めるが、人が要る理由がないので警告（`V2-CHECK-MANUAL-REASON`） |

- **人が要る理由**

| 理由 | 条件 |
| :--- | :--- |
| `physical-input` | 物理デバイスからの入力（実キーボード・実マウス・IME など。自動操作の入力とは経路が違うことがある） |
| `os-dialog` | OS の権限ダイアログ・許可の操作 |
| `feel` | 遅延や操作感の体感 |
| `visual` | 見た目（描画の崩れ、読みやすさ） |

  - `x-` で始まる独自の理由は書ける。それ以外の未知の理由、同じ理由の重複、`[auto:…]` は形式エラー（`V2-CHECK-MODE`）。
  - 人が要るのは上の条件に当たるところだけにする。それ以外は仮想で確かめる。
- **土台（`[foundation]`）**
  - `manual` のチェックにだけ付けられる（`[auto]` に付けたら `V2-CHECK-MODE`）。
  - 意味: この上に多くが乗る項目。先行調査で動いた時点（または初めて確かめられるようになった時点）で 1 回、人が実機で確かめる（土台確認）。リリース前の確認は最終確認として別に残る。土台がリリース前に初めて実機で落ちると、その上に作ったものがやり直しになるため。
  - 土台確認の結果は通常の結果とは別に記録し、チェックを「通った」にはしない（18.2）。
  - 仮想で確かめられる部分は、別の `[auto]` チェックとして並べて書く。

```text
- [auto] s2-c1: 仮想キーボードから ctrl+alt+r を送る → 新しい端末が開き、直前のセッション名が出る
- [manual:physical-input] [foundation] s2-c2: 実キーボードで ctrl+alt+r を押す → 新しい端末が開き、直前のセッション名が出る
```

- **操作と期待**
  - 区切りは `→`（U+2192。前後の空白は任意）か `->`（前後に半角空白が要る）。
  - インラインコードの中の矢印は区切りとして数えない。インラインコードは、n 個の連続した `` ` `` から、次のちょうど n 個の連続した `` ` `` まで（CommonMark と同じ。二重にした ``` ``echo `a` `` ``` の中には `` ` `` を書ける）。閉じていない `` ` `` は形式エラー（`V2-CHECK-SYNTAX`）。
  - 区切りはコードの外にちょうど 1 つ。0 個や 2 個以上、または操作か期待が空なら形式エラー（`V2-CHECK-ARROW`）。
  - **操作**: 誰かが実際にする 1 つの操作（コマンドを打つ、ボタンを押す、画面を見る）。前提の準備も操作に含めてよい（「`sample-cli init demo` のあと `sample-cli list` を実行する」）。
  - **期待**: その結果として見えるもの（出力、画面、ファイル、終了コード）。
- **テストがあることだけを確かめる文は警告**（`V2-CHECK-TESTONLY`）。インラインコードを除いた本文に、次の正規表現のどれかが当たれば警告する（一覧は実装で増やしてよい）。

```text
テスト(で|により|によって|が|を通して)(自動)?(検証|確認)(でき|され)る
(自動|単体|結合|統合|E2E|e2e|ユニット)テスト(が|は)?(通る|パスする|ある|存在する)
(実行)?ログ(で|により|によって|から)(検証|確認)(でき|され)る
(検証|確認)(でき|され)ることを(検証|確認)する
(?i)\b(unit |integration |e2e )?tests? (pass|passes|exist|exists)\b
(?i)\bverified by (an? )?(automated |unit |integration |e2e )?tests?\b
```

  - 悪い例: `- [auto] s1-c1: 俯瞰エージェントへメッセージを送受信できることが自動テストで確認できる`
  - よい例: `- [auto] s1-c1: チャット欄に「こんにちは」と入れて送る → 10 秒以内に俯瞰エージェントの返事が画面に出る`
- **チェックの補助行**: `  - covers: <req-id>, …` だけ。指す要件はそのシナリオの `## 要件` にあること（`V2-CHECK-COVERS`）。`reason:` は v2 では書かない（`V2-DETAIL-STEP`。理由は状態に記録する）。ほかのキーは形式エラー。

## 16. `spikes/<spike-id>.md`（先行調査）

リスクフラグの付いた箇所が実装できるかを、着手の前に確かめるための定義です。

```markdown
---
id: global-hotkey
deadline: 2026-12-09
risk:
  - input-device
  - os-permission
---

## 問い
端末を前に出していなくても、常駐させたプロセスがグローバルなキーボードショートカットを受け取れるか？

## 合格条件
- p1: ブラウザを前に出して実キーボードで ctrl+alt+r を押す → 常駐プロセスのログに受け取った記録が出る
- p2: 仮想キーボードから同じ組み合わせを送る → p1 と同じ記録が出る

## 不可のとき
- 端末の中だけで効くショートカットにする（範囲を縮める）
```

front matter:

| キー | 必須 | 説明 |
| :--- | :---: | :--- |
| `id` | 必須 | kebab-case。ファイル名と同じ。シナリオの id と重ならない |
| `deadline` | 必須 | 期限（`YYYY-MM-DD`） |
| `risk` | 任意 | この調査で確かめるリスクフラグの並び（14.4 の値） |

本文:

| 見出し | 必須 | 内容 |
| :--- | :---: | :--- |
| `## 問い` | 必須 | はい／いいえで答えられる問いを 1 行だけ（空行を除いてちょうど 1 行）。末尾が `か？`・`か?`・`？`・`?` でなければ警告（`V2-SPIKE-QUESTION`） |
| `## 合格条件` | 必須 | `- <id>: <条件>` を 1 つ以上。「操作 → 期待」の形を勧める（区切りは必須にしない） |
| `## 背景` | 任意 | |
| `## 試し方` | 任意 | できるだけ本物の条件（実機・実アプリ・実際の権限）で試す |
| `## 不可のとき` | 任意 | 代替案。Sakka がユーザーと相談するときの材料 |

- どの稼働中のシナリオの `after:` からも指されない先行調査は警告（`V2-SPIKE-UNUSED`）。
- 試作は捨てず、小さく再現できる箱として残す。場所は結果（18.3）の `box` に書く。置き場所の推奨はリポジトリ直下の `prototypes/<spike-id>/`（台本ディレクトリには置かない。試作を作る作業エージェントは台本ディレクトリに書けないため）。
- 期限を過ぎても結果がないのは形式エラーではない。`daihon status` が「期限切れ」と表示し、Kantoku が Sakka（とユーザー）に「続行・別方式・範囲を縮める」の判断を求める。

## 17. `triage.md`（発見の仕分け）

Kantoku が `state/findings/` に置いた発見（18.5）を、Sakka がどう扱ったかの記録です。Sakka だけが書きます。ファイルがなければ「仕分けたものはない」とみなします。

```markdown
# 発見の仕分け

- `f-20261202-session-start-1` [applied] session-start: 一覧に作成日時を出す要件 r3 とチェック s1-c3 を足した
- `f-20261202-list-order-1` [declined]: 想定どおりの挙動。ペルソナの前提知識を直すほどではない
```

行の正規表現:

```text
^- `([a-z0-9]+(?:-[a-z0-9]+)*)` \[(applied|declined)\]((?: (?:spike:)?[a-z0-9]+(?:-[a-z0-9]+)*)*): (\S.*)$
```

- `applied`: 台本に反映した。反映先のシナリオ id か `spike:<id>` を 1 つ以上書く（ないとき、または存在しないときは形式エラー `V2-TRIAGE-REF`）。
- `declined`: 反映しない（見送りの行を足した場合を含む）。説明に理由を書く。
- `- ` で始まる行はすべて仕分けの行として読む（`V2-TRIAGE-ROW`）。それ以外の行（見出し・空行・文）は自由記述。
- 同じ発見 id は 1 回だけ書く。
- **未仕分けの発見** = `state/findings/` にあって、ここにない id。Sakka は対話の始めにこれを見せる。
- ここにある id の発見ファイルがなければ警告（`V2-TRIAGE-UNKNOWN`）。

## 18. `state/`（状態）

### 18.1 共通の約束

- JSON（RFC 8259）、UTF-8、LF、インデントは半角空白 2 つ、末尾に改行 1 つ。
- 最上位に `"daihon": 2` が必須。
- id をキーにするオブジェクト（`checks`・`personas`・`criteria`）は、キーの辞書順（バイト列の順）に書く。配列は古い順。
- 定義していないキーは消さずに保持する。
- 書くときは同じディレクトリの一時ファイルに書いてから、名前を変えて置き換える（途中で読まれても壊れないように）。
- `state/` は git で管理することを勧める（進捗の履歴が残り、マシン間で共有できる）。作業エージェントのブランチは `state/` を変えないので、作業ブランチの merge と衝突しない。
- 状態ファイルがないことは「何も検証していない」ことを表す。
- 鍵・トークン・実在のホスト名や IP・個人の情報を書かない（ログの抜粋を含む）。

**記録**（チェックの結果と土台確認に共通の形）:

| キー | 必須 | 値 | 説明 |
| :--- | :---: | :--- | :--- |
| `state` | 必須 | `passed` \| `failed` \| `pending` | `pending` は「検証待ちに戻した」（統合のあとなど） |
| `by` | 必須 | 下の表 | 何を根拠に付けたか |
| `actor` | 条件 | 文字列 | 具体的な道具やモデルの名前（`codex`・`claude`・`jev` など）。人は `owner`。実在の人名を書かない |
| `at` | 必須 | RFC 3339 | 記録した日時 |
| `def_hash` | 必須 | `sha256:…` | 記録した時点のチェック定義のハッシュ（11.7） |
| `evidence` | 条件 | オブジェクト | 根拠（下の表） |

`by` の値:

| `by` | 意味 | 書く人 | 必須の根拠 |
| :--- | :--- | :--- | :--- |
| `script` | 再実行用スクリプト（18.6）の結果 | Kantoku | `evidence.script`・`evidence.exit_code` |
| `judge` | 判定モデル（Jev やローカルの判定モデル） | Kantoku | `actor`。`passed`・`failed` のときは `evidence.probability` |
| `model` | 強いモデルが手順を実際に踏んだ結果 | Kantoku | `actor`・`evidence.summary` |
| `yakusha` | ペルソナ役の通し稽古 | Kantoku | `evidence.rehearsal` |
| `human` | 人が実機で確認した | `daihon check`（人） | なし（`actor` は `owner` を勧める） |
| `legacy` | v1 から読み込んだ | daihon-core（v1 の読み込み）・`daihon migrate` | `evidence.source` |

- `state` が `failed` の記録は `evidence.summary` が必須。
- `[manual]` のチェックを `passed` にできるのは `human` と `legacy` だけ（`V2-STATE-MANUAL-PASS`）。`failed`・`pending` は誰でも付けられる。
- 実装したエージェント自身の結果は記録しない（`by` に当てはまる値がない）。
- 「通った」に上げる条件（判定モデルは確率が高いときだけ、など）は Kantoku の方針で、形式では縛らない。形式は根拠を残す。

`evidence` のキー（すべて任意。上の表と `failed` の規則で必須になるものを除く）:

| キー | 値 | 説明 |
| :--- | :--- | :--- |
| `summary` | 文字列 | 1 行の所見。失敗の理由（v1 の `reason` に当たる） |
| `script` | パス | 実行したスクリプト |
| `exit_code` | 整数 | スクリプトの終了コード |
| `log` | 文字列 | ログの抜粋（目安 2000 文字以内） |
| `log_path` | パス | ログの全文の場所（実行時ディレクトリなど git に入れない場所でもよい） |
| `probability` | 0 以上 1 以下の数 | 判定モデルの確率 |
| `rehearsal` | 通し稽古 id | `by: yakusha` の根拠 |
| `env` | `virtual` \| `real` | 仮想で確かめたか、実機か。省略時は `human` なら `real`、それ以外は `virtual` |
| `device` | 文字列 | 実機の説明（例: 「内蔵キーボード」）。実在のホスト名は書かない |
| `target` | パスまたは `product` | 何で確かめたか（土台確認で必須。先行調査の箱のパス、または製品そのもの） |
| `source` | パス | `legacy` の元の v1 ファイル |

### 18.2 `state/scenarios/<scenario-id>.json`

```json
{
  "daihon": 2,
  "scenario": "session-start",
  "checks": {
    "s1-c1": {
      "result": {
        "state": "passed",
        "by": "script",
        "at": "2026-12-02T01:10:00+09:00",
        "def_hash": "sha256:…",
        "evidence": {
          "script": "daihon/state/scripts/session-start/s1-c1.sh",
          "exit_code": 0,
          "log": "initialized session: demo"
        }
      },
      "history": [
        {
          "state": "passed",
          "by": "model",
          "actor": "claude",
          "at": "2026-12-01T22:00:00+09:00",
          "def_hash": "sha256:…",
          "evidence": { "summary": "手順どおり実行し、出力が期待と一致した" }
        }
      ]
    }
  },
  "rehearsals": [],
  "virtual_gaps": [],
  "notified": {}
}
```

| キー | 必須 | 値 | 説明 |
| :--- | :---: | :--- | :--- |
| `daihon` | 必須 | `2` | |
| `scenario` | 必須 | シナリオ id | ファイル名と同じ |
| `checks` | 任意 | チェック id → チェックの状態 | |
| `rehearsals` | 任意 | 配列 | 通し稽古の記録（古い順） |
| `virtual_gaps` | 任意 | 配列 | 仮想テストの穴（古い順） |
| `notified` | 任意 | イベント名 → RFC 3339 | 通知の重複を防ぐ（v1 の `notified_pass_at`）。イベント名は Kantoku が決める（`ready_for_manual`・`passed` など） |

チェックの状態（`result` と `foundation` のどちらかは必須）:

| キー | 値 | 説明 |
| :--- | :--- | :--- |
| `result` | 記録 | 今の結果 |
| `foundation` | 記録 | 土台確認（`[foundation]` のチェックだけ）。`by` は `human`、`state` は `passed` か `failed`、`evidence.target` が必須。チェックの導出（19.1〜19.3）には使わない |
| `history` | 記録の配列 | 以前の `result`（古い順）。件数の上限は実装が決めてよい（目安 20） |

通し稽古の記録（Yakusha モードの Kantoku が書く）:

| キー | 必須 | 説明 |
| :--- | :---: | :--- |
| `id` | 必須 | シナリオの中で一意（例: `rh-20261202-1`） |
| `at` | 必須 | |
| `persona` | 必須 | 演じたペルソナ（一覧の行のペルソナのどれか） |
| `actor` | 任意 | ペルソナ役を務めたモデル |
| `persona_hash` | 必須 | そのときのペルソナのハッシュ（11.7） |
| `purpose_hash` | 必須 | そのときのシナリオの目的のハッシュ（11.7） |
| `outcome` | 必須 | `reached`（目的に辿り着けた）\| `not_reached`（辿り着けなかった）\| `aborted`（環境の問題などで中断） |
| `summary` | 必須 | 1〜数行の要約 |
| `findings` | 任意 | 置いた発見の id の配列 |
| `transcript` | 任意 | やりとりの記録の場所（パス） |

仮想テストの穴（仮想で通ったのに実機で落ちた記録。直したあとも消さない）:

| キー | 必須 | 説明 |
| :--- | :---: | :--- |
| `at` | 必須 | 気づいた日時 |
| `virtual` | 必須 | `{ "check", "by", "at" }`。仮想で通ったときの記録 |
| `real` | 必須 | `{ "check", "by", "at", "summary" }`。実機で落ちたときの記録 |
| `finding` | 任意 | Sakka に渡した発見の id |

`virtual.check` と `real.check` は同じチェックでも、組になった別のチェック（仮想の `[auto]` と実機の `[manual]`）でもよい。

### 18.3 `state/spikes/<spike-id>.json`

```json
{
  "daihon": 2,
  "spike": "notify-permission",
  "result": "conditional",
  "by": "model",
  "actor": "claude",
  "at": "2026-12-01T15:00:00+09:00",
  "def_hash": "sha256:…",
  "conditions": "端末アプリごとに 1 回ずつ通知の許可が要る",
  "criteria": { "p1": "met", "p2": "met", "p3": "met" },
  "evidence": { "summary": "2 つの端末アプリで試し、どちらも許可のあとは 10 回とも表示された" },
  "box": "prototypes/notify-permission/"
}
```

| キー | 必須 | 値 | 説明 |
| :--- | :---: | :--- | :--- |
| `daihon` | 必須 | `2` | |
| `spike` | 必須 | 先行調査 id | ファイル名と同じ |
| `result` | 必須 | `go`（可）\| `conditional`（条件つき可）\| `no_go`（不可） | |
| `by` | 必須 | `script` \| `judge` \| `model` \| `human` | |
| `actor` | 条件 | | `by` が `judge`・`model` のとき必須 |
| `at` | 必須 | RFC 3339 | |
| `def_hash` | 必須 | | そのときの先行調査の定義のハッシュ（11.7） |
| `conditions` | 条件 | 文字列 | `conditional` のとき必須。どんな条件なら可か |
| `criteria` | 任意 | 合格条件 id → `met` \| `unmet` \| `untested` | |
| `evidence` | 必須 | オブジェクト | 18.1 の `evidence`。`summary` は必須 |
| `box` | 任意 | パスまたは URL | 再現できる箱の場所。`go`・`conditional` では書くことを勧める |
| `history` | 任意 | 配列 | 以前の結果（`history` を除く同じ形。古い順） |

- `go` なのに `unmet` の合格条件がある、`conditional` なのに `conditions` がない、`criteria` に定義にない id がある（定義ハッシュが一致するとき）は形式エラー（`V2-STATE-SPIKE`）。
- `no_go` なのに `unmet` が 1 つもなければ警告（`V2-STATE-SPIKE-NOUNMET`）人が記録するときは `daihon check spike <spike-id> --no-go --reason <根拠> --unmet p1,p3` のように、満たせなかった合格条件を渡す（10.1）。
- `no_go`・`conditional` が出たら、Kantoku は発見（`kind: spike-result`）を置く。Sakka がユーザーと「代替案でいくか、その機能を作らないか」を相談し、決めたことを台本に書く。

### 18.4 `state/approvals.json`

```json
{
  "daihon": 2,
  "personas": {
    "solo-dev": { "hash": "sha256:…", "at": "2026-12-01T21:00:00+09:00", "by": "owner" }
  }
}
```

- 書くのは人だけ（`daihon approve persona <id>`、または Kantoku の画面でオーナーが承認した操作）。
- `hash` は承認したときのペルソナのハッシュ（11.7）、`at` は日時、`by` は承認した人（`owner`。人名を書かない）。
- 承認済み ⇔ 記録があり、`hash` が今のペルソナのハッシュと一致する。違えば「承認後に変更あり」で、未承認として扱う。
- ほかの種類の承認を足すときは、`personas` と並ぶキーを足す。

### 18.5 `state/findings/<finding-id>.json`（Sakka への発見）

Kantoku（Yakusha モードを含む）から Sakka への申し送りです。Yakusha は台本に書き込まないので、通し稽古で見つけたことはここに置きます。

```json
{
  "daihon": 2,
  "id": "f-20261202-session-start-1",
  "at": "2026-12-02T04:20:00+09:00",
  "from": "yakusha",
  "kind": "friction",
  "scenario": "session-start",
  "persona": "solo-dev",
  "rehearsal": "rh-20261202-1",
  "summary": "セッションが 3 つ以上あると、一覧のどれが新しいか分からない",
  "detail": "直前に作ったセッションに戻ろうとしたが、一覧は名前順で日時がなく、作った順を思い出せなかった。",
  "suggestion": "一覧に作成日時を出すか、新しい順に並べる"
}
```

| キー | 必須 | 説明 |
| :--- | :---: | :--- |
| `daihon` | 必須 | `2` |
| `id` | 必須 | ファイル名と同じ。推奨: `f-<YYYYMMDD>-<シナリオか先行調査の id>-<連番>` |
| `at` | 必須 | |
| `from` | 必須 | `yakusha` \| `watcher`（見張り役）\| `spike`（先行調査）\| `human`（オーナーが Kantoku に伝えたこと） |
| `kind` | 必須 | 下の表 |
| `summary` | 必須 | 1 行 |
| `detail` | 任意 | |
| `suggestion` | 任意 | 直し方の案 |
| `scenario`・`check`・`spike`・`persona`・`rehearsal` | 任意 | 関係する id |

| `kind` | 意味 |
| :--- | :--- |
| `unreachable` | 手順を知らないと辿り着けない（Yakusha） |
| `disconnected` | シナリオの間がつながっていない（Yakusha） |
| `unneeded` | ペルソナには要らない機能（Yakusha） |
| `friction` | 分かりにくい・遅い・不満（Yakusha、人） |
| `steps-outdated` | 手順や期待が実装と合わない（見張り役） |
| `virtual-gap` | 仮想で通ったのに実機で落ちた |
| `spike-result` | 先行調査が不可・条件つき可だった |
| `stuck` | 予想しなかった詰まりが解けない |
| `other` | その他 |

- `x-` で始まる独自の `kind` は書ける。それ以外の未知の値は形式エラー（`V2-STATE-FINDING`）。
- 書くのは Kantoku だけ。一度置いた発見は書き換えない（訂正は新しい発見として置く）。消さない。
- Sakka が扱ったら `triage.md` に書く（17 章）。

### 18.6 `state/scripts/<scenario-id>/<check-id>.sh`（再実行用スクリプト）

初回の検証で Kantoku の強いモデルが手順をスクリプトにし、2 回目以降は Kantoku がモデルなしで再実行します。

```bash
#!/usr/bin/env bash
# daihon-check: session-start/s1-c1
# def-hash: sha256:…
set -euo pipefail
```

- 先頭 10 行以内に `# daihon-check: <scenario-id>/<check-id>` と `# def-hash: <ハッシュ>` の行が必須。
- `def-hash` が今のチェック定義のハッシュと違うスクリプトは古い。再実行に使わず、作り直す（警告 `V2-STATE-SCRIPT`）。
- カレントディレクトリをリポジトリのルートにして実行する。
- 終了コード: `0` = 通った、`77` = この環境では実行できない、それ以外 = 落ちた。`77` のときは状態を変えず、既定では強いモデルにもまわさない（使用量を抑えるため。まわすかどうかは Kantoku の設定で決める）。
- 落ちる前（`77` を含む）に、理由を標準エラーに 1 行出すことを勧める（例: `echo "skip: 実機のキーボードが要る" >&2; exit 77`）。
- 一時ディレクトリを使って後片づけをし、リポジトリを汚さない。台本ディレクトリには書かない。
- 実行権限を付ける。公開リポジトリに置くので、鍵・トークン・実在のホスト名・個人の情報を書かない（要るものは環境変数で受け取る）。

## 19. 状態の導出

v2 の中身には状態を書きません。表示や判断に使う状態は、中身と `state/` から毎回導出します。

### 19.1 チェック

有効な状態は次の順に決める。

1. `result` がない → `pending`（未検証）
2. `result.def_hash` が今の定義ハッシュと違う → `stale`（定義が変わった。検証待ち）
3. それ以外 → `result.state`（`passed`・`failed`・`pending`）

ステップとシナリオの導出では、`stale` を `pending`（v1 の `[ ]`）と同じに扱う。

`[foundation]` のチェックは、`foundation` が `passed` で、その `def_hash` が今の定義ハッシュと一致すれば「土台確認済み」、それ以外は「土台確認待ち」。

### 19.2 ステップ（v1 の 5 章と同じ）

チェックの有効な状態から、上から順に当てはめる。

1. `failed` を含む → `failed`（`failed_check` は文書の順で最初の `failed`）
2. すべて `passed` → `passed`
3. `auto` を 1 つ以上含み、`auto` がすべて `passed` で、`pending` の `manual` が 1 つ以上 → `ready_for_manual`
4. `passed` を 1 つ以上含む → `in_progress`
5. それ以外 → `pending`

補正: シナリオ全体で `failed` のステップがなく、`auto` のチェックが 1 つ以上あってすべて `passed` なら、`auto` を含まず `pending` の `manual` があるステップを `ready_for_manual` にする。

### 19.3 シナリオ

- 見送りの行 → `declined`（以下は導出しない）
- 詳細ファイルがない → `undetailed`
- それ以外は、上から順に当てはめる。
  1. `failed` のステップがある → `failed`
  2. すべてのステップが `passed` → `passed`
  3. シナリオの `auto` がすべて `passed` で、`pending` の `manual` が 1 つ以上あり、かつ（`auto` が 1 つ以上ある、または `ready_for_manual` のステップがある）→ `ready_for_manual`
  4. `passed` のチェックを含むステップ、または `in_progress`・`ready_for_manual` のステップがある → `in_progress`
  5. それ以外 → `pending`

19.2・19.3 は v1 の実装（`Step::derived_status`・`Scenario::recompute_statuses`・`Scenario::derived_status`）と同じ規則です。v1 と v2 で同じ関数を使います。

状態とは別に、次の情報もあわせて出す。

| 欄 | 内容 |
| :--- | :--- |
| `stale_checks` | `stale` のチェック id |
| `foundation_pending` | 土台確認待ちのチェック id |
| `blocked_by` | 満たされていない依存（19.5） |
| `risk` | 一覧のリスクフラグ |
| `rehearsal` | 最新の通し稽古の `outcome` と、古くなっていないか（19.7） |
| `virtual_gaps` | 仮想テストの穴の件数 |

表示名:

| 値 | 表示 |
| :--- | :--- |
| `pending` | 未検証 |
| `in_progress` | 作業中 |
| `ready_for_manual` | 人の確認待ち |
| `passed` | 通った |
| `failed` | 止まっている |
| `undetailed` | 詳細なし |
| `declined` | 見送り |
| `stale`（チェック） | 検証待ち（定義が変わった） |

Kantoku の「検証待ち」は、`stale` のチェックと、`result.state` が `pending`（戻された）のチェックに当たります。

### 19.4 先行調査

- 結果がない、または `def_hash` が今の定義ハッシュと違う → `open`（未決）
- それ以外 → `result`（`go`・`conditional`・`no_go`）
- `open` で期限を過ぎていれば、あわせて `overdue`

### 19.5 依存の判定

- `<scenario-id>`: そのシナリオが `passed` か `ready_for_manual` なら満たす（v1 のト書きが解禁される条件と同じ）。
- `spike:<id>`: その先行調査が `go` か `conditional` なら満たす。`no_go` は満たさない（Sakka が台本を直すまで止まる）。
- 1 つでも満たさなければ、そのシナリオは `blocked_by` を持つ。Kantoku は着手しない。
- 依存は着手の条件。着手したあとで依存先が戻った（チェックが足された、定義が変わったなど）ときも `blocked_by` は出すが、進めている作業を止めるかは Kantoku が決める。

### 19.6 ペルソナの承認

`approved`（承認済み）・`unapproved`（未承認）・`changed`（承認後に変更あり。未承認として扱う）。Kantoku は承認されていないペルソナで通し稽古をしない（Kantoku の方針）。

### 19.7 通し稽古

最新の通し稽古の `persona_hash` か `purpose_hash` が今のハッシュと違えば「古い」とする。

## 20. 形式チェックの規則

`daihon validate` は v2 の台本ディレクトリ全体（中身と `state/`）を検証します。エラーが 1 つでもあれば終了コード 1、警告だけなら 0 です。指摘には規則のコードを含めます。重さ（エラー／警告）は daihon-core の 1 か所の表で持ちます（仮決めを覆しやすくするため）。状態が古い（`stale`）ことは指摘ではありません。

| コード | 重さ | 内容 |
| :--- | :---: | :--- |
| `V1-FORMAT` | エラー | v1 の形式エラー（1〜6 章。v1 のプロジェクトだけ） |
| `V1-LENIENT` | 警告 | v1 を寛容に読んだ（7.1。v1 のプロジェクトだけ） |
| `V2-LAYOUT-VERSION` | エラー | `spec.md` の `daihon` がない、または 2 でない |
| `V2-LAYOUT-MISSING` | エラー | `scenarios.md` がない |
| `V2-LAYOUT-V1-LEFTOVER` | 警告 | v2 なのに v1 の `scenarios_dir` に `.md` が残っている |
| `V2-LAYOUT-UNKNOWN` | 警告 | 台本ディレクトリ・`personas/`・`scenarios/`・`spikes/`・`state/` に、この仕様にないファイルがある（`README.md` を除く） |
| `V2-SPEC-FM` | エラー | `project` がない・kebab-case でない、`title` が文字列でない |
| `V2-SPEC-PURPOSE` | エラー | `## 目的` がない・空 |
| `V2-PERSONA-FM` | エラー | `id` がない・ファイル名と違う・kebab-case でない、`name` がない |
| `V2-PERSONA-SECTION` | エラー | `## 人物像`・`## 目的`・`## 前提知識` がない・空 |
| `V2-PERSONA-UNUSED` | 警告 | どの稼働中のシナリオからも参照されない |
| `V2-LIST-SYNTAX` | エラー | 許されない見出し・行・front matter |
| `V2-LIST-ROW` | エラー | 行の文法に合わない |
| `V2-LIST-SUBLINE` | エラー | 補助行のキーが未知・重複・置けない区画にある、値が空 |
| `V2-LIST-DUP-ID` | エラー | シナリオの id が重複している、または先行調査の id と重なる |
| `V2-LIST-PERSONA` | エラー | 稼働中の行にペルソナがない、ペルソナが存在しない、同じペルソナが 2 回ある |
| `V2-LIST-REASON` | エラー | 見送りの行に `reason:` がない |
| `V2-LIST-RISK` | エラー | 未知のリスクフラグ（`x-` を除く） |
| `V2-LIST-AFTER` | エラー | 依存先がない、自分自身、循環 |
| `V2-LIST-AFTER-DECLINED` | 警告 | 見送ったシナリオに依存している |
| `V2-LIST-RISK-NOSPIKE` | 警告 | リスクフラグがあるのに先行調査への依存がない |
| `V2-LIST-LONG` | 警告 | 説明が 80 文字を超える |
| `V2-LIST-EMPTY` | 警告 | 稼働中のシナリオが 1 つもない |
| `V2-DETAIL-ORPHAN` | エラー | 一覧にない id の詳細ファイル |
| `V2-DETAIL-FM` | エラー | `id` がない・ファイル名と違う、書いてはいけないキーがある |
| `V2-DETAIL-SECTION` | エラー | `## 概要` がない・空、`## ステップ` がない、見出しの順が違う・重複 |
| `V2-DETAIL-REQ` | エラー | 要件の行の文法、要件がない `## 要件` |
| `V2-DETAIL-STEP` | エラー | ステップの見出し・連番、チェックのないステップ、状態のメタデータ行、`reason:` |
| `V2-DETAIL-OVERVIEW-CODE` | 警告 | `## 概要` にインラインコードがある（操作手順を書いていないかの目安） |
| `V2-CHECK-SYNTAX` | エラー | チェック行の文法、状態記号、対になっていない `` ` `` |
| `V2-CHECK-DUP-ID` | エラー | シナリオの中でチェック・要件の id が重複している |
| `V2-CHECK-ARROW` | エラー | 操作と期待の区切りが 1 つでない、どちらかが空 |
| `V2-CHECK-MODE` | エラー | 未知・重複した理由、`[auto:…]`、`[auto]` に `[foundation]` |
| `V2-CHECK-COVERS` | エラー | `covers:` が存在しない要件を指す、補助行のキーが未知 |
| `V2-CHECK-MANUAL-REASON` | 警告 | 理由のない `[manual]` |
| `V2-CHECK-TESTONLY` | 警告 | テストがあることだけを確かめる文 |
| `V2-REQ-UNCOVERED` | 警告 | どのチェックにも覆われない要件 |
| `V2-RISK-IMPLIED` | 警告 | 詳細の内容から当然立つはずのリスクフラグがない |
| `V2-SPIKE-FM` | エラー | `id` がない・ファイル名と違う、`deadline` がない・日付でない、`risk` の値が未知 |
| `V2-SPIKE-SECTION` | エラー | `## 問い` がない・1 行でない、`## 合格条件` がない・空・行の文法・id の重複 |
| `V2-SPIKE-QUESTION` | 警告 | 問いが疑問の形で終わっていない |
| `V2-SPIKE-UNUSED` | 警告 | どの稼働中のシナリオからも依存されない |
| `V2-TRIAGE-ROW` | エラー | 仕分けの行の文法、同じ発見 id の重複 |
| `V2-TRIAGE-REF` | エラー | `applied` に反映先がない、反映先が存在しない |
| `V2-TRIAGE-UNKNOWN` | 警告 | 発見ファイルのない id を仕分けている |
| `V2-STATE-JSON` | エラー | JSON として読めない、`daihon` が 2 でない、必須のキーがない、型が違う、id がファイル名と違う |
| `V2-STATE-RECORD` | エラー | `state`・`by` の値が未知、`by` ごとの必須の根拠がない、`failed` に `summary` がない、日時の形 |
| `V2-STATE-MANUAL-PASS` | エラー | `[manual]` のチェックを `human`・`legacy` 以外が `passed` にしている |
| `V2-STATE-FOUNDATION` | エラー | `[foundation]` でないチェックに `foundation`、`foundation` の `by` が `human` でない、`target` がない |
| `V2-STATE-SPIKE` | エラー | 18.3 の規則（`go` なのに `unmet`、`conditional` なのに `conditions` がない、など） |
| `V2-STATE-SPIKE-NOUNMET` | 警告 | `no_go` なのに `unmet` の合格条件がない |
| `V2-STATE-APPROVAL` | エラー | `approvals.json` の形が違う |
| `V2-STATE-FINDING` | エラー | 発見の形が違う、未知の `from`・`kind` |
| `V2-STATE-ORPHAN` | 警告 | 中身にないシナリオ・チェック・先行調査・ペルソナの状態がある（消した・付け替えた id） |
| `V2-STATE-SCRIPT` | 警告 | `evidence.script` のファイルがない、スクリプトの見出し行がない、`def-hash` が古い |
| `V2-CONTENT-TODO` | 警告 | 中身に `TODO(sakka)` が残っている（移行の仮置きなど） |

## 21. 一覧レベルの差分

2 つの時点（git のコミットなど）の台本を比べ、オーナーと Sakka が「今回足した・変えたシナリオ」を短く見られるようにします。比べる単位は id です。形式がこれを機械的に出せるのは、id で対応づけ、1 行 1 シナリオで、チェックに定義ハッシュがあるからです。

| 種類 | 条件 |
| :--- | :--- |
| `added` | 新しい時点の一覧にだけある |
| `removed` | 古い時点の一覧にだけある（見送りを通さずに消した。原則しない） |
| `declined` | `## シナリオ` から `## 見送り` に移った |
| `revived` | `## 見送り` から `## シナリオ` に戻った |
| `changed` | 説明・優先度・ペルソナ・`risk`・`after`・`tags` のどれかが変わった（変わった欄を並べる） |
| `detailed` | 詳細ファイルができた |
| `steps_changed` | チェックが増えた・消えた・定義ハッシュが変わった（id を並べる） |

- 見送り・復活（`declined`・`revived`）のときは、同じ行の欄の変化を `changed` として別に出さない。
- 変わったものが 1 つもなければ「変更なし」と出す（終了コード 0）。
| `persona_added`・`persona_changed` | ペルソナのファイルが増えた・ハッシュが変わった |
| `spike_added`・`spike_changed` | 先行調査のファイルが増えた・定義ハッシュが変わった |

出力の例:

```text
+ hotkey-resume [P2] @solo-dev: キーボードショートカット 1 つで、直前のセッションの状態を呼び出す
~ session-start: チェック追加 s1-c3
~ session-handoff: チェック変更 s1-c1
- cloud-sync → 見送り: アカウントの登録と外部サービスへの送信が要る
```

## 22. v1 との互換と移行

### 22.1 v1 をそのまま読む

v1 のプロジェクトは v1 のまま読み書きします（1〜7 章）。daihon-core は v1 のファイルを v2 と同じモデルに読み込みます。

| v1 | v2 のモデル |
| :--- | :--- |
| ファイル 1 本 | 一覧の行 1 つ ＋ 詳細 ＋ 状態 |
| `title` | 行の説明 |
| `priority`・`tags` | 同じ |
| （ペルソナ） | なし（v1 にはペルソナ必須の規則を当てはめない） |
| `kind: togaki` ＋ `parent` | 依存 `after: <parent>`（表示のため `parent`・`attach_step` も持っておく） |
| `hosts` | 詳細の `hosts` |
| `[auto]`・`[manual]` | 検証区分（`manual` の理由は空） |
| チェックの説明 | 区切り（15.6）があれば操作と期待に分ける。なければ操作は空、期待が全文 |
| `[x]`・`[!]` | `result`（`by: legacy`、`actor` は `last_checked_by`、`at` は `last_checked_at`、`evidence.source` はファイルのパス、`evidence.summary` は `reason`） |
| `[ ]` | `result` なし |
| `notified_pass_at` | `notified.pass` |

- 読み込んだ `legacy` の記録の `def_hash` は、その場の定義から計算する（v1 は中身と状態が同じファイルなので、古くならない）。`last_checked_at` が `null` のときに限り、`at` を持たない記録を許す。
- v1 の検証規則は 1〜7 章のまま。v2 の規則（区切り、ペルソナ、リスクなど）は v1 に当てはめない。

### 22.2 v1 に書き戻す

v1 のプロジェクトでは、状態の記録は 6 章どおり本文に最小差分で書き戻します。v1 で持てない情報は落ちます。

- `last_checked_by`: `human` は v1 の慣習どおり `manual`。それ以外は `actor` があれば `actor`、なければ `by`。
- `reason`: `evidence.summary` を 1 行で入れる。
- 履歴・確率・スクリプトのパス・通し稽古・仮想テストの穴は残らない。

### 22.3 v1 から v2 への移行

人が明示的に実行したときだけ行います（`daihon migrate`）。

1. `<script_dir>/spec.md` を作る。`daihon: 2`、`project` はルートのディレクトリ名を kebab-case にしたもの、`## 目的` は `TODO(sakka): 目的を書く`。
2. 仮のペルソナ `personas/owner.md`（`name: オーナー（移行時の仮ペルソナ）`、各見出しに `TODO(sakka)`）を作る。承認はしない。
3. v1 のファイルを優先度・ファイル名の順に `scenarios.md` の `## シナリオ` に並べる。``- `<id>` [<priority>] @owner: <title>``。`tags` は `tags:` に、ト書きは `after: <parent>` にして `tags` に `togaki` を足す。`attach_step` は捨てる（表示位置の情報だったため）。
4. 詳細 `scenarios/<id>.md` を作る。front matter は `id`・`hosts` と、15.2 で禁止していない未定義のキー。`## 概要` とほかの自由記述の見出しはそのまま写す。ステップは見出しを残してメタデータ行を除き、チェック行は状態記号と `reason` 行を除いて、検証区分と説明をそのまま写す。
5. `state/scenarios/<id>.json` を作る。`[x]`・`[!]` ごとに 22.1 の対応で `legacy` の記録を入れる。`last_checked_at` が `null` なら移行した日時を入れ、`evidence.summary` に「v1 から移行（検証日時は不明）」と書く。`def_hash` は移したあとの定義から計算する。
6. v1 のファイルは消さない（戻せるように）。v2 の台本を確かめたら人が消す。残っている間は `V2-LAYOUT-V1-LEFTOVER` の警告が出る。
7. 移した直後は、区切りのないチェックが `V2-CHECK-ARROW` のエラーになる。Sakka が「操作 → 期待」の形に書き直す。書き直すと定義ハッシュが変わり、そのチェックは検証待ち（`stale`）に戻る。v1 の `auto` には「テストで検証できる」形のものが多いので、これは意図した動き。

## 23. 見本（`examples/v2/`）

`examples/v2/` は、架空のプロダクト「試験台 CLI」（`examples/sample-project/` の sample-cli を広げたもの）の v2 の台本一式です。`examples/v2/` をリポジトリのルートとして読みます。

| ファイル | 見せていること |
| :--- | :--- |
| `.daihon.toml` | `script_dir` |
| `daihon/spec.md` | プロジェクトの仕様 |
| `daihon/personas/solo-dev.md` | ペルソナ（承認済み） |
| `daihon/personas/two-machine-dev.md` | ペルソナ（承認後に変わったので未承認） |
| `daihon/scenarios.md` | 行・グループ見出し・複数のペルソナ・`risk`・`after`（シナリオと先行調査）・`tags`・見送り（ペルソナのない見送りを含む） |
| `daihon/scenarios/session-start.md` | 要件と `covers`。発見を受けて足したチェック（未検証） |
| `daihon/scenarios/session-handoff.md` | `hosts`。定義を変えて検証待ちになったチェック、仮想テストの穴、`[manual:feel]` |
| `daihon/scenarios/done-notify.md` | `[manual:os-dialog] [foundation]`（土台確認済み）、`[manual:visual]`。人の確認待ち |
| `daihon/scenarios/hotkey-resume.md` | `[manual:physical-input] [foundation]`。状態ファイルなし（未検証、先行調査待ち） |
| （`session-archive`） | 詳細なし（`undetailed`） |
| `daihon/spikes/notify-permission.md` | 先行調査（結果は条件つき可） |
| `daihon/spikes/global-hotkey.md` | 先行調査（結果なし） |
| `daihon/triage.md` | 仕分け済みの発見 2 件 |
| `daihon/state/scenarios/*.json` | `script`・`judge`・`model`・`human` の記録、履歴、通し稽古、仮想テストの穴、通知の記録 |
| `daihon/state/spikes/notify-permission.json` | 先行調査の結果 |
| `daihon/state/approvals.json` | ペルソナの承認 |
| `daihon/state/findings/*.json` | 発見 3 件（うち 1 件は未仕分け） |
| `daihon/state/scripts/**` | 再実行用スクリプト（`session-handoff/s1-c1.sh` は定義が変わったので古い） |

見本の状態を導出すると次のとおりです。

| シナリオ | 状態 | ほかの情報 |
| :--- | :--- | :--- |
| `session-start` | `in_progress` | `s1-c3` が未検証。通し稽古は古い（概要を変えたため） |
| `session-handoff` | `failed` | `s1-c1` が `stale`。仮想テストの穴 1 件。`blocked_by: session-start`（着手したあとで依存先にチェックが足されたため。19.5） |
| `done-notify` | `ready_for_manual` | `s1-c1` は土台確認済み |
| `hotkey-resume` | `pending` | `blocked_by: spike:global-hotkey` |
| `session-archive` | `undetailed` | |
| `cloud-sync`・`session-share-link` | `declined` | |

見本を形式チェックした結果は、エラー 0 件、警告 2 件です。警告は規則の見本として意図して残しています。

- `V2-LIST-RISK-NOSPIKE`: `session-handoff` に `multi-machine` があるのに先行調査がない（実際に、実機の 2 台で仮想テストの穴が見つかった）。
- `V2-STATE-SCRIPT`: `state/scripts/session-handoff/s1-c1.sh` の `def-hash` が古い（`s1-c1` の定義を変えたため）。
