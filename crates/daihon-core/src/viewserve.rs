//! `daihon view --serve` の受け口（HTTP の要求 1 つに答える）。Kantoku のアプリからも同じものを呼べる。
//!
//! - `GET /`・`HEAD /`: そのたびに台本を読み直してページを出す（見た時点を記録し、記録のボタンと合言葉を埋め込む）
//! - `POST /record`: ページの記録のボタンの送信（ページの中のスクリプトが裏で送る）。合言葉が付いていて合うときだけ受け付け、
//!   無い・違うときは 403 で断って何も書かない。応答はページではなく短い JSON（`{"ok":true,"message":"…"}`・
//!   `{"ok":false,"error":"…","message":"…"}`）で、`message` はページの右上の知らせに出す文。
//!   状態のファイルを書く瞬間のロック（[`crate::statelock`]）が待っても取れないときは 503 で断り、何も書かない
//! - そのほかの `POST`・`PUT` など: 405。`GET /record` も 405（GET では何も記録しない）
//! - `Host` が手元（`localhost`・`127.0.0.1`・`[::1]`）でない要求は 403（DNS の付け替えでほかのサイトから読まれないように）
//! - エージェントの目印（[`crate::human_log::AGENT_MARK_ENV`]）のある環境で出したサーバ（[`ServeOptions::agent_mark`]）は、
//!   `POST /record` を 403 と理由の JSON（`{"ok":false,"error":"…"}`）で断り、何も書かない（開発役からは人の記録ができない）
//!
//! 記録できるのは状態だけ（承認・チェックの記録・発見）。台本の中身（仕様・ペルソナ・一覧・詳細・先行調査・仕分け）を書き換える口は無い。
//! 書き込みは [`Project::approve_persona`]・[`Project::record_check`]・[`Project::record_foundation`]・[`Project::add_finding`] だけを使い、
//! `daihon approve persona`・`daihon check` と同じ記録（人の確認は `by: human`、承認は `by: owner`）になる。

use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use crate::common::now_rfc3339;
use crate::page::{PageOptions, RECORD_PATH, build_page};
use crate::project::{CoreError, CoreResult, Project};
use crate::record::CheckRecord;
use crate::script::Mode;
use crate::state::{By, Evidence, Finding, FindingFrom, RecordState};
use crate::visit::DEFAULT_VISIT_GAP;

/// 記録した人（`daihon approve persona`・`daihon check` の既定と同じ。人名は書かない）。
pub const OWNER: &str = "owner";

/// 受け付ける本文の大きさの上限。
pub const MAX_BODY: usize = 64 * 1024;

/// 同じプロセスの中で同時に状態を書き換えないための鍵。
static RECORD_LOCK: Mutex<()> = Mutex::new(());

/// ページを出し続けるときの設定。
#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// 比べる版（`None` なら前回ページを見た時点）。
    pub since: Option<String>,
    /// 見た回を区切る間。
    pub visit_gap: Duration,
    /// このサーバの合言葉（ページに埋め込み、記録の送信に付いてくるのを確かめる）。
    pub token: String,
    /// サーバを出した環境に付いていたエージェントの目印（[`crate::human_log::agent_mark`]）。
    /// あれば記録の送信を断る。`daihon view --serve` は起動した環境から読む。
    pub agent_mark: Option<String>,
    /// 状態のファイルを書く瞬間のロックを待つ長さ（既定 [`crate::statelock::STATE_LOCK_WAIT`]）。
    pub lock_wait: Duration,
}

impl ServeOptions {
    pub fn new(token: String) -> Self {
        Self { since: None, visit_gap: DEFAULT_VISIT_GAP, token, agent_mark: None, lock_wait: crate::statelock::STATE_LOCK_WAIT }
    }
}

/// HTTP の要求（必要なところだけ）。
#[derive(Debug, Clone, Default)]
pub struct ViewRequest {
    pub method: String,
    /// 要求行の 2 つ目（`/`・`/record?x=y` など）。
    pub target: String,
    /// 見出し（名前は小文字にしなくてよい）。
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl ViewRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// HTTP の応答。
#[derive(Debug, Clone)]
pub struct ViewResponse {
    pub status: u16,
    pub reason: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// 405 のときの `Allow`。
    pub allow: Option<&'static str>,
}

impl ViewResponse {
    fn text(status: u16, reason: &'static str, body: impl Into<String>) -> Self {
        Self { status, reason, content_type: "text/plain; charset=utf-8", body: body.into().into_bytes(), allow: None }
    }

