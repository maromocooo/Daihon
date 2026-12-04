//! `examples/v2`（仕様 23 章）を期待値にしたテスト: 形式チェック、ハッシュ、導出。

use std::path::PathBuf;

use chrono::NaiveDate;
use daihon_core::derive::StepStatus;
use daihon_core::{
    ApprovalStatus, CheckStatus, Dependency, Project, SpikeStatus, Status, Version, status_report_at, untriaged_findings,
};

fn examples_v2() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/v2")
}

fn project() -> Project {
    Project::open(examples_v2()).expect("examples/v2 を読める")
}

#[test]
fn examples_v2_has_zero_errors_and_the_two_intended_warnings() {
    let p = project();
    assert_eq!(p.version(), Version::V2);
    let codes: Vec<&str> = p.report.issues.iter().map(|i| i.code).collect();
    assert_eq!(p.report.errors(), 0, "{:#?}", p.report.issues);
    assert_eq!(codes, vec!["V2-LIST-RISK-NOSPIKE", "V2-STATE-SCRIPT"], "{:#?}", p.report.issues);
    let script_warning = p.report.issues.iter().find(|i| i.code == "V2-STATE-SCRIPT").unwrap();
    assert_eq!(script_warning.path.as_deref(), Some("daihon/state/scripts/session-handoff/s1-c1.sh"));
}

#[test]
fn definition_hashes_match_the_generated_state() {
    let p = project();
    let s = &p.script;
    // 23 章の生成に使ったハッシュの値（11.7 の手順の期待値）。
    let expect = [
        ("session-start", "s1-c1", "sha256:2de88d24ac55634f04f84c8434ca7f2c2c29e1c0d151ff421bf52cffde23f520"),
        ("session-start", "s1-c3", "sha256:33cef22eccae97bb4c02f1cdcc612e3e974fa41ed8c50c632f8697819fbab6eb"),
        ("session-handoff", "s1-c1", "sha256:e6ff8298b9ca6865f9cae9747441e040b8bbe276f65651f4da4819ab2f3420c9"),
        ("session-handoff", "s2-c2", "sha256:7dd8db42b1c74def5f5a5a066e4d3e7bfb5c6673fe544624b784d53870f7c528"),
        ("done-notify", "s1-c1", "sha256:a115eda2a5a3dfb8d7b67a8ec4f36e5276316f310abf5225ca3e7df5036e861f"),
        ("hotkey-resume", "s2-c2", "sha256:1738de337cbdd787029440950f3bdd9dfe164018ea0baea5333030d4e6cbe1f2"),
    ];
    for (sid, cid, hash) in expect {
        assert_eq!(s.scenario(sid).unwrap().check(cid).unwrap().def_hash, hash, "{sid}/{cid}");
    }
    assert_eq!(
        s.spike("notify-permission").unwrap().def_hash,
        "sha256:233167a909d582e6e68e7a293dfe76c7b5cee00f6cefc3cc9874d1dee3e65381"
    );
    // 古くなっていない記録は、今の定義ハッシュと一致する。
    for (sid, st) in &s.state.scenarios {
        let e = s.scenario(sid).unwrap();
        for (cid, ce) in &st.checks {
            if let Some(r) = &ce.result
                && !(sid == "session-handoff" && cid == "s1-c1")
            {
                assert_eq!(r.def_hash, e.check(cid).unwrap().def_hash, "{sid}/{cid}");
            }
        }
    }
    // ペルソナの承認: solo-dev は一致、two-machine-dev は承認後に変わった。
    assert_eq!(s.state.approvals.personas["solo-dev"].hash, s.persona("solo-dev").unwrap().hash);
    assert_ne!(s.state.approvals.personas["two-machine-dev"].hash, s.persona("two-machine-dev").unwrap().hash);
}

