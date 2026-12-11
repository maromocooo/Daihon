//! `daihon view --serve` の受け口（HTTP の要求 1 つに答える）。Kantoku のアプリからも同じものを呼べる。
//!
//! - `GET /`・`HEAD /`: そのたびに台本を読み直してページを出す（見た時点を記録し、記録のボタンと合言葉を埋め込む）
//! - `POST /record`: ページの記録のボタンの送信（ページの中のスクリプトが裏で送る）。合言葉が付いていて合うときだけ受け付け、
//!   無い・違うときは 403 で断って何も書かない。応答はページではなく短い JSON（`{"ok":true,"message":"…"}`・
//!   `{"ok":false,"error":"…","message":"…"}`）で、`message` はページの右上の知らせに出す文。
//!   状態のファイルを書く瞬間のロック（[`crate::statelock`]）が待っても取れないときは 503 で断り、何も書かない。
//!   記録が状態を変えたときは、応答に取り消しの印（`"undo":"…"`）が入る。`do=undo&undo=<印>` を（合言葉つきで）送ると、
//!   その押下で変わった `state/` の下のファイルを押す前の中身に戻す（チェック・承認・土台の確認・先行調査の結果をまとめて。
//!   ボタンが置いた発見は、まだ仕分けられていなければ消す。18.5 の例外）。印はサーバのプロセスの中だけに控える
//! - そのほかの `POST`・`PUT` など: 405。`GET /record` も 405（GET では何も記録しない）
//! - `Host` が手元（`localhost`・`127.0.0.1`・`[::1]`）でない要求は 403（DNS の付け替えでほかのサイトから読まれないように）
//! - エージェントの目印（[`crate::human_log::AGENT_MARK_ENV`]）のある環境で出したサーバ（[`ServeOptions::agent_mark`]）は、
//!   `POST /record` を 403 と理由の JSON（`{"ok":false,"error":"…"}`）で断り、何も書かない（開発役からは人の記録ができない）
//!
//! 判断のカードの選択肢（`do=choose`）は、選んだことを表す発見（`from: human`）を 1 件置くだけ（[`crate::choice`]）。
//!
//! 記録できるのは状態だけ（承認・チェックの記録・発見）。台本の中身（仕様・ペルソナ・一覧・詳細・先行調査・仕分け）を書き換える口は無い。
//! 書き込みは [`Project::approve_persona`]・[`Project::record_check`]・[`Project::record_foundation`]・[`Project::add_finding`] だけを使い、
//! `daihon approve persona`・`daihon check` と同じ記録（人の確認は `by: human`、承認は `by: owner`）になる。

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::choice::{ChoiceTarget, Pick};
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
    /// 判断のカードの選択肢を選ぶ（選んだことを表す発見 `from: human` を 1 件置くだけ。[`crate::choice`]）。
    Choose { target: ChoiceTarget, pick: Pick, choice: Option<String> },
    /// 記録の口の応答で返した取り消しの印 `undo` の押下で付いた記録を、押す前の形に戻す。
    Undo { undo: String },
}

impl RecordAction {
    /// フォームの項目から読む（`do` が `approve`・`pass`・`fail`・`redo`・`spike-go`・`choose`・`undo` のどれか）。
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
            Some("choose") => {
                let target = match (get("spike"), get("finding")) {
                    (Some(s), None) => ChoiceTarget::Spike(s),
                    (None, Some(f)) => ChoiceTarget::Finding(f),
                    _ => return Err(CoreError::Invalid("どの判断か（spike か finding のどちらか 1 つ）がありません".into())),
                };
                let pick = Pick::parse(&need("pick")?).ok_or_else(|| CoreError::Invalid("選択肢の種類（pick）が分かりません".into()))?;
                let choice = get("choice");
                if pick == Pick::Option && choice.is_none() {
                    return Err(CoreError::Invalid("選んだ選択肢の文（choice）がありません".into()));
                }
                Ok(RecordAction::Choose { target, pick, choice })
            }
            Some("undo") => Ok(RecordAction::Undo { undo: need("undo")? }),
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
    apply_record_undoable(root, action, wait).map(|d| d.message)
}