    fn json(status: u16, reason: &'static str, body: &serde_json::Value) -> Self {
        let mut text = body.to_string();
        text.push('\n');
        Self { status, reason, content_type: "application/json; charset=utf-8", body: text.into_bytes(), allow: None }
    }

    fn html(status: u16, reason: &'static str, body: String) -> Self {
        Self { status, reason, content_type: "text/html; charset=utf-8", body: body.into_bytes(), allow: None }
    }

    /// 応答の頭（状態行と見出し。最後の空行まで）。
    pub fn head(&self) -> String {
        let mut h = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n",
            self.status,
            self.reason,
            self.content_type,
            self.body.len()
        );
        if let Some(a) = self.allow {
            h.push_str(&format!("Allow: {a}\r\n"));
        }
        h.push_str("\r\n");
        h
    }
}

/// ページごとの合言葉を作る（32 桁の 16 進）。
pub fn new_page_token() -> String {
    let mut buf = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)).is_ok();
    if !filled {
        // /dev/urandom が無い環境の予備（時刻とプロセス番号とアドレスを混ぜる）
        use sha2::{Digest, Sha256};
        let seed = format!(
            "{:?}-{}-{:p}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default(),
            std::process::id(),
            &buf
        );
        let d = Sha256::digest(seed.as_bytes());
        buf.copy_from_slice(&d[..16]);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// 送られた合言葉が合っているか（長さが同じなら、どこで違っても同じ手間で比べる）。
pub fn verify_page_token(expected: &str, given: Option<&str>) -> bool {
    let Some(given) = given else { return false };
    if expected.is_empty() || expected.len() != given.len() {
        return false;
    }
    expected.bytes().zip(given.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// `application/x-www-form-urlencoded` の本文を読む。
pub fn parse_form(body: &[u8]) -> Vec<(String, String)> {
    let s = String::from_utf8_lossy(body);
    s.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// ページのボタンが記録すること。状態だけで、台本の中身を書き換えるものは無い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordAction {
    /// ペルソナを承認する（`daihon approve persona <id>` と同じ）。
    Approve { persona: String },
    /// 人の確認が通った（`daihon check <s> <c> --pass [--foundation]` と同じ）。
    Pass { scenario: String, check: String, foundation: bool },
    /// 人の確認が落ちた（`daihon check <s> <c> --fail --reason <理由> [--foundation]` と同じ）。
    Fail { scenario: String, check: String, foundation: bool, reason: String },
    /// 落ちた人の確認の作り直しを頼む（発見を 1 件置くだけ）。
    Redo { scenario: String, check: String },
    /// 条件つき可の先行調査を可に上げる（`daihon check spike <id> --go --reason <根拠>` と同じ）。
    SpikeGo { spike: String, reason: String },
}

impl RecordAction {
    /// フォームの項目から読む（`do` が `approve`・`pass`・`fail`・`redo`・`spike-go` のどれか）。
    pub fn from_form(fields: &[(String, String)]) -> CoreResult<RecordAction> {
        // 同じ名前が複数あるときは、空でない最後の値を使う（ボタンの空の `reason` に、書いた理由が後から足されて届くことがある）
        let get = |k: &str| fields.iter().rev().find(|(n, v)| n == k && !v.trim().is_empty()).map(|(_, v)| v.trim().to_string());
        let need = |k: &str| get(k).ok_or_else(|| CoreError::Invalid(format!("`{k}` がありません")));
        let foundation = matches!(get("foundation").as_deref(), Some("1" | "true" | "on"));
        match get("do").as_deref() {
            Some("approve") => Ok(RecordAction::Approve { persona: need("persona")? }),
            Some("pass") => Ok(RecordAction::Pass { scenario: need("scenario")?, check: need("check")?, foundation }),
            Some("fail") => Ok(RecordAction::Fail {
                scenario: need("scenario")?,
                check: need("check")?,
                foundation,
                reason: get("reason").ok_or_else(|| CoreError::Invalid("落ちた理由（reason）を 1 行書いてください".into()))?,
            }),
            Some("redo") => Ok(RecordAction::Redo { scenario: need("scenario")?, check: need("check")? }),
            Some("spike-go") => Ok(RecordAction::SpikeGo {
                spike: need("spike")?,
                reason: get("reason").ok_or_else(|| CoreError::Invalid("可に上げる根拠（reason）を 1 行書いてください".into()))?,
            }),
            Some(other) => Err(CoreError::Invalid(format!("知らない記録 `{other}` です"))),
            None => Err(CoreError::Invalid("何を記録するか（do）がありません".into())),
        }
    }
}

fn manual_check(project: &Project, scenario: &str, check: &str) -> CoreResult<()> {
    let e = project.script.scenario(scenario).ok_or_else(|| CoreError::Invalid(format!("シナリオ `{scenario}` がありません")))?;
    let c = e.check(check).ok_or_else(|| CoreError::Invalid(format!("チェック `{scenario}/{check}` がありません")))?;
    if c.mode != Mode::Manual {
        return Err(CoreError::Invalid(format!("`{scenario}/{check}` は人の確認ではありません（ページから記録できるのは人の確認だけ）")));
    }
    Ok(())
}

/// 「作り直しを頼む」で置く発見の id（`f-<日付>-<シナリオ>-<番号>`。使われていない番号）。
fn next_finding_id(project: &Project, scenario: &str) -> String {
    let date = chrono::Local::now().format("%Y%m%d").to_string();
    let prefix = format!("f-{date}-{scenario}-");
    let dir = project.abs(&format!("{}/findings", project.script.state_dir()));
    let mut n = 1;
    loop {
        let id = format!("{prefix}{n}");
        let taken = project.script.state.findings.iter().any(|f| f.id == id) || dir.join(format!("{id}.json")).exists();
        if !taken {
            return id;
        }
        n += 1;
    }
}

/// 記録を書き込めなかった理由。
#[derive(Debug)]
pub enum RecordFailure {
    /// 状態のファイルを書く瞬間のロック（[`crate::statelock`]）が待っても取れなかった。状態は変えていない。
    Busy(String),
    /// 記録として受け付けられない（台本に無いチェック、など）。状態は変えていない。
    Rejected(CoreError),
}

impl std::fmt::Display for RecordFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecordFailure::Busy(m) => f.write_str(m),
            RecordFailure::Rejected(e) => write!(f, "{e}"),
        }
    }
}

