//! 共通の約束（仕様 11 章）: id の形、正規化とハッシュ、日時、操作と期待の区切り、書き込み。

use std::fs;
use std::io;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::script::Mode;

/// `^[a-z0-9]+(-[a-z0-9]+)*$`（プロジェクト・シナリオ・ペルソナ・先行調査・発見の id）。
pub fn is_kebab_id(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]*$`（チェック・要件・合格条件・通し稽古の id）。
pub fn is_local_id(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphanumeric() => {
            bytes.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }
        _ => false,
    }
}

/// `norm_block`: CRLF/CR → LF、各行末の空白を除く、先頭と末尾の空行を除く。
pub fn norm_block(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches([' ', '\t'])).collect();
    let start = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.is_empty()).map_or(start, |i| i + 1);
    lines[start..end].join("\n")
}

fn is_norm_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{3000}')
}

/// `norm_inline`: 前後の空白を除き、連続する空白を半角空白 1 つにする。
pub fn norm_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if is_norm_space(c) {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    out
}

/// `sha256:` + 小文字 16 進。
pub fn sha256_tagged(canonical: &str) -> String {
    let digest = Sha256::digest(canonical.as_bytes());
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// チェックの定義ハッシュ（11.7）。
pub fn check_def_hash(mode: Mode, reasons: &[String], foundation: bool, operation: &str, expect: &str) -> String {
    check_def_hash_with(mode, reasons, foundation, operation, expect, &[], None)
}

/// チェックの定義ハッシュ（11.7）。人の確認に補助行 `steps:`・`ok:` があるときだけ、正準文字列に
/// `steps: <すること（` | ` でつなぐ）>` と `ok: <こうなれば OK>` の行を足す（書いた補助行の分だけ）。
/// 書いていないチェックと自動の確認の正準文字列は今までと同じなので、ハッシュは変わらない。
/// 補助行 `title:` は見た目だけなので入れない。
pub fn check_def_hash_with(
    mode: Mode,
    reasons: &[String],
    foundation: bool,
    operation: &str,
    expect: &str,
    steps: &[String],
    ok: Option<&str>,
) -> String {
    let mut sorted: Vec<&str> = reasons.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let mut lines = vec![
        "daihon-check/2".to_string(),
        format!("mode: {}", mode.as_str()),
        format!("human: {}", sorted.join(",")),
        format!("foundation: {foundation}"),
        format!("operation: {}", norm_inline(operation)),
        format!("expect: {}", norm_inline(expect)),
    ];
    if mode == Mode::Manual {
        if !steps.is_empty() {
            let joined: Vec<String> = steps.iter().map(|s| norm_inline(s)).collect();
            lines.push(format!("steps: {}", joined.join(" | ")));
        }
        if let Some(ok) = ok {
            lines.push(format!("ok: {}", norm_inline(ok)));
        }
    }
    sha256_tagged(&lines.join("\n"))
}

/// 先行調査の定義ハッシュ（11.7）。
pub fn spike_def_hash(question: &str, criteria: &[(String, String)]) -> String {
    let mut lines = vec!["daihon-spike/2".to_string(), format!("question: {}", norm_inline(question))];
    for (id, text) in criteria {
        lines.push(format!("criterion {id}: {}", norm_inline(text)));
    }
    sha256_tagged(&lines.join("\n"))
}

/// ペルソナのハッシュ（ファイル全体の `norm_block`）。
pub fn persona_hash(file_text: &str) -> String {
    sha256_tagged(&norm_block(file_text))
}

/// シナリオの目的のハッシュ（通し稽古用）。
pub fn purpose_hash(summary: &str, personas: &[String], overview: &str) -> String {
    let canonical = [
        "daihon-purpose/2".to_string(),
        format!("summary: {}", norm_inline(summary)),
        format!("personas: {}", personas.join(",")),
        format!("overview: {}", norm_inline(overview)),
    ]
    .join("\n");
    sha256_tagged(&canonical)
}

/// 操作と期待の区切りの判定結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowError {
    /// 対になっていないバッククォート。
    UnpairedBacktick,
    /// コードの外の区切りの数が 1 ではない。
    Count(usize),
    /// 操作か期待が空。
    EmptySide,
}

/// インラインコードの範囲（文字の位置）。n 個の連続した `` ` `` から、次のちょうど n 個の連続した `` ` `` まで。
/// 閉じていないバッククォートがあれば `Err`。
fn code_spans(chars: &[(usize, char)]) -> Result<Vec<(usize, usize)>, ArrowError> {
    let run_len = |from: usize| chars[from..].iter().take_while(|c| c.1 == '`').count();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1 != '`' {
            i += 1;
            continue;
        }
        let run = run_len(i);
        let mut j = i + run;
        let mut closed = None;
        while j < chars.len() {
            if chars[j].1 == '`' {
                let r2 = run_len(j);
                if r2 == run {
                    closed = Some(j + r2);
                    break;
                }
                j += r2;
            } else {
                j += 1;
            }
        }
        let end = closed.ok_or(ArrowError::UnpairedBacktick)?;
        spans.push((i, end));
        i = end;
    }
    Ok(spans)
}