/// 記録を書き込んだ結果。
#[derive(Debug, Clone)]
pub struct RecordDone {
    /// 人に見せる 1 行（右上の知らせの文）。
    pub message: String,
    /// この押下で付いた記録を取り消すときの印（[`RecordAction::Undo`]）。取り消しそのものと、何も変わらなかったときは `None`。
    pub undo: Option<String>,
}

/// [`apply_record_waiting`] の、取り消しの印も返す版。書く前と後の `state/` の下のファイルを比べ、変わったファイルの
/// 前の中身をこのプロセスの中に控えて、印で引けるようにする（取り消しは 1 回だけ。[`MAX_UNDO`] 件を超えたら古いものから忘れる）。
pub fn apply_record_undoable(root: &Path, action: &RecordAction, wait: Duration) -> Result<RecordDone, RecordFailure> {
    let _guard = RECORD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _state = crate::statelock::lock_state(root, wait).map_err(RecordFailure::Busy)?;
    let project = Project::open(root).map_err(RecordFailure::Rejected)?;
    if let RecordAction::Undo { undo } = action {
        let message = undo_record(&project, undo).map_err(RecordFailure::Rejected)?;
        return Ok(RecordDone { message, undo: None });
    }
    let state_dir = project.abs(&project.script.state_dir());
    let before = snapshot(&state_dir);
    let message = write_record(project, action).map_err(RecordFailure::Rejected)?;
    let after = snapshot(&state_dir);
    let mut changes = Vec::new();
    for (path, old) in &before {
        match after.get(path) {
            Some(new) if new == old => {}
            new => changes.push(FileChange { path: path.clone(), before: Some(old.clone()), after: new.cloned() }),
        }
    }
    for (path, new) in &after {
        if !before.contains_key(path) {
            changes.push(FileChange { path: path.clone(), before: None, after: Some(new.clone()) });
        }
    }
    if changes.is_empty() {
        return Ok(RecordDone { message, undo: None });
    }
    let id = new_page_token();
    let mut list = UNDO.lock().unwrap_or_else(|e| e.into_inner());
    list.push(UndoEntry { id: id.clone(), root: root.to_path_buf(), message: message.clone(), changes });
    let over = list.len().saturating_sub(MAX_UNDO);
    list.drain(..over);
    Ok(RecordDone { message, undo: Some(id) })
}

/// 取り消しの印を控えておく件数の上限。
pub const MAX_UNDO: usize = 64;