#[test]
fn derived_statuses_match_chapter_23() {
    let p = project();
    let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
    let r = status_report_at(&p.script, today);
    let st = |id: &str| r.scenario(id).unwrap();

    let ss = st("session-start");
    assert_eq!(ss.status, Status::InProgress);
    assert_eq!(ss.steps[0].status, StepStatus::InProgress);
    assert_eq!(ss.steps[0].checks[2].status, CheckStatus::Pending);
    assert!(ss.rehearsal.as_ref().unwrap().stale, "概要を変えたので通し稽古は古い");
    assert!(ss.blocked_by.is_empty());

    let sh = st("session-handoff");
    assert_eq!(sh.status, Status::Failed);
    assert_eq!(sh.stale_checks, vec!["s1-c1"]);
    assert_eq!(sh.steps[1].failed_check.as_deref(), Some("s2-c1"));
    assert_eq!(sh.virtual_gaps, 1);
    assert_eq!(sh.blocked_by, vec![Dependency::Scenario("session-start".into())]);

    let dn = st("done-notify");
    assert_eq!(dn.status, Status::ReadyForManual);
    assert!(dn.foundation_pending.is_empty(), "s1-c1 は土台確認済み");
    assert_eq!(dn.steps[0].checks[0].foundation_confirmed, Some(true));
    assert!(dn.rehearsal_due, "auto がすべて通り、通し稽古がまだない");

    let hk = st("hotkey-resume");
    assert_eq!(hk.status, Status::Pending);
    assert_eq!(hk.blocked_by, vec![Dependency::Spike("global-hotkey".into())]);
    assert_eq!(hk.foundation_pending, vec!["s2-c2"]);

    assert_eq!(st("session-archive").status, Status::Undetailed);
    assert_eq!(st("cloud-sync").status, Status::Declined);
    assert_eq!(st("session-share-link").status, Status::Declined);

    let spikes: Vec<(&str, SpikeStatus, bool)> = r.spikes.iter().map(|s| (s.id.as_str(), s.status, s.overdue)).collect();
    assert!(spikes.contains(&("notify-permission", SpikeStatus::Conditional, false)));
    assert!(spikes.contains(&("global-hotkey", SpikeStatus::Open, false)));
    let later = status_report_at(&p.script, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
    assert!(later.spikes.iter().any(|s| s.id == "global-hotkey" && s.overdue));

    let approvals: Vec<(&str, ApprovalStatus)> = r.personas.iter().map(|p| (p.id.as_str(), p.approval)).collect();
    assert_eq!(approvals, vec![("solo-dev", ApprovalStatus::Approved), ("two-machine-dev", ApprovalStatus::Changed)]);

    let open: Vec<&str> = untriaged_findings(&p.script).iter().map(|f| f.id.as_str()).collect();
    assert_eq!(open, vec!["f-20261202-session-handoff-1"]);
    assert_eq!(r.untriaged.len(), 1);
}

#[test]
fn nested_script_dir_is_supported() {
    let tmp = tempfile::tempdir().unwrap();
    let nested = tmp.path().join("docs/daihon");
    copy_dir(&examples_v2().join("daihon"), &nested);
    std::fs::write(tmp.path().join(".daihon.toml"), "script_dir = \"docs/daihon\"\n").unwrap();
    let p = Project::open(tmp.path()).unwrap();
    assert_eq!(p.script.dir, "docs/daihon");
    assert_eq!(p.report.errors(), 0, "{:#?}", p.report.issues);
    // スクリプトのパスは daihon/state/... と書かれているので、入れ子では見つからない警告になる（ルートからの相対パスのため）。
    assert!(p.report.issues.iter().all(|i| i.code.starts_with("V2-STATE-SCRIPT") || i.code == "V2-LIST-RISK-NOSPIKE"));
    // ディレクトリを直接指定しても、同じルートで読める。
    let q = Project::open_path(&nested).unwrap();
    assert_eq!(q.script.dir, "docs/daihon");
}

pub fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), &dest).unwrap();
        }
    }
}

