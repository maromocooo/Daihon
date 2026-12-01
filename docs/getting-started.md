# 導入・運用ガイド

Daihon は台本の形式と、仕様・シナリオ・実装の進み具合を管理します。台本を書くのは Sakka、見張り・修正ループ・通知は Kantoku です。このガイドは、その 3 つを組み合わせて使う手順を Daihon の側から説明します。

| やりたいこと | 使うもの |
| :--- | :--- |
| 台本を書く・直す | Sakka（`sakka write`・`sakka add "…"`） |
| 形式を確かめる・進み具合を見る | Daihon（`daihon validate`・`daihon status`・`daihon tui`） |
| 作業エージェントに次のシナリオを渡す | Daihon（`daihon context`） |
| 自動のチェックを走らせる・見張る・知らせる | Kantoku（`kantoku watch`・`kantoku daemon`・`kantoku notify`） |
| 人が実機で確かめた結果を記録する | Daihon（`daihon check`・`daihon tui`） |

## よくある疑問：台本は手で書く必要がありますか？

**いいえ。** 台本は量が多いので、Sakka が対話しながら書きます。オーナーが目を通すのは「ペルソナ定義＋シナリオ 1 行」までで、Sakka は毎回「今回足した・変えたシナリオ」を短く見せます（`sakka summary`、`daihon diff` でも見られます）。
台本が素の Markdown なのは、人が読んだり Git で差分を見たりしやすくするためです。

---

## 初回セットアップ（マシン全体で 1 回だけ）

```bash
cargo install --path .     # このリポジトリのルートで。~/.cargo/bin/daihon が入る
daihon --version
```

Sakka と Kantoku もそれぞれのリポジトリの手順で入れます。

---

## ケース A：新しいプロジェクトで v2 の台本から始める

### 1. 雛形を作る

```bash
cd /path/to/your-new-project
git init
daihon init --v2
```

できるもの:
- `.daihon.toml`（`script_dir = "daihon"` など、台本の置き場所だけ）
- `daihon/spec.md`・`daihon/scenarios.md`（雛形）
- `.gitignore` に `.daihon/`

### 2. 作業エージェントに決まりを入れる

```bash
daihon init-integration claude   # .claude/skills/daihon/ + /daihon-status + CLAUDE.md の常時ルール
daihon init-integration agy      # .agents/skills/daihon/ + AGENTS.md の常時ルール
daihon init-integration codex    # 同上
```

既存の `AGENTS.md`・`CLAUDE.md` は壊さず、`<!-- daihon:start -->` から `<!-- daihon:end -->` の間だけを書きます（`--no-rules` で省けます）。
常時ルールの中身は「着手前に `daihon status` と `daihon context` で現在地を確かめる」「単体パーツより最優先シナリオを通す」「台本には書き込まない（直したいときはユーザーに伝えて Sakka で）」「見張りは Kantoku」です。
エージェントのライフサイクルのフック（`SessionStart`・`Stop`）は入れません。

### 3. 台本を書く

```bash
sakka write                  # 対話で、仕様・ペルソナ・シナリオ一覧・着手が近いシナリオの手順を書く
daihon validate              # 形式チェック（エラー 0 になるまで Sakka に直してもらう）
daihon approve persona <id>  # ペルソナに目を通したら承認する
```

### 4. 日常の開発サイクル

1. 作業エージェントは `daihon status` で現在地を、`daihon context` で次のシナリオの手順とチェックを受け取って実装する。
2. Kantoku が見張る（`kantoku watch --root .`。定期的に見張るなら `--interval 15m`、常駐させるなら `kantoku daemon start`）。チェックの印は Kantoku が `daihon/state/` に付ける。
3. `daihon status`（または `daihon tui`）で、どのシナリオがどこまで通ったか、止まっているもの、人の確認待ち、何かを待っているものを見る。
4. 人の確認が要る項目（`[manual]`）を実機で確かめたら記録する:
   ```bash
   daihon check <scenario-id> <check-id> --pass --device "内蔵キーボード"
   daihon check <scenario-id> <check-id> --fail --reason "音が鳴らない" --gap <仮想で通ったチェック>
   daihon check spike <spike-id> --go --reason "手元で動いた"
   daihon check spike <spike-id> --no-go --reason "Wayland で受け取れない" --unmet p1,p2
   ```
   TUI（`daihon tui`）では、詳細側で `Space`/`x`（通過の切り替え）・`!`（失敗）・`u`（未検証に戻す）でも記録できます（`[manual]` のチェックだけ。記録は `by: human`）。
5. シナリオを足したい・直したいときは Sakka（`sakka add "…"` か `sakka write`）。

---

## ケース B：v1 の台本（`scenarios/*.md`）で回しているプロジェクト

v1 の台本は移さなくてもそのまま使えます。

```bash
daihon validate                                  # v1 の規則で検証（v2 の規則は当てはめない）
daihon status                                    # 本文の印のとおりに一覧を出す
daihon context                                   # 作業エージェント向けの短い現在地
daihon check <scenario-id> <check-id> --pass     # 本文の [ ] を [x] に書き戻す（state/ は作らない）
daihon tui                                       # 一覧・ツリー・優先度の変更・[manual] の記録
```

v2 に移すときは:

```bash
daihon migrate --dry-run     # 作るファイルと注意だけを見る
daihon migrate               # v2 の台本を作る（v1 のファイルは消さない）
daihon validate              # 確かめ、TODO(sakka) を Sakka に直してもらう
```

### 以前の daihon から上げるとき

以前の daihon が入れたものは、そのままでも失敗しません。

- git の `post-commit` にある `daihon watch --background --if-changed` は、案内を出して終了コード 0 で終わります（見張りはしません）。見張りを続けるなら Kantoku（`kantoku watch --root . --interval 15m` かデーモン）に切り替え、`post-commit` の `# >>> daihon post-commit >>>` から `# <<< daihon post-commit <<<` までの行は消して構いません。
- `.claude/settings.json`・`.agents/hooks.json` の `daihon hook-event …` は、何もせず終了コード 0 で終わります。不要なら消して構いません。
- `.claude/commands/daihon-register.md` などの古いスラッシュコマンドは、代わりのコマンドを案内するだけになります。`daihon init-integration claude` を入れ直すと新しいスキルと `/daihon-status` が入ります（古いファイルは消さないので、不要なら手で消します）。
- `.daihon.toml` の `[agents]`・`[watcher]`・`[drift]`・`[environment]`・`[loop_policy]`・`[notify]` は読み飛ばします。見張り役のエージェントやサンドボックス、複数マシンの設定、通知は Kantoku の設定に移してください。
- `daihon register`・`togaki`・`watch`・`fix`・`notify`・`hook` を人が打つと、代わりのコマンドを 1〜2 行で出して終了コード 2 で終わります。

---

## `.daihon.toml`

Daihon が読むのは台本の置き場所だけです。

```toml
script_dir = "daihon"       # v2 の台本ディレクトリ
scenarios_dir = "scenarios" # v1 の台本ディレクトリ
state_dir = ".daihon"       # v1 の作業ファイルの置き場所（.gitignore に入れる）
```