/// 記録を書き込む。戻り値は人に見せる 1 行。状態のファイルを書く瞬間のロックを取ってから台本と状態を読み直して書く
/// （ほかが書いている最中なら [`crate::statelock::STATE_LOCK_WAIT`] まで待ち、取れなければ書かずに `CoreError::Io` で断る）。
pub fn apply_record(root: &Path, action: &RecordAction) -> CoreResult<String> {
    apply_record_waiting(root, action, crate::statelock::STATE_LOCK_WAIT).map_err(|e| match e {
        RecordFailure::Busy(m) => CoreError::Io(m),
        RecordFailure::Rejected(e) => e,
    })
}

/// [`apply_record`] の、ロックを待つ長さを決められる版。
pub fn apply_record_waiting(root: &Path, action: &RecordAction, wait: Duration) -> Result<String, RecordFailure> {
    let _guard = RECORD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _state = crate::statelock::lock_state(root, wait).map_err(RecordFailure::Busy)?;
    write_record(root, action).map_err(RecordFailure::Rejected)
}

fn write_record(root: &Path, action: &RecordAction) -> CoreResult<String> {
    let mut project = Project::open(root)?;
    match action {
        RecordAction::Approve { persona } => {
            project.approve_persona(persona, OWNER, None)?;
            Ok(format!("ペルソナ `{persona}` を承認しました"))
        }
        RecordAction::Pass { scenario, check, foundation } | RecordAction::Fail { scenario, check, foundation, .. } => {
            manual_check(&project, scenario, check)?;
            let (state, reason) = match action {
                RecordAction::Fail { reason, .. } => (RecordState::Failed, Some(reason.clone())),
                _ => (RecordState::Passed, None),
            };
            let label = if state == RecordState::Passed { "通った" } else { "落ちた" };
            if *foundation {
                let ev = Evidence { summary: reason, target: Some("product".into()), ..Default::default() };
                project.record_foundation(scenario, check, state, Some(OWNER.into()), None, ev)?;
                Ok(format!("{scenario} の {check} の土台の確認を「{label}」と記録しました"))
            } else {
                let ev = Evidence { summary: reason, ..Default::default() };
                project.record_check(scenario, check, CheckRecord { state, by: By::Human, actor: Some(OWNER.into()), at: None, evidence: ev })?;
                Ok(format!("{scenario} の {check} を「{label}」と記録しました"))
            }
        }
        RecordAction::Redo { scenario, check } => {
            manual_check(&project, scenario, check)?;
            let rec = project
                .script
                .state
                .scenarios
                .get(scenario)
                .and_then(|s| s.result(check))
                .filter(|r| r.state == RecordState::Failed && r.by == By::Human)
                .cloned()
                .ok_or_else(|| CoreError::Invalid(format!("{scenario} の {check} は、人の確認で落ちた記録がありません")))?;
            let text = project.script.scenario(scenario).and_then(|e| e.check(check)).map(|c| c.text.clone()).unwrap_or_default();
            let reason = rec.evidence.summary.clone().unwrap_or_else(|| "（理由なし）".into());
            let id = next_finding_id(&project, scenario);
            let finding = Finding {
                daihon: 2,
                id: id.clone(),
                at: now_rfc3339(),
                from: FindingFrom::Human,
                kind: "other".into(),
                summary: format!("人の確認 {check} が落ちたので、作り直しを頼む: {reason}"),
                detail: Some(format!("確認: {text}")),
                suggestion: Some("落ちた理由を読んで直し、見張りにかけ直す（人の確認はそのあと、もう一度する）".into()),
                scenario: Some(scenario.clone()),
                check: Some(check.clone()),
                spike: None,
                persona: None,
                rehearsal: None,
                extra: Default::default(),
            };
            project.add_finding(finding)?;
            Ok(format!("{scenario} の {check} の作り直しを頼みました（発見 {id}）"))
        }
        RecordAction::SpikeGo { spike, reason } => {
            project.record_spike_go(spike, reason, Some(OWNER.into()))?;
            Ok(format!("先行調査 `{spike}` を可に上げました（根拠: {reason}）"))
        }
    }
}