/// シナリオの詳細の「あなた待ち」は、「あなたがやること」の、その要件の残りの人の確認のカードのうち
/// 一番上のものの id を指すリンクになる。`--out`（合言葉なし）でも `--serve`（合言葉あり）でも同じ。
#[test]
fn waiting_requirement_links_to_the_top_todo_card() {
    let p = project();
    for token in [None, Some("tok")] {
        let mut meta = daihon_core::PageMeta::new("HEAD", "2026-12-04 00:00:00");
        meta.token = token;
        let html = daihon_core::render_page(&p.script, daihon_core::Base::FirstVisit, &meta);
        let todo_at = html.find("<section class=\"todo\"").expect("あなたがやること");
        let todo_end = todo_at + html[todo_at..].find("</section>").unwrap();
        // 「あなたがやること」で一番上の done-notify の人の確認のカード
        let todo = &html[todo_at..todo_end];
        let card_id = todo
            .split("<div class=\"task\"")
            .skip(1)
            .find(|c| c.contains("k-manual") && c.contains("done-notify"))
            .and_then(|c| c.strip_prefix(" id=\""))
            .and_then(|c| c.split('"').next())
            .expect("done-notify の人の確認のカードに id がある")
            .to_string();
        assert_eq!(html.matches(&format!("id=\"{card_id}\"")).count(), 1);
        // done-notify の行の要件 r1 の「あなた待ち」がそのカードを指す
        let row_at = html.find("done-notify · ").expect("done-notify の行");
        let row = &html[row_at..row_at + html[row_at..].find("</details>\n</div>\n</details>").unwrap()];
        let req = &row[row.find("コマンドが終わったら、成否と一緒に通知が出る</span>").unwrap()..];
        let req = &req[..req.find("</summary>").unwrap()];
        assert!(req.contains(&format!("href=\"#{card_id}\"")), "{req}");
        // 「あなた待ち」のリンクはどれも、ページにある id を指す
        let links: Vec<&str> = html.split("<a class=\"st wait jump\" href=\"#").skip(1).map(|s| s.split('"').next().unwrap()).collect();
        assert!(!links.is_empty());
        for id in links {
            assert!(html.contains(&format!("id=\"{id}\"")), "行き先の無いリンク #{id}");
        }
    }
}

/// 一覧の行の「人の確認 n 件があなた待ち」は、「あなたがやること」の、そのシナリオのカードのうち一番上のものの
/// id を指すリンクになる。そのシナリオのカードが無い行はリンクにしない。`--out` でも `--serve` でも同じ。
#[test]
fn waiting_row_links_to_the_scenarios_top_todo_card() {
    let p = project();
    for token in [None, Some("tok")] {
        let mut meta = daihon_core::PageMeta::new("HEAD", "2026-12-04 00:00:00");
        meta.token = token;
        let html = daihon_core::render_page(&p.script, daihon_core::Base::FirstVisit, &meta);
        let todo_at = html.find("<section class=\"todo\"").expect("あなたがやること");
        let todo_end = todo_at + html[todo_at..].find("</section>").unwrap();
        let todo = &html[todo_at..todo_end];
        // 「あなたがやること」で一番上の done-notify のカード（確認の ID の欄が done-notify で始まるもの）
        let card_id = todo
            .split("<div class=\"task\"")
            .skip(1)
            .find(|c| c.contains("class=\"cid\">done-notify · "))
            .and_then(|c| c.strip_prefix(" id=\""))
            .and_then(|c| c.split('"').next())
            .expect("done-notify の一番上のカードに id がある")
            .to_string();
        // 一覧の done-notify の行の「人の確認 n 件があなた待ち」がそのカードを指す
        let row_at = html.find("<div class=\"sc-sub\"><span class=\"prio\">P1</span> done-notify · ").expect("done-notify の行");
        let sub = &html[row_at..row_at + html[row_at..].find("</div>").unwrap()];
        assert!(sub.contains(&format!("<a class=\"jump\" href=\"#{card_id}\"")), "{sub}");
        assert!(sub.contains("件があなた待ち</a>"), "{sub}");
        // 行のリンクはどれも、ページにある id を指す
        for id in html.split("<a class=\"jump\" href=\"#").skip(1).map(|s| s.split('"').next().unwrap()) {
            assert!(html.contains(&format!("id=\"{id}\"")), "行き先の無いリンク #{id}");
        }
    }
}