/// コードの外にある区切り（`→`、または前後に空白のある `->`）の位置と長さ（バイト）。
fn arrow_positions(text: &str) -> Result<Vec<(usize, usize)>, ArrowError> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let spans = code_spans(&chars)?;
    let in_code = |idx: usize| spans.iter().any(|(a, b)| idx >= *a && idx < *b);
    let mut seps = Vec::new();
    for (idx, &(pos, c)) in chars.iter().enumerate() {
        if in_code(idx) {
            continue;
        }
        if c == '\u{2192}' {
            seps.push((pos, c.len_utf8()));
        } else if c == '-'
            && chars.get(idx + 1).map(|x| x.1) == Some('>')
            && idx > 0
            && chars[idx - 1].1.is_whitespace()
            && chars.get(idx + 2).is_some_and(|x| x.1.is_whitespace())
        {
            seps.push((pos, 2));
        }
    }
    Ok(seps)
}

/// チェックの本文を操作と期待に分ける（15.6）。
pub fn split_arrow(text: &str) -> Result<(String, String), ArrowError> {
    let seps = arrow_positions(text)?;
    if seps.len() != 1 {
        return Err(ArrowError::Count(seps.len()));
    }
    let (pos, len) = seps[0];
    let op = text[..pos].trim();
    let ex = text[pos + len..].trim();
    if op.is_empty() || ex.is_empty() {
        return Err(ArrowError::EmptySide);
    }
    Ok((op.to_string(), ex.to_string()))
}

/// v1 の説明など、区切りが必須でない本文の操作と期待（区切りがなければ操作は空、期待が全文）。
pub fn split_arrow_lenient(text: &str) -> (String, String) {
    match split_arrow(text) {
        Ok(pair) => pair,
        Err(_) => (String::new(), text.trim().to_string()),
    }
}

/// インラインコードを除いた本文（閉じていないバッククォートの後ろはそのまま残す）。
pub fn strip_code_spans(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let spans = match code_spans(&chars) {
        Ok(s) => s,
        Err(_) => return text.to_string(),
    };
    let mut out = String::with_capacity(text.len());
    let mut idx = 0;
    for (a, b) in spans {
        out.extend(chars[idx..a].iter().map(|c| c.1));
        out.push(' ');
        idx = b;
    }
    out.extend(chars[idx..].iter().map(|c| c.1));
    out
}

/// インラインコードを含むか。
pub fn has_code_span(text: &str) -> bool {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    code_spans(&chars).is_ok_and(|s| !s.is_empty())
}

/// RFC 3339（時差つき）か。
pub fn is_rfc3339(s: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(s).is_ok()
}

/// `YYYY-MM-DD` か。
pub fn is_date(s: &str) -> bool {
    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/// 現在の日時（現地時刻、秒まで、時差つき）。
pub fn now_rfc3339() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// 同じディレクトリの一時ファイルに書いてから名前を変えて置き換える（18.1）。
pub fn atomic_write(path: &Path, contents: &str) -> io::Result<()> {
    atomic_write_bytes(path, contents.as_bytes())
}

/// [`atomic_write`] のバイト列版。
pub fn atomic_write_bytes(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    fs::write(&tmp, contents)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

/// `/` 区切りの相対パスをつなぐ。
pub fn join_rel(base: &str, rest: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.is_empty() || base == "." {
        rest.to_string()
    } else {
        format!("{base}/{rest}")
    }
}

/// 文字数（Unicode のスカラー値の数）。
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert!(is_kebab_id("session-start"));
        assert!(!is_kebab_id("Session"));
        assert!(!is_kebab_id("a--b"));
        assert!(is_local_id("s1-c1"));
        assert!(is_local_id("R_1"));
        assert!(!is_local_id("-x"));
    }

    #[test]
    fn normalization() {
        assert_eq!(norm_block("\r\n\nA  \r\nB\t\n\n"), "A\nB");
        assert_eq!(norm_inline("  a \t b\u{3000}\n c  "), "a b c");
        assert_eq!(norm_inline(""), "");
    }

    #[test]
    fn arrows() {
        assert_eq!(
            split_arrow("`a -> b` を実行する → `c` が出る").unwrap(),
            ("`a -> b` を実行する".to_string(), "`c` が出る".to_string())
        );
        assert_eq!(split_arrow("実行する→出る").unwrap().1, "出る");
        assert_eq!(split_arrow("x -> y").unwrap().0, "x");
        assert_eq!(split_arrow("x->y"), Err(ArrowError::Count(0)));
        assert_eq!(split_arrow("a → b → c"), Err(ArrowError::Count(2)));
        assert_eq!(split_arrow("→ b"), Err(ArrowError::EmptySide));
        assert_eq!(split_arrow("`a → b"), Err(ArrowError::UnpairedBacktick));
        // 二重のバッククォートの中には `` ` `` と矢印を書ける。
        assert_eq!(
            split_arrow("``echo `a -> b` →`` を実行する → 出る").unwrap(),
            ("``echo `a -> b` →`` を実行する".to_string(), "出る".to_string())
        );
        assert_eq!(strip_code_spans("x `a` y ``b`c`` z"), "x   y   z");
    }

    #[test]
    fn spec_example_check_hash_is_stable() {
        let h = check_def_hash(Mode::Auto, &[], false, "`sample-cli list` を実行する", "出力に `demo` がある");
        assert!(h.starts_with("sha256:") && h.len() == 71);
    }
}
