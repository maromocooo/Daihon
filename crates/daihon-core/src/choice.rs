//! 判断のカードの選択肢（先行調査と詰まりの知らせ）と、オーナーが選んだことを表す発見。
//!
//! - 先行調査（条件つき可・不可・期限切れ）の選択肢: 定義の `## 不可のとき` の各項目、期限切れなら「期限を延ばす」、
//!   いつも「Sakka と相談する」。条件つき可の「可に上げる」はここでは扱わない（記録の口の `spike-go`）。
//! - 詰まりの知らせ（未仕分けの `kind: stuck` の発見）の選択肢: 発見の案（`suggestion`）、発見が持つ選択肢
//!   （定義していないキー `choices`。[`CHOICES_KEY`]）、「Sakka と相談する」。デーモンの判断待ちの目印
//!   （[`AUTO_FIX_DECISION_KEY`]）がある発見は、「Sakka と相談する」を並べない（選んだ結果はデーモンが反映する）。
//!
//! 選ぶと、選んだ選択肢の文と元の先行調査（または発見）の id を持つ発見（`from: human`）が 1 件置かれる（[`choice_finding`]）。
//! 台本の中身は変えない。次の Sakka の回がその発見を拾って台本に書く。同じ先行調査の同じ結果、または同じ発見に、
//! オーナーが選んだ発見があれば、その判断はもう「あなたがやること」に出さない（[`spike_answered`]・[`finding_answered`]）。
//!
//! 選んだことを表す発見の、定義していないキー（18.1 の「定義していないキーは保持する」で残る）:
//! - `choice`: 選んだ選択肢の文
//! - `answers`: 詰まりの知らせに答えたときの、元の発見の id
//! - `spike_result`: 先行調査に答えたときの、答えた結果の印（[`spike_result_key`]）

use crate::script::{Script, Spike};
use crate::state::{Finding, FindingFrom};

/// 「Sakka と相談する」の選択肢の文。
pub const CONSULT_LABEL: &str = "Sakka と相談する";
/// 期限切れの先行調査の「期限を延ばす」の選択肢の文。
pub const EXTEND_LABEL: &str = "期限を延ばす";
/// 先行調査の定義の、不可のときの続け方の節。
pub const IF_NOGO_SECTION: &str = "不可のとき";
/// 発見が持つ、判断のカードに足す選択肢のキー（定義していないキー）。値は
/// `[{"label": "<ボタンの文>", "hint": "<選ぶとどうなるかの 1 行>", "suggestion": "<選んだあとにすること（省略可）>"}]`。
/// 置いた道具（Kantoku など）が、選んだ発見（`choice` が `label`、`answers` が元の発見）を読み返して続ける。
pub const CHOICES_KEY: &str = "choices";
/// デーモンが判断待ちの発見に付ける目印のキー（定義していないキー）。値は
/// `{"scenario": "<シナリオの id>", "branch": "<直しの残っているブランチ>"}`。
/// これがある発見は、詰まりの知らせではなく、デーモンの判断待ち（直しを dev に入れるか）としてカードに出す。
/// 選んだ結果はデーモンが次に見るときに反映するので、「Sakka と相談する」は並べない。
pub const AUTO_FIX_DECISION_KEY: &str = "kantoku_auto_fix_decision";

/// デーモンの判断待ちの目印（[`AUTO_FIX_DECISION_KEY`]）の中身。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoFixDecision {
    /// 目印の `scenario`。無ければ発見の `scenario`。
    pub scenario: Option<String>,
    /// 目印の `branch`（直しの残っているブランチ）。
    pub branch: Option<String>,
}

/// 発見がデーモンの判断待ちの目印を持てば、その中身。目印がオブジェクトでなければ `None`（今までどおり詰まりの知らせ）。
pub fn auto_fix_decision(f: &Finding) -> Option<AutoFixDecision> {
    let mark = f.extra.get(AUTO_FIX_DECISION_KEY)?.as_object()?;
    let text = |k: &str| {
        mark.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string)
    };
    Some(AutoFixDecision { scenario: text("scenario").or_else(|| f.scenario.clone()), branch: text("branch") })
}

