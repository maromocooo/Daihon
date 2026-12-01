use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_CONFIG_FILE: &str = ".daihon.toml";

/// The part of `.daihon.toml` the CLI reads for v1 scripts (`script_dir` for v2 is read by
/// daihon-core).
///
/// Keys written by older versions (`[agents]`, `[watcher]`, `[drift]`, `[environment]`,
/// `[loop_policy]`, `[notify]`) belong to Kantoku now; they are ignored here, never an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessConfig {
    pub scenarios_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            scenarios_dir: PathBuf::from("scenarios"),
            state_dir: PathBuf::from(".daihon"),
        }
    }
}

impl HarnessConfig {
    /// Loads `.daihon.toml` from `dir` if present, otherwise returns defaults.
    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let path = dir.join(DEFAULT_CONFIG_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(&path)
            .with_context(|| format!("設定ファイルを読み込めません: {}", path.display()))?;
        let config: Self = toml::from_str(&content)
            .with_context(|| format!("設定ファイルの構文エラー: {}", path.display()))?;
        Ok(config)
    }

    pub fn resolve_scenarios_dir(&self, base_dir: &Path, cli_override: Option<&Path>) -> PathBuf {
        match cli_override {
            Some(p) if p.is_absolute() => p.to_path_buf(),
            Some(p) => base_dir.join(p),
            None if self.scenarios_dir.is_absolute() => self.scenarios_dir.clone(),
            None => base_dir.join(&self.scenarios_dir),
        }
    }

    pub fn resolve_state_dir(&self, base_dir: &Path) -> PathBuf {
        if self.state_dir.is_absolute() {
            self.state_dir.clone()
        } else {
            base_dir.join(&self.state_dir)
        }
    }

    /// The `.daihon.toml` written by `daihon init`.
    pub fn render_init_toml() -> String {
        r#"# Daihon の設定ファイル（台本の置き場所）
scenarios_dir = "scenarios"
state_dir = ".daihon"

# 見張り・修正ループ・通知・エージェントの設定は Kantoku 側にあります（`kantoku watch --help`）。
# 以前の版が書いた [agents]・[watcher]・[notify]・[loop_policy] などのキーは読み飛ばします。
"#
        .to_string()
    }
}
