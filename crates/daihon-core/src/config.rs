//! `.daihon.toml` のうち、台本の場所に関わるキーだけを読む（仕様 9.1）。

use serde::Deserialize;

use crate::source::ScriptSource;

pub const CONFIG_FILE: &str = ".daihon.toml";
pub const DEFAULT_SCRIPT_DIR: &str = "daihon";
pub const DEFAULT_SCENARIOS_DIR: &str = "scenarios";
pub const DEFAULT_STATE_DIR: &str = ".daihon";

/// 台本の場所の設定。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CoreConfig {
    /// v2 の台本ディレクトリ（ルートからの相対パス。入れ子でもよい）。
    pub script_dir: String,
    /// v1 のシナリオの置き場所。
    pub scenarios_dir: String,
    /// 実行時ディレクトリ（v2 の `state/` ではない）。
    pub state_dir: String,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            script_dir: DEFAULT_SCRIPT_DIR.to_string(),
            scenarios_dir: DEFAULT_SCENARIOS_DIR.to_string(),
            state_dir: DEFAULT_STATE_DIR.to_string(),
        }
    }
}

fn clean(dir: &str) -> String {
    let d = dir.trim().trim_start_matches("./").trim_end_matches('/');
    if d.is_empty() { ".".to_string() } else { d.to_string() }
}

impl CoreConfig {
    /// `.daihon.toml` の中身から読む。ほかのキー（エージェントの設定など）は無視する。
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut cfg: CoreConfig = toml::from_str(text).map_err(|e| format!("{e}"))?;
        cfg.script_dir = clean(&cfg.script_dir);
        cfg.scenarios_dir = clean(&cfg.scenarios_dir);
        cfg.state_dir = clean(&cfg.state_dir);
        Ok(cfg)
    }

    /// 読み出し元のルートから読む。ファイルがない・読めないときは既定値。
    pub fn load(source: &dyn ScriptSource) -> Self {
        source
            .read(CONFIG_FILE)
            .and_then(|t| Self::parse(&t).ok())
            .unwrap_or_default()
    }
}
