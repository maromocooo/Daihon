---
name: daihon
description: >-
  台本（仕様・シナリオ・チェック）の進み具合を daihon CLI で確かめ、
  次に着手するシナリオの手順とチェックを受け取る。台本には書き込まない。
---

# Daihon Workflow (`claude`)

Daihon は台本の形式と、仕様・シナリオ・実装の進み具合を管理します。作業エージェントは読むだけです。

## 使うコマンド
- 進み具合: `daihon status`（機械で読むなら `daihon status --json`。人が見るときは `daihon tui` を案内する）
- 次に着手するシナリオの手順とチェック: `daihon context`（`--scenario <id>` で指定）
- 形式チェック: `daihon validate`
- 前の時点からの台本の変化（v2）: `daihon diff --since <ref>`

## ほかの道具に任せること
- 台本を書く・直す（シナリオの追加、要件・手順の変更）: Sakka（`sakka write` / `sakka add "…"`）。ユーザーに頼む。
- 見張り・修正ループ・通知: Kantoku（`kantoku watch --root .` / `kantoku daemon` / `kantoku notify`）。
- 人が実機で確かめた結果の記録: 人が `daihon check <scenario-id> <check-id> --pass|--fail` を使う。エージェントは代わりに付けない。