/// 選択肢の種類（ボタンの `data-pick`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// 書かれた道（「不可のとき」の項目、発見の案）。
    Option,
    /// 「Sakka と相談する」。
    Consult,
    /// 「期限を延ばす」（期限切れの先行調査だけ）。
    Extend,
}

impl Pick {
    pub fn as_str(self) -> &'static str {
        match self {
            Pick::Option => "option",
            Pick::Consult => "consult",
            Pick::Extend => "extend",
        }
    }

    pub fn parse(s: &str) -> Option<Pick> {
        match s {
            "option" => Some(Pick::Option),
            "consult" => Some(Pick::Consult),
            "extend" => Some(Pick::Extend),
            _ => None,
        }
    }
}

/// 選択肢 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub pick: Pick,
    /// ボタンに出す文（選んだことを表す発見の `choice` にもこの文が入る）。
    pub label: String,
    /// 選ぶとどうなるかの 1 行。
    pub hint: String,
    /// 選んだことを表す発見の `suggestion`（選んだあとにすること）。`None` なら選択肢の種類から決める。
    pub suggestion: Option<String>,
}

/// 何の判断に答えるか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceTarget {
    Spike(String),
    Finding(String),
}

/// 先行調査の定義の `## 不可のとき` の項目（`- ` で始まる行）。
pub fn if_nogo_items(spike: &Spike) -> Vec<String> {
    let Some(text) = spike.sections.get(IF_NOGO_SECTION) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let t = l.trim_start();
            t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// 先行調査の、いま答える結果の印。結果があればその記録の日時（`at`）、無くて期限があれば `deadline:<期限>`。
/// 同じ印に答えた発見があれば、その判断は済んでいる。結果が付き直したり期限が延びたりすれば印が変わり、また判断に出る。
pub fn spike_result_key(script: &Script, id: &str) -> Option<String> {
    if let Some(st) = script.state.spikes.get(id) {
        return Some(st.current.at.clone());
    }
    script.spike(id).and_then(|s| s.deadline.as_deref()).map(|d| format!("deadline:{d}"))
}

/// 先行調査の選択肢。`overdue` なら「期限を延ばす」も並べる。
pub fn spike_choices(script: &Script, id: &str, overdue: bool) -> Vec<Choice> {
    let mut out: Vec<Choice> = script
        .spike(id)
        .map(if_nogo_items)
        .unwrap_or_default()
        .into_iter()
        .map(|label| Choice {
            pick: Pick::Option,
            label,
            hint: "この続け方に決めて、次の Sakka の回で台本に書いてもらう（台本はまだ変わらない）".into(),
            suggestion: None,
        })
        .collect();
    if overdue {
        out.push(Choice {
            pick: Pick::Extend,
            label: EXTEND_LABEL.into(),
            hint: "調べ続けると決めて、新しい期限を次の Sakka の回で決めてもらう".into(),
            suggestion: None,
        });
    }
    out.push(Choice {
        pick: Pick::Consult,
        label: CONSULT_LABEL.into(),
        hint: "ここでは決めず、次の Sakka の回で相談する（相談の打ち方は「くわしく」の中）".into(),
        suggestion: None,
    });
    out
}

/// 詰まりの知らせ（発見）の選択肢。
pub fn finding_choices(f: &Finding) -> Vec<Choice> {
    let mut out = Vec::new();
    if let Some(s) = f.suggestion.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push(Choice {
            pick: Pick::Option,
            label: s.to_string(),
            hint: "この案で進めると決めて、次の Sakka の回で台本に書いてもらう（台本はまだ変わらない）".into(),
            suggestion: None,
        });
    }
    for c in declared_choices(f) {
        if !out.iter().any(|o| o.label == c.label) {
            out.push(c);
        }
    }
    // デーモンの判断待ちは、選んだ結果をデーモンが反映する。Sakka との相談は並べない。
    if auto_fix_decision(f).is_some() {
        return out;
    }
    out.push(Choice {
        pick: Pick::Consult,
        label: CONSULT_LABEL.into(),
        hint: "ここでは決めず、次の Sakka の回で相談する（相談の打ち方は「くわしく」の中）".into(),
        suggestion: None,
    });
    out
}

