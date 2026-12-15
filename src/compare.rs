use crate::config::Config;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct CompareInput {
    pub actual_dir: PathBuf,
    pub expected_dir: PathBuf,
    pub diff_dir: PathBuf,
    pub json: PathBuf,
    pub report: PathBuf,
    pub url_prefix: String,
    pub threshold_pixel: Option<u64>,
    pub threshold_rate: f64,
    pub matching_threshold: f64,
    pub enable_antialias: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareOutput {
    #[serde(default)]
    pub passed_items: Vec<String>,
    #[serde(default)]
    pub failed_items: Vec<String>,
    #[serde(default)]
    pub new_items: Vec<String>,
    #[serde(default)]
    pub deleted_items: Vec<String>,
    #[serde(default)]
    pub expected_items: Vec<String>,
    #[serde(default)]
    pub actual_items: Vec<String>,
    #[serde(default)]
    pub diff_items: Vec<String>,
    pub actual_dir: Option<String>,
    pub expected_dir: Option<String>,
    pub diff_dir: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ComparePaths {
    pub actual: PathBuf,
    pub expected: PathBuf,
    pub diff: PathBuf,
    /// Directory for the comparison artifact JSON and HTML.
    pub report_dir: PathBuf,
}

impl CompareInput {
    pub fn from_config(config: &Config, paths: &ComparePaths) -> Self {
        Self {
            actual_dir: paths.actual.clone(),
            expected_dir: paths.expected.clone(),
            diff_dir: paths.diff.clone(),
            json: paths.report_dir.join("reg.json"),
            report: paths.report_dir.join("report.html"),
            url_prefix: String::new(),
            threshold_pixel: config.threshold_pixel,
            threshold_rate: config.threshold_rate,
            matching_threshold: config.matching_threshold,
            enable_antialias: config.enable_antialias,
        }
    }
}

pub fn run_compare(input: &CompareInput) -> Result<CompareOutput> {
    crate::sandbox::run(input)
}

/// 互換性チェック用: 既存 reg.json を読んで CompareOutput にデコードする。
pub fn read_reg_json(path: &std::path::Path) -> Result<CompareOutput> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read reg.json at {}", path.display()))?;
    let parsed: CompareOutput = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse reg.json at {}", path.display()))?;
    Ok(parsed)
}

/// Run the synchronous comparison without blocking the async runtime.
pub async fn compare(config: &Config, paths: ComparePaths) -> Result<CompareOutput> {
    let input = CompareInput::from_config(config, &paths);
    tokio::task::spawn_blocking(move || run_compare(&input))
        .await
        .context("compare worker join")?
}
