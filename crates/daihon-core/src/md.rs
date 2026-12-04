//! Markdown の front matter と `## ` 見出しの切り分け。

use serde_json::{Map, Value};

/// front matter を切り分けた結果。行番号は 1 始まり。
pub(crate) struct Doc<'a> {
    /// 先頭が `---` だったか。
    pub has_front_matter: bool,
    /// YAML として読めたマッピング。
    pub front_matter: Option<Map<String, Value>>,
    /// front matter の生の行（`---` を除く）。
    pub raw_front_matter: Vec<&'a str>,
    /// YAML の構文エラー（あれば）。
    pub yaml_error: Option<String>,
    /// 本文の行（行番号つき）。
    pub body: Vec<(usize, &'a str)>,
}

pub(crate) fn split_doc(text: &str) -> Doc<'_> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut doc = Doc {
        has_front_matter: false,
        front_matter: None,
        raw_front_matter: Vec::new(),
        yaml_error: None,
        body: Vec::new(),
    };
    let mut body_start = 0;
    if lines.first().map(|l| l.trim()) == Some("---")
        && let Some(close) = lines.iter().skip(1).position(|l| l.trim() == "---").map(|i| i + 1)
    {
        doc.has_front_matter = true;
        doc.raw_front_matter = lines[1..close].to_vec();
        let raw = doc.raw_front_matter.join("\n");
        if raw.trim().is_empty() {
            doc.front_matter = Some(Map::new());
        } else {
            match serde_norway::from_str::<serde_norway::Value>(&raw) {
                Ok(v) => match serde_json::to_value(&v) {
                    Ok(Value::Object(m)) => doc.front_matter = Some(m),
                    Ok(_) => doc.yaml_error = Some("front matter はキーと値のマッピングである必要があります".into()),
                    Err(e) => doc.yaml_error = Some(format!("{e}")),
                },
                Err(e) => doc.yaml_error = Some(format!("{e}")),
            }
        }
        body_start = close + 1;
    }
    doc.body = lines
        .iter()
        .enumerate()
        .skip(body_start)
        .map(|(i, l)| (i + 1, *l))
        .collect();
    // 末尾の改行で生まれる空行は除く。
    if doc.body.last().is_some_and(|(_, l)| l.is_empty()) {
        doc.body.pop();
    }
    doc
}

/// `## ` 見出しで区切った区画。
pub(crate) struct Section<'a> {
    pub title: String,
    pub line: usize,
    pub lines: Vec<(usize, &'a str)>,
}

impl Section<'_> {
    /// 本文（前後の空行を除く）。
    pub fn text(&self) -> String {
        crate::common::norm_block(&self.lines.iter().map(|(_, l)| *l).collect::<Vec<_>>().join("\n"))
    }
}

/// 本文を `## ` 見出しで区切る（コードフェンスの中の見出しは数えない）。最初の見出しより前は `preamble`。
pub(crate) fn sections<'a>(body: &[(usize, &'a str)]) -> (Vec<(usize, &'a str)>, Vec<Section<'a>>) {
    let mut preamble = Vec::new();
    let mut out: Vec<Section<'a>> = Vec::new();
    let mut in_fence = false;
    for &(no, line) in body {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && let Some(title) = line.strip_prefix("## ") {
            out.push(Section { title: title.trim().to_string(), line: no, lines: Vec::new() });
            continue;
        }
        match out.last_mut() {
            Some(s) => s.lines.push((no, line)),
            None => preamble.push((no, line)),
        }
    }
    (preamble, out)
}

/// front matter の文字列の値。
pub(crate) fn fm_str(map: &Map<String, Value>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

/// front matter の文字列の並び（文字列でない要素があれば `Err`）。
pub(crate) fn fm_str_list(map: &Map<String, Value>, key: &str) -> Result<Vec<String>, ()> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| match v {
                Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
                _ => Err(()),
            })
            .collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(vec![s.clone()]),
        _ => Err(()),
    }
}

/// 行の前のインデント（半角空白・タブ）を除いた残りと、インデントがあったか。
pub(crate) fn dedent(line: &str) -> (bool, &str) {
    let trimmed = line.trim_start_matches([' ', '\t']);
    (trimmed.len() != line.len(), trimmed)
}

/// `- key: value` の補助行を読む。
pub(crate) fn parse_subline(rest: &str) -> Option<(&str, &str)> {
    let item = rest.strip_prefix("- ")?;
    let (key, value) = item.split_once(':')?;
    let key = key.trim();
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'-') {
        return None;
    }
    Some((key, value.trim()))
}

/// `,` 区切りの並び（空の要素があれば `Err`）。
pub(crate) fn split_list(value: &str) -> Result<Vec<String>, ()> {
    if value.trim().is_empty() {
        return Err(());
    }
    value
        .split(',')
        .map(|s| {
            let s = s.trim();
            if s.is_empty() { Err(()) } else { Ok(s.to_string()) }
        })
        .collect()
}