/// 発見が持つ選択肢（[`CHOICES_KEY`]）。文が空のもの・形の合わないものは除く。
pub fn declared_choices(f: &Finding) -> Vec<Choice> {
    let Some(list) = f.extra.get(CHOICES_KEY).and_then(|v| v.as_array()) else { return Vec::new() };
    let text = |v: &serde_json::Value, k: &str| {
        v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string)
    };
    list.iter()
        .filter_map(|v| {
            let label = text(v, "label")?;
            Some(Choice {
                pick: Pick::Option,
                hint: text(v, "hint").unwrap_or_else(|| "この選択肢で進める".into()),
                suggestion: text(v, "suggestion"),
                label,
            })
        })
        .collect()
}

/// 答えに使える選択肢（台本に今ある判断のものだけ）。
pub fn choices_for(script: &Script, target: &ChoiceTarget) -> Option<Vec<Choice>> {
    match target {
        ChoiceTarget::Spike(id) => {
            script.spike(id)?;
            let view = crate::derive::status_report(script).spikes.into_iter().find(|s| &s.id == id);
            let overdue = view.is_some_and(|v| v.overdue);
            Some(spike_choices(script, id, overdue))
        }
        ChoiceTarget::Finding(id) => script.state.findings.iter().find(|f| &f.id == id).map(finding_choices),
    }
}

fn is_choice(f: &Finding) -> bool {
    f.from == FindingFrom::Human && f.extra.get("choice").and_then(|v| v.as_str()).is_some()
}

/// 発見 `fid` に、オーナーが選んだ発見があるか。
pub fn finding_answered(script: &Script, fid: &str) -> bool {
    script
        .state
        .findings
        .iter()
        .any(|f| is_choice(f) && f.extra.get("answers").and_then(|v| v.as_str()) == Some(fid))
}

/// 先行調査 `id` の今の結果に、オーナーが選んだ発見があるか。
pub fn spike_answered(script: &Script, id: &str) -> bool {
    let Some(key) = spike_result_key(script, id) else { return false };
    script.state.findings.iter().any(|f| {
        is_choice(f)
            && f.spike.as_deref() == Some(id)
            && f.extra.get("spike_result").and_then(|v| v.as_str()) == Some(key.as_str())
    })
}