/// `Host` が手元を指しているか（無ければ良しとする）。
fn local_host(req: &ViewRequest) -> bool {
    let Some(host) = req.header("host") else { return true };
    let host = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("").to_string()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    matches!(name.as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// 記録の口の短い応答（ページの中のスクリプトが知らせに出す。`message` が知らせの文）。
fn record_reply(status: u16, reason: &'static str, ok: bool, message: &str) -> ViewResponse {
    let body = if ok {
        serde_json::json!({ "ok": true, "message": message })
    } else {
        serde_json::json!({ "ok": false, "error": message, "message": message })
    };
    ViewResponse::json(status, reason, &body)
}

/// 要求 1 つに答える。
pub fn handle_request(root: &Path, opts: &ServeOptions, req: &ViewRequest) -> ViewResponse {
    if !local_host(req) {
        return ViewResponse::text(403, "Forbidden", "このサーバは手元（localhost・127.0.0.1）からだけ見られます\n");
    }
    let path = req.target.split(['?', '#']).next().unwrap_or("/");
    let method = req.method.as_str();
    match (method, path) {
        ("GET" | "HEAD", "/" | "/index.html") => {
            let page_opts = PageOptions {
                since: opts.since.clone(),
                visit_gap: opts.visit_gap,
                record_visit: true,
                token: Some(opts.token.clone()),
            };
            match build_page(root, &page_opts) {
                Ok(html) => ViewResponse::html(200, "OK", html),
                Err(e) => ViewResponse::text(500, "Internal Server Error", format!("台本を読めません: {e}\n")),
            }
        }
        ("POST", p) if p == RECORD_PATH => {
            if let Some(mark) = &opts.agent_mark {
                let msg = crate::human_log::agent_refusal("ページからの送信", mark);
                return record_reply(403, "Forbidden", false, &msg);
            }
            if req.body.len() > MAX_BODY {
                return record_reply(413, "Payload Too Large", false, "送られた中身が大きすぎるので、記録しませんでした");
            }
            let fields = parse_form(&req.body);
            let given = fields.iter().find(|(k, _)| k == "token").map(|(_, v)| v.as_str());
            if !verify_page_token(&opts.token, given) {
                return record_reply(
                    403,
                    "Forbidden",
                    false,
                    "合言葉が無いか違うので、記録しませんでした（ページを開き直してから押してください）",
                );
            }
            let action = match RecordAction::from_form(&fields) {
                Ok(a) => a,
                Err(e) => return record_reply(400, "Bad Request", false, &format!("記録できません: {e}")),
            };
            match apply_record_waiting(root, &action, opts.lock_wait) {
                Ok(msg) => record_reply(200, "OK", true, &msg),
                Err(RecordFailure::Busy(m)) => record_reply(503, "Service Unavailable", false, &m),
                Err(RecordFailure::Rejected(e)) => record_reply(400, "Bad Request", false, &format!("記録できません: {e}")),
            }
        }
        ("GET" | "HEAD", p) if p == RECORD_PATH => {
            let mut r = ViewResponse::text(405, "Method Not Allowed", "記録はページのボタン（POST）からだけ受け付けます。GET では何も記録しません\n");
            r.allow = Some("POST");
            r
        }
        ("GET" | "HEAD", _) => ViewResponse::text(404, "Not Found", "ありません（ページは / だけです）\n"),
        (_, p) if p == RECORD_PATH => {
            let mut r = ViewResponse::text(405, "Method Not Allowed", "記録はページのボタン（POST）からだけ受け付けます\n");
            r.allow = Some("POST");
            r
        }
        _ => {
            let mut r = ViewResponse::text(
                405,
                "Method Not Allowed",
                "ここでは記録しません。記録はページのボタン（/record への送信）か、ターミナルの daihon approve / daihon check で行います\n",
            );
            r.allow = Some("GET, HEAD");
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_compare_and_form_parse() {
        let t = new_page_token();
        assert_eq!(t.len(), 32);
        assert_ne!(t, new_page_token());
        assert!(verify_page_token(&t, Some(&t)));
        assert!(!verify_page_token(&t, None));
        assert!(!verify_page_token(&t, Some("x")));
        assert!(!verify_page_token("", Some("")));
        let f = parse_form(b"do=fail&reason=%E8%A8%B1%E5%8F%AF+%E3%81%AA%E3%81%97&x=%zz&y");
        assert_eq!(f[1], ("reason".into(), "許可 なし".into()));
        assert_eq!(f[2], ("x".into(), "%zz".into()));
        assert_eq!(f[3], ("y".into(), String::new()));
        assert!(RecordAction::from_form(&f).is_err());
    }

    #[test]
    fn later_non_empty_value_wins() {
        let f = parse_form("do=fail&scenario=s&check=c&reason=&reason=%E9%95%B7%E3%81%84".as_bytes());
        assert_eq!(
            RecordAction::from_form(&f).unwrap(),
            RecordAction::Fail { scenario: "s".into(), check: "c".into(), foundation: false, reason: "長い".into() }
        );
    }

    #[test]
    fn wrong_token_is_refused_with_json() {
        let dir = tempfile::tempdir().unwrap();
        let opts = ServeOptions::new("t0k3n".into());
        let req = ViewRequest {
            method: "POST".into(),
            target: RECORD_PATH.into(),
            headers: vec![("Host".into(), "127.0.0.1:18786".into())],
            body: b"token=nope&do=pass&scenario=done-notify&check=s2-c2".to_vec(),
        };
        let res = handle_request(dir.path(), &opts, &req);
        assert_eq!(res.status, 403);
        assert!(res.content_type.starts_with("application/json"));
        let v: serde_json::Value = serde_json::from_slice(&res.body).unwrap();
        assert!(v["message"].as_str().unwrap().contains("開き直"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "何も書かない");
    }

    #[test]
    fn host_must_be_local() {
        let mut r = ViewRequest { method: "GET".into(), target: "/".into(), ..Default::default() };
        assert!(local_host(&r));
        for ok in ["localhost:8787", "127.0.0.1:18787", "[::1]:8787", "LOCALHOST"] {
            r.headers = vec![("Host".into(), ok.into())];
            assert!(local_host(&r), "{ok}");
        }
        r.headers = vec![("Host".into(), "evil.example:8787".into())];
        assert!(!local_host(&r));
    }

    #[test]
    fn marked_server_refuses_records_with_json() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = ServeOptions::new("t0k3n".into());
        opts.agent_mark = Some("kantoku-developer".into());
        let req = ViewRequest {
            method: "POST".into(),
            target: RECORD_PATH.into(),
            headers: vec![("Host".into(), "127.0.0.1:18786".into())],
            body: b"token=t0k3n&do=pass&scenario=done-notify&check=s2-c2".to_vec(),
        };
        let res = handle_request(dir.path(), &opts, &req);
        assert_eq!(res.status, 403);
        assert!(res.content_type.starts_with("application/json"));
        let v: serde_json::Value = serde_json::from_slice(&res.body).unwrap();
        assert_eq!(v["ok"], serde_json::json!(false));
        assert!(v["error"].as_str().unwrap().contains("開発役"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "何も書かない");
    }
}
