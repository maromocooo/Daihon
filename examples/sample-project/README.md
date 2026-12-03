# 試験台プロジェクト（`examples/sample-project`）

ハーネスの **段階 4（見張り）** と **段階 5（足りない機能を作るループ）** を安全に検証するための最小 CLI プロジェクトです。
終盤の既存 OSS には触れず、この試験台で動作を確かめます。

- 対応シナリオ: [02-sample-project-workflow.md](../scenarios/02-sample-project-workflow.md)
- Daihon v2 の見本（[`examples/v2`](../v2/)）の試験台も兼ねる（`session-start`・`session-handoff`・`done-notify` の再実行用スクリプトがこの CLI を使う）
- 実装状況:
  - `init` / `list`（Step 1）: 実装済み
  - `handoff`（Step 2）: 既定では **意図的に未実装**（見張り役が Step 2 で停止する確認用）。`SAMPLE_CLI_FULL=1` を付けたときだけ使える
  - `status` / `resume`（Step 2〜3）: 実装済み
  - `watch <名前> -- <コマンド>`（v2 の `done-notify`）: 既定では **意図的に未実装**。`SAMPLE_CLI_FULL=1` を付けたときだけ使える。通知は `SAMPLE_CLI_NOTIFY=file` で `$SAMPLE_CLI_HOME/notifications.log` に 1 行足し、`denied` で「通知の許可がありません」を標準エラーに出す。外部や OS の通知には送らない
  - 作成日時の表示（v2 の `session-start` の `s1-c3`）と、同じ名前の作り直しを断る動き（`s2-c1`）は作っていない