/// 選んだことを表す発見を作る（id・`at` は呼ぶ側で入れる）。選択肢が今の判断に無ければ `Err`（人に見せる理由）。
pub fn choice_finding(script: &Script, target: &ChoiceTarget, pick: Pick, choice: Option<&str>) -> Result<Finding, String> {
    let choices = choices_for(script, target).ok_or_else(|| match target {
        ChoiceTarget::Spike(id) => format!("先行調査 `{id}` がありません"),
        ChoiceTarget::Finding(id) => format!("発見 `{id}` がありません"),
    })?;
    let picked = choices
        .into_iter()
        .find(|c| c.pick == pick && (pick != Pick::Option || Some(c.label.trim()) == choice.map(str::trim)))
        .ok_or_else(|| "その選択肢は、この判断にはありません（ページを開き直してから押してください）".to_string())?;
    let mut extra = serde_json::Map::new();
    extra.insert("choice".into(), serde_json::Value::String(picked.label.clone()));
    let mut f = Finding {
        daihon: 2,
        id: String::new(),
        at: String::new(),
        from: FindingFrom::Human,
        kind: "other".into(),
        summary: String::new(),
        detail: None,
        suggestion: None,
        scenario: None,
        check: None,
        spike: None,
        persona: None,
        rehearsal: None,
        extra: Default::default(),
    };
    match target {
        ChoiceTarget::Spike(id) => {
            let s = script.spike(id).expect("checked above");
            let key = spike_result_key(script, id).unwrap_or_default();
            extra.insert("spike_result".into(), serde_json::Value::String(key));
            f.spike = Some(id.clone());
            f.summary = match pick {
                Pick::Consult => format!("先行調査 {id} の判断を Sakka と相談したい"),
                _ => format!("先行調査 {id} の判断: {}", picked.label),
            };
            f.detail = Some(format!("問い: {}。ページの判断のカードで「{}」を選んだ", s.question, picked.label));
            f.suggestion = Some(match pick {
                Pick::Option => format!("選んだ続け方「{}」を台本に書く", picked.label),
                Pick::Extend => "先行調査の期限を延ばす（新しい期限をオーナーと決める）".into(),
                Pick::Consult => format!("オーナーと相談して続け方を決める（sakka consult --spike {id}）"),
            });
        }
        ChoiceTarget::Finding(fid) => {
            let orig = script.state.findings.iter().find(|x| &x.id == fid).expect("checked above");
            extra.insert("answers".into(), serde_json::Value::String(fid.clone()));
            f.scenario = orig.scenario.clone();
            f.check = orig.check.clone();
            f.spike = orig.spike.clone();
            f.summary = match pick {
                Pick::Consult => format!("詰まりの知らせ {fid} を Sakka と相談したい"),
                _ => format!("詰まりの知らせ {fid} の判断: {}", picked.label),
            };
            f.detail = Some(format!("元の知らせ: {}。ページの判断のカードで「{}」を選んだ", orig.summary, picked.label));
            f.suggestion = Some(match (pick, &picked.suggestion) {
                (Pick::Consult, _) => format!("オーナーと相談して続け方を決める（sakka consult --finding {fid}）"),
                (_, Some(s)) => s.clone(),
                _ => format!("選んだ案「{}」を台本に書く", picked.label),
            });
        }
    }
    f.extra = extra;
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stuck(extra: serde_json::Value) -> Finding {
        Finding {
            daihon: 2,
            id: "f-1".into(),
            at: "2026-12-06T00:00:00+09:00".into(),
            from: FindingFrom::Watcher,
            kind: "stuck".into(),
            summary: "止まっている".into(),
            detail: None,
            suggestion: Some("案".into()),
            scenario: Some("s".into()),
            check: None,
            spike: None,
            persona: None,
            rehearsal: None,
            extra: serde_json::from_value(extra).unwrap(),
        }
    }

    #[test]
    fn a_finding_can_offer_its_own_choices() {
        let f = stuck(serde_json::json!({
            "choices": [
                {"label": "修正ループの順番待ちに戻す", "hint": "順番待ちに戻る", "suggestion": "Kantoku が順番待ちに戻す"},
                {"label": "  ", "hint": "空は除く"},
                {"hint": "文が無いものは除く"},
                {"label": "案", "hint": "案と同じ文は重ねない"}
            ]
        }));
        let c = finding_choices(&f);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["案", "修正ループの順番待ちに戻す", CONSULT_LABEL]);
        assert_eq!(c[1].pick, Pick::Option);
        assert_eq!(c[1].hint, "順番待ちに戻る");
        assert_eq!(c[1].suggestion.as_deref(), Some("Kantoku が順番待ちに戻す"));
        // 持っていなければ今までどおり。
        assert_eq!(finding_choices(&stuck(serde_json::json!({}))).len(), 2);
    }

    #[test]
    fn a_daemon_decision_has_no_consult_choice() {
        let mut f = stuck(serde_json::json!({
            "choices": [{"label": "dev に入れる", "hint": "残したブランチを dev に入れる"}],
            "kantoku_auto_fix_decision": {"scenario": "x", "branch": "auto-fix/x"}
        }));
        f.suggestion = None;
        let d = auto_fix_decision(&f).expect("目印がある");
        assert_eq!(d.scenario.as_deref(), Some("x"));
        assert_eq!(d.branch.as_deref(), Some("auto-fix/x"));
        let labels: Vec<String> = finding_choices(&f).into_iter().map(|c| c.label).collect();
        assert_eq!(labels, vec!["dev に入れる".to_string()]);
        // 目印がオブジェクトでなければ、今までどおりの詰まりの知らせ。
        assert!(auto_fix_decision(&stuck(serde_json::json!({"kantoku_auto_fix_decision": true}))).is_none());
        assert!(auto_fix_decision(&stuck(serde_json::json!({}))).is_none());
    }
}