/// 1 回の押下で変わったファイル 1 つ（`None` は「無かった」・「無くなった」）。
#[derive(Debug, Clone)]
struct FileChange {
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
struct UndoEntry {
    id: String,
    root: PathBuf,
    message: String,
    changes: Vec<FileChange>,
}

/// 取り消しの印と、その押下で変わったファイルの前と後の中身（このプロセスの中だけ。台本にもファイルにも残さない）。
static UNDO: Mutex<Vec<UndoEntry>> = Mutex::new(Vec::new());

/// `dir` の下のファイルの中身（無ければ空）。
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(p),
                Ok(t) if t.is_file() => {
                    if let Ok(b) = std::fs::read(&p) {
                        out.insert(p, b);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// 印 `id` の押下で変わったファイルを、押す前の中身に戻す。そのあとにほかで変わったファイルがある、
/// またはボタンが置いた発見がもう仕分けられているときは、何も戻さずに断る。
fn undo_record(project: &Project, id: &str) -> CoreResult<String> {
    let mut list = UNDO.lock().unwrap_or_else(|e| e.into_inner());
    let root = project.abs("");
    let pos = list
        .iter()
        .position(|e| e.id.len() == id.len() && verify_page_token(&e.id, Some(id)) && same_dir(&e.root, &root))
        .ok_or_else(|| CoreError::Invalid("取り消しの印が分かりません（もう取り消したか、サーバを出し直したあとです）".into()))?;
    let entry = &list[pos];
    let findings_dir = project.abs(&format!("{}/findings", project.script.state_dir()));
    for c in &entry.changes {
        let now = std::fs::read(&c.path).ok();
        if now != c.after {
            return Err(CoreError::Invalid(format!(
                "押したあとに `{}` がほかで変わったので、取り消しませんでした（ページを開き直して確かめてください）",
                c.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            )));
        }
        if c.before.is_none() && c.path.parent() == Some(findings_dir.as_path()) {
            let fid = c.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if project.script.triage.iter().any(|t| t.finding == fid) {
                return Err(CoreError::Invalid(format!("発見 `{fid}` はもう仕分けられているので、取り消しませんでした")));
            }
        }
    }
    for c in &entry.changes {
        match &c.before {
            Some(b) => crate::common::atomic_write_bytes(&c.path, b).map_err(|e| CoreError::Io(format!("{}: {e}", c.path.display())))?,
            None => std::fs::remove_file(&c.path).map_err(|e| CoreError::Io(format!("{}: {e}", c.path.display())))?,
        }
    }
    let msg = format!("取り消しました（{}）", entry.message);
    list.remove(pos);
    Ok(msg)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn write_record(mut project: Project, action: &RecordAction) -> CoreResult<String> {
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
        RecordAction::Choose { target, pick, choice } => {
            let mut finding = crate::choice::choice_finding(&project.script, target, *pick, choice.as_deref()).map_err(CoreError::Invalid)?;
            let base = match target {
                ChoiceTarget::Spike(id) => id.clone(),
                ChoiceTarget::Finding(fid) => {
                    finding.scenario.clone().or_else(|| finding.spike.clone()).unwrap_or_else(|| fid.trim_start_matches("f-").to_string())
                }
            };
            let id = next_finding_id(&project, &base);
            finding.id = id.clone();
            finding.at = now_rfc3339();
            let label = finding.extra.get("choice").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            // デーモンの判断待ちに答えたときは、反映するのはデーモン（Sakka ではない）
            let daemon = match target {
                ChoiceTarget::Finding(fid) => project
                    .script
                    .state
                    .findings
                    .iter()
                    .find(|x| &x.id == fid)
                    .is_some_and(|x| crate::choice::auto_fix_decision(x).is_some()),
                ChoiceTarget::Spike(_) => false,
            };
            project.add_finding(finding)?;
            let what = match target {
                ChoiceTarget::Spike(s) => format!("先行調査 {s}"),
                ChoiceTarget::Finding(f) if daemon => format!("デーモンの判断待ち {f}"),
                ChoiceTarget::Finding(f) => format!("詰まりの知らせ {f}"),
            };
            let then = if daemon { "デーモンが次に見るときに反映します" } else { "次の Sakka の回で台本に書きます" };
            Ok(format!("{what} で「{label}」を選びました（発見 {id}。{then}）"))
        }
        RecordAction::Undo { .. } => Err(CoreError::Invalid("取り消しはここでは扱いません".into())),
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
            match apply_record_undoable(root, &action, opts.lock_wait) {
                Ok(RecordDone { message, undo: Some(undo) }) => {
                    ViewResponse::json(200, "OK", &serde_json::json!({ "ok": true, "message": message, "undo": undo }))
                }
                Ok(RecordDone { message, undo: None }) => record_reply(200, "OK", true, &message),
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

    // --- 判断の選択肢と取り消し（見本 v2 の写しで） ---

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let dest = to.join(e.file_name());
            if e.path().is_dir() {
                copy_dir(&e.path(), &dest);
            } else {
                std::fs::copy(e.path(), &dest).unwrap();
            }
        }
    }

    const STUCK: &str = "f-20261202-session-handoff-9";

    /// 見本 v2 の写しに、見本の発見を写して詰まりの知らせにしたものを置く（view-choices-undo の s1-c1 と同じ準備）。
    fn sample() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/v2"), dir.path());
        let fdir = dir.path().join("daihon/state/findings");
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(fdir.join("f-20261202-session-handoff-1.json")).unwrap()).unwrap();
        v["id"] = serde_json::json!(STUCK);
        v["kind"] = serde_json::json!("stuck");
        std::fs::write(fdir.join(format!("{STUCK}.json")), crate::state::to_json_string(&v)).unwrap();
        dir
    }

    fn post(root: &Path, opts: &ServeOptions, fields: &[(&str, &str)]) -> (u16, serde_json::Value) {
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("{k}={}", v.bytes().map(|b| format!("%{b:02X}")).collect::<String>()))
            .collect();
        let req = ViewRequest {
            method: "POST".into(),
            target: RECORD_PATH.into(),
            headers: vec![("Host".into(), "127.0.0.1:18789".into())],
            body: body.join("&").into_bytes(),
        };
        let res = handle_request(root, opts, &req);
        (res.status, serde_json::from_slice(&res.body).unwrap_or(serde_json::Value::Null))
    }

