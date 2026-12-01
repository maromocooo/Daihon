use std::fs;

use daihon::model::validate_path;
use tempfile::TempDir;

#[test]
fn togaki_validator_rejects_missing_parent_self_parent_cycles_and_out_of_range_attach_step() {
    let dir = TempDir::new().unwrap();

    // Missing parent scenario in directory -> cross-file error.
    fs::write(
        dir.path().join("01-orphan.md"),
        r#"---
id: orphan-togaki
title: 親なしト書き
kind: togaki
parent: nonexistent-parent
priority: P1
status: pending
---

## 概要
親が存在しない。

## ステップ

### Step 1: チェック
- status: pending

- [ ] [auto] s1-c1: 条件を満たす
"#,
    )
    .unwrap();
    let report = validate_path(dir.path());
    assert!(!report.is_ok());
    assert!(report.cross_file_issues[0].message.contains("nonexistent-parent"));

    // Valid parent + attach_step exceeding parent step count -> cross-file error.
    let dir2 = TempDir::new().unwrap();
    fs::write(
        dir2.path().join("01-parent.md"),
        r#"---
id: seguito-ubuntu-blender
title: MacBook Air で seguito を開き Ubuntu の Blender で編集作業が行える
priority: P0
status: passed
hosts:
  - ubuntu-4090
---

## 概要
大きな本筋シナリオ。

## ステップ

### Step 1: Blender を起動して編集できる
- status: passed

- [x] [auto] s1-c1: Ubuntu 側 Blender セッションが起動して応答する
"#,
    )
    .unwrap();
    fs::write(
        dir2.path().join("02-bad-attach.md"),
        r#"---
id: bad-attach
title: ステップ番号超過
kind: togaki
parent: seguito-ubuntu-blender
attach_step: 5
priority: P1
status: pending
---

## 概要
親は 1 ステップしかないのに attach_step: 5。

## ステップ

### Step 1: チェック
- status: pending

- [ ] [auto] s1-c1: 遅延 50ms 以内
"#,
    )
    .unwrap();
    let report2 = validate_path(dir2.path());
    assert!(!report2.is_ok());
    assert!(report2.cross_file_issues[0].message.contains("attach_step"));

    // Cycle detection (togaki A -> togaki B -> togaki A).
    let dir3 = TempDir::new().unwrap();
    fs::write(
        dir3.path().join("01-a.md"),
        r#"---
id: cycle-a
title: 循環 A
kind: togaki
parent: cycle-b
priority: P1
status: pending
---

## 概要
A

## ステップ

### Step 1: A
- status: pending

- [ ] [auto] s1-c1: ok
"#,
    )
    .unwrap();
    fs::write(
        dir3.path().join("02-b.md"),
        r#"---
id: cycle-b
title: 循環 B
kind: togaki
parent: cycle-a
priority: P1
status: pending
---

## 概要
B

## ステップ

### Step 1: B
- status: pending

- [ ] [auto] s1-c1: ok
"#,
    )
    .unwrap();
    let report3 = validate_path(dir3.path());
    assert!(!report3.is_ok());
    assert!(report3.cross_file_issues.iter().any(|i| i.message.contains("循環")));
}