    fn page(root: &Path, opts: &ServeOptions) -> String {
        let req = ViewRequest { method: "GET".into(), target: "/".into(), ..Default::default() };
        String::from_utf8(handle_request(root, opts, &req).body).unwrap()
    }

    /// ページの「あなたがやること」の欄だけ。
    fn todo(html: &str) -> String {
        let start = html.find("<section class=\"todo").unwrap_or(0);
        let end = html[start..].find("</section>").map(|e| start + e).unwrap_or(html.len());
        html[start..end].to_string()
    }

    fn findings(root: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(root.join("daihon/state/findings"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn new_finding(root: &Path, before: &[String]) -> serde_json::Value {
        let added: Vec<String> = findings(root).into_iter().filter(|f| !before.contains(f)).collect();
        assert_eq!(added.len(), 1, "{added:?}");
        serde_json::from_str(&std::fs::read_to_string(root.join("daihon/state/findings").join(&added[0])).unwrap()).unwrap()
    }

    fn state_sums(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        snapshot(&root.join("daihon/state"))
    }

    #[test]
    fn decide_cards_have_choice_buttons() {
        let dir = sample();
        let opts = ServeOptions::new("tok".into());
        let t = todo(&page(dir.path(), &opts));
        let suggestion = "要件 r2 の「git のリポジトリを通して届く」を満たす置き場所をシナリオに書き";
        assert!(t.contains(&format!("data-finding=\"{STUCK}\" data-pick=\"option\" data-choice=\"{suggestion}")), "{t}");
        assert!(t.contains(&format!("data-finding=\"{STUCK}\" data-pick=\"consult\"")));
        assert!(t.contains("data-spike=\"notify-permission\" data-pick=\"option\" data-choice=\"通知の代わりに、端末のベルとウィンドウの題名の変更で知らせる\""));
        assert!(t.contains("data-spike=\"notify-permission\" data-pick=\"option\" data-choice=\"done-notify を見送る\""));
        assert!(t.contains("data-spike=\"notify-permission\" data-pick=\"consult\""));
        assert!(t.contains("class=\"choice-hint\""));
        // 期限切れではないので「期限を延ばす」は無い
        assert!(!t.contains("data-pick=\"extend\""));
    }

    /// 見本の写しの `global-hotkey`（未決）の期限を過ぎた日付に書き換えると、「あなたがやること」に
    /// 「期限を延ばす」が出る。見本の期限は遠い日付なので、期限切れの動きはこの書き換えた写しで確かめる。
    #[test]
    fn overdue_spike_card_offers_to_extend_the_deadline() {
        let dir = sample();
        let path = dir.path().join("daihon/spikes/global-hotkey.md");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut replaced = 0;
        let rewritten: Vec<String> = text
            .lines()
            .map(|l| {
                if l.starts_with("deadline:") {
                    replaced += 1;
                    "deadline: 2020-01-01".to_string()
                } else {
                    l.to_string()
                }
            })
            .collect();
        assert_eq!(replaced, 1, "写しの global-hotkey.md に deadline: の行がちょうど 1 つある");
        let rewritten = rewritten.join("\n") + "\n";
        assert_ne!(rewritten, text, "書き換えが効いている");
        std::fs::write(&path, rewritten).unwrap();
        let t = todo(&page(dir.path(), &ServeOptions::new("tok".into())));
        assert!(t.contains("data-spike=\"global-hotkey\" data-pick=\"extend\""), "{t}");
        // 期限内の notify-permission（結果が出ている）には出ない
        assert!(!t.contains("data-spike=\"notify-permission\" data-pick=\"extend\""), "{t}");
    }

    /// 準備 P（global-hotkey の期限を過去に、notify-permission を写して不可の notify-permission-b を作る）をした写しで、
    /// `status_report` の `decision` と、ページの「あなたがやること」の判断のカードが同じ先行調査になる。
    /// つながった人の確認がまだの条件つき可と、選び終えたものは `decision` が `None` で、カードにもならない。
    #[test]
    fn spike_decision_matches_the_page_cards() {
        fn prep_p(root: &Path) {
            let sp = root.join("daihon/spikes");
            let gh = std::fs::read_to_string(sp.join("global-hotkey.md")).unwrap();
            // 書き換える元（deadline: の行）が無ければ、何も変えずに進まずにここで落とす
            gh.lines().find(|l| l.starts_with("deadline:")).expect("写しの global-hotkey.md に deadline: の行がある");
            let gh: Vec<String> =
                gh.lines().map(|l| if l.starts_with("deadline:") { "deadline: 2000-01-01".into() } else { l.to_string() }).collect();
            std::fs::write(sp.join("global-hotkey.md"), gh.join("\n") + "\n").unwrap();
            let np = std::fs::read_to_string(sp.join("notify-permission.md")).unwrap();
            std::fs::write(sp.join("notify-permission-b.md"), np.replacen("id: notify-permission\n", "id: notify-permission-b\n", 1)).unwrap();
            let st = root.join("daihon/state/spikes");
            let mut v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(st.join("notify-permission.json")).unwrap()).unwrap();
            v["spike"] = serde_json::json!("notify-permission-b");
            v["result"] = serde_json::json!("no_go");
            v.as_object_mut().unwrap().remove("conditions");
            v["criteria"]["p1"] = serde_json::json!("unmet");
            std::fs::write(st.join("notify-permission-b.json"), crate::state::to_json_string(&v)).unwrap();
        }
        fn decisions(root: &Path) -> Vec<(String, serde_json::Value)> {
            let p = crate::project::Project::load(&crate::source::FsSource::new(root)).unwrap();
            let mut out: Vec<(String, serde_json::Value)> = crate::derive::status_report(&p.script)
                .spikes
                .iter()
                .map(|s| (s.id.clone(), serde_json::to_value(s).unwrap()["decision"].clone()))
                .collect();
            out.sort_by(|x, y| x.0.cmp(&y.0));
            out
        }
        let j = |s: &str| serde_json::json!(s);
        let dir = sample();
        prep_p(dir.path());
        assert_eq!(
            decisions(dir.path()),
            vec![
                ("global-hotkey".into(), j("overdue")),
                ("notify-permission".into(), j("conditional")),
                ("notify-permission-b".into(), j("no_go")),
            ]
        );
        let t = todo(&page(dir.path(), &ServeOptions::new("tok".into())));
        for id in ["global-hotkey", "notify-permission", "notify-permission-b"] {
            assert!(t.contains(&format!("data-spike=\"{id}\"")), "{id} のカードが出る: {t}");
        }

        // つながった人の確認がまだの条件つき可は null（その人の確認に添える）
        let a = sample();
        prep_p(a.path());
        let f = a.path().join("daihon/scenarios/done-notify.md");
        let text = std::fs::read_to_string(&f).unwrap();
        let mut out = Vec::new();
        let mut inside = false;
        for l in text.lines() {
            out.push(l.to_string());
            if l.starts_with("- [manual") && l.contains("s1-c1:") {
                inside = true;
            } else if inside && l.starts_with("  - title:") {
                out.push("  - spike: notify-permission".into());
                inside = false;
            }
        }
        std::fs::write(&f, out.join("\n") + "\n").unwrap();
        let d = decisions(a.path());
        assert_eq!(d[1], ("notify-permission".into(), serde_json::Value::Null), "{d:?}");
        assert_eq!(d[0].1, j("overdue"));
        assert_eq!(d[2].1, j("no_go"));
        let t = todo(&page(a.path(), &ServeOptions::new("tok".into())));
        assert!(!t.contains("data-spike=\"notify-permission\""), "{t}");

        // 今の結果（期限切れなら今の期限）に選び終えたものは null
        let b = sample();
        prep_p(b.path());
        let fd = b.path().join("daihon/state/findings");
        std::fs::write(fd.join("f-20261211-pick-1.json"), r#"{"daihon":2,"id":"f-20261211-pick-1","at":"2026-12-11T09:00:00+09:00","from":"human","kind":"other","summary":"続け方を選んだ","spike":"notify-permission","choice":"done-notify を見送る","spike_result":"2026-12-01T15:00:00+09:00"}"#).unwrap();
        std::fs::write(fd.join("f-20261211-pick-2.json"), r#"{"daihon":2,"id":"f-20261211-pick-2","at":"2026-12-11T09:01:00+09:00","from":"human","kind":"other","summary":"期限を延ばす","spike":"global-hotkey","choice":"期限を延ばす","spike_result":"deadline:2000-01-01"}"#).unwrap();
        let d = decisions(b.path());
        assert_eq!(d[0].1, serde_json::Value::Null, "{d:?}");
        assert_eq!(d[1].1, serde_json::Value::Null, "{d:?}");
        assert_eq!(d[2].1, j("no_go"));
        let t = todo(&page(b.path(), &ServeOptions::new("tok".into())));
        assert!(!t.contains("data-spike=\"global-hotkey\"") && !t.contains("data-spike=\"notify-permission\""), "{t}");
        assert!(t.contains("data-spike=\"notify-permission-b\""), "{t}");
    }

    #[test]
    fn choosing_a_finding_option_places_a_human_finding() {
        let dir = sample();
        let root = dir.path();
        let opts = ServeOptions::new("tok".into());
        let content = snapshot(&root.join("daihon/scenarios"));
        let before = findings(root);
        let choice = "要件 r2 の「git のリポジトリを通して届く」を満たす置き場所をシナリオに書き、仮想のスクリプトも既定の置き場所で試す";
        let (code, v) =
            post(root, &opts, &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "option"), ("choice", choice)]);
        assert_eq!(code, 200, "{v}");
        assert!(v["undo"].as_str().is_some_and(|u| !u.is_empty()), "{v}");
        let f = new_finding(root, &before);
        assert_eq!(f["from"], "human");
        assert_eq!(f["choice"], choice);
        assert_eq!(f["answers"], STUCK);
        assert_eq!(snapshot(&root.join("daihon/scenarios")), content);
        assert!(!todo(&page(root, &opts)).contains(STUCK), "選んだ詰まりの知らせはもう出ない");
        // 今の判断に無い選択肢は断る
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "option"), ("choice", "でたらめ")]);
        assert_eq!(code, 400);
    }

    #[test]
    fn a_choice_the_finding_offers_is_a_button_and_can_be_picked() {
        let dir = sample();
        let root = dir.path();
        // 写した先の発見に、判断のカードに足す選択肢（`choices`）を持たせる。
        let file = root.join("daihon/state/findings").join(format!("{STUCK}.json"));
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        v["choices"] = serde_json::json!([{
            "label": "修正ループの順番待ちに戻す",
            "hint": "このシナリオを修正ループの順番待ちに戻す（台本は変わらない）",
            "suggestion": "Kantoku が順番待ちに戻す"
        }]);
        std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let opts = ServeOptions::new("tok".into());
        let t = todo(&page(root, &opts));
        assert!(
            t.contains(&format!(
                "data-finding=\"{STUCK}\" data-pick=\"option\" data-choice=\"修正ループの順番待ちに戻す\"><span class=\"choice-label\">修正ループの順番待ちに戻す</span><span class=\"choice-hint\">このシナリオを修正ループの順番待ちに戻す（台本は変わらない）</span>"
            )),
            "{t}"
        );
        let content = snapshot(&root.join("daihon/scenarios"));
        let before = findings(root);
        let (code, v) = post(
            root,
            &opts,
            &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "option"), ("choice", "修正ループの順番待ちに戻す")],
        );
        assert_eq!(code, 200, "{v}");
        let f = new_finding(root, &before);
        assert_eq!(f["from"], "human");
        assert_eq!(f["choice"], "修正ループの順番待ちに戻す");
        assert_eq!(f["answers"], STUCK);
        assert_eq!(f["suggestion"], "Kantoku が順番待ちに戻す");
        assert_eq!(snapshot(&root.join("daihon/scenarios")), content);
        assert!(!todo(&page(root, &opts)).contains(STUCK), "選んだ詰まりの知らせはもう出ない");
    }

    /// 「あなたがやること」の、`id` を含むカード。
    fn card_of(t: &str, id: &str) -> String {
        t.split("<div class=\"task\"").find(|c| c.contains(id)).unwrap_or_default().to_string()
    }

    #[test]
    fn a_daemon_decision_card_reads_as_a_decision_not_as_stuck() {
        let dir = sample();
        let root = dir.path();
        let file = root.join("daihon/state/findings").join(format!("{STUCK}.json"));
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("suggestion");
        v["choices"] = serde_json::json!([
            {"label": "dev に入れる", "hint": "残したブランチを dev に入れる"},
            {"label": "このシナリオを止める", "hint": "入れずに、このシナリオを回さない"}
        ]);
        v["kantoku_auto_fix_decision"] = serde_json::json!({"scenario": "session-handoff", "branch": "auto-fix/session-handoff"});
        std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let opts = ServeOptions::new("tok".into());
        let c = card_of(&todo(&page(root, &opts)), STUCK);
        assert!(c.contains("デーモンの判断待ち：session-handoff"), "{c}");
        assert!(c.contains("auto-fix/session-handoff"), "{c}");
        assert!(c.contains("デーモンが次に見るときに反映します"), "{c}");
        assert!(c.contains("data-choice=\"dev に入れる\""), "{c}");
        assert!(c.contains("data-choice=\"このシナリオを止める\""), "{c}");
        for w in ["詰まりの知らせ", "次の Sakka の回が台本に書きます", "Sakka と相談する", "data-pick=\"consult\""] {
            assert!(!c.contains(w), "{w}: {c}");
        }
        // 相談は選べない。選んだときに置く発見の形（choice・answers）は今までどおり。
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "consult")]);
        assert_eq!(code, 400);
        let before = findings(root);
        let (code, res) =
            post(root, &opts, &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "option"), ("choice", "dev に入れる")]);
        assert_eq!(code, 200, "{res}");
        assert!(res.to_string().contains("デーモンが次に見るときに反映します"), "{res}");
        let f = new_finding(root, &before);
        assert_eq!(f["from"], "human");
        assert_eq!(f["choice"], "dev に入れる");
        assert_eq!(f["answers"], STUCK);
    }

    #[test]
    fn consulting_on_a_spike_keeps_the_spike_and_validates() {
        let dir = sample();
        let root = dir.path();
        let opts = ServeOptions::new("tok".into());
        let spike_file = root.join("daihon/state/spikes/notify-permission.json");
        let spike_before = std::fs::read(&spike_file).unwrap();
        let before = findings(root);
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "choose"), ("spike", "notify-permission"), ("pick", "consult")]);
        assert_eq!(code, 200, "{v}");
        let f = new_finding(root, &before);
        assert_eq!(f["from"], "human");
        assert_eq!(f["spike"], "notify-permission");
        assert_eq!(std::fs::read(&spike_file).unwrap(), spike_before);
        assert!(!todo(&page(root, &opts)).contains("notify-permission"));
        let p = Project::open(root).unwrap();
        let errors: Vec<_> = crate::validate::validate_v2(&p.script)
            .into_iter()
            .filter(|i| i.severity == crate::issue::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn undo_restores_approval_and_check() {
        let dir = sample();
        let root = dir.path();
        let opts = ServeOptions::new("tok".into());
        let approvals = root.join("daihon/state/approvals.json");
        let a_before = std::fs::read(&approvals).unwrap();
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "approve"), ("persona", "two-machine-dev")]);
        assert_eq!(code, 200);
        assert!(v["message"].as_str().is_some());
        let undo = v["undo"].as_str().unwrap().to_string();
        let (code, _) = post(root, &opts, &[("token", "wrong"), ("do", "undo"), ("undo", &undo)]);
        assert_eq!(code, 403);
        assert_ne!(std::fs::read(&approvals).unwrap(), a_before, "違う合言葉では戻さない");
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", &undo)]);
        assert_eq!(code, 200, "{v}");
        assert_eq!(std::fs::read(&approvals).unwrap(), a_before);
        // 同じ印で 2 回は取り消せない
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", &undo)]);
        assert_eq!(code, 400);

        let dn = root.join("daihon/state/scenarios/done-notify.json");
        let dn_before = std::fs::read(&dn).unwrap();
        let (code, v) =
            post(root, &opts, &[("token", "tok"), ("do", "fail"), ("scenario", "done-notify"), ("check", "s2-c2"), ("reason", "押しまちがい")]);
        assert_eq!(code, 200, "{v}");
        let undo = v["undo"].as_str().unwrap().to_string();
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", &undo)]);
        assert_eq!(code, 200);
        assert_eq!(std::fs::read(&dn).unwrap(), dn_before);
    }

    #[test]
    fn undo_removes_untriaged_findings_and_brings_back_the_card() {
        let dir = sample();
        let root = dir.path();
        let opts = ServeOptions::new("tok".into());
        let (code, _) = post(
            root,
            &opts,
            &[("token", "tok"), ("do", "fail"), ("scenario", "done-notify"), ("check", "s1-c1"), ("reason", "許可の確認が出なかった")],
        );
        assert_eq!(code, 200);
        let listed = findings(root);
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "redo"), ("scenario", "done-notify"), ("check", "s1-c1")]);
        assert_eq!(code, 200, "{v}");
        assert_eq!(findings(root).len(), listed.len() + 1);
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", v["undo"].as_str().unwrap())]);
        assert_eq!(code, 200);
        assert_eq!(findings(root), listed);

        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "consult")]);
        assert_eq!(code, 200, "{v}");
        assert_eq!(findings(root).len(), listed.len() + 1);
        assert!(!todo(&page(root, &opts)).contains(STUCK));
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", v["undo"].as_str().unwrap())]);
        assert_eq!(code, 200);
        assert_eq!(findings(root), listed);
        assert!(todo(&page(root, &opts)).contains(STUCK), "取り消すと詰まりの知らせがまた出る");
    }

    #[test]
    fn undo_refuses_triaged_findings() {
        let dir = sample();
        let root = dir.path();
        let opts = ServeOptions::new("tok".into());
        let before = findings(root);
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "choose"), ("finding", STUCK), ("pick", "consult")]);
        assert_eq!(code, 200, "{v}");
        let f = new_finding(root, &before);
        let triage = root.join("daihon/triage.md");
        let mut text = std::fs::read_to_string(&triage).unwrap_or_else(|_| "# 発見の仕分け\n\n".into());
        text.push_str(&format!("- `{}` [declined]: 試し\n", f["id"].as_str().unwrap()));
        std::fs::write(&triage, text).unwrap();
        let (code, _) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", v["undo"].as_str().unwrap())]);
        assert_eq!(code, 400);
        assert_eq!(findings(root).len(), before.len() + 1);
    }

    #[test]
    fn one_undo_restores_check_foundation_and_spike() {
        let dir = sample();
        let root = dir.path();
        let opts = ServeOptions::new("tok".into());
        // real-check-once の s6-c4 と同じ準備: s1-c1 の記録を消し、条件つき可の先行調査 notify-permission につなぐ
        let dn = root.join("daihon/state/scenarios/done-notify.json");
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&dn).unwrap()).unwrap();
        v["checks"].as_object_mut().unwrap().remove("s1-c1");
        std::fs::write(&dn, crate::state::to_json_string(&v)).unwrap();
        let md = root.join("daihon/scenarios/done-notify.md");
        let text = std::fs::read_to_string(&md).unwrap();
        let mut out = String::new();
        let mut hit = false;
        let mut lines = text.lines().peekable();
        while let Some(l) = lines.next() {
            out.push_str(l);
            out.push('\n');
            if l.contains("[foundation] s1-c1:") && lines.peek() == Some(&"  - covers: r1") {
                out.push_str(lines.next().unwrap());
                out.push('\n');
                out.push_str("  - spike: notify-permission\n");
                hit = true;
            }
        }
        assert!(hit, "見本の done-notify の s1-c1 の形が変わった");
        std::fs::write(&md, out).unwrap();
        let sums = state_sums(root);
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "pass"), ("scenario", "done-notify"), ("check", "s1-c1")]);
        assert_eq!(code, 200, "{v}");
        assert_ne!(state_sums(root), sums);
        let (code, v) = post(root, &opts, &[("token", "tok"), ("do", "undo"), ("undo", v["undo"].as_str().unwrap())]);
        assert_eq!(code, 200, "{v}");
        assert_eq!(state_sums(root), sums);
    }
}
