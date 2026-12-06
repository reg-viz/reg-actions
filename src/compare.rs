use crate::config::Config;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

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
    pub concurrency: u32,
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
            concurrency: 2,
        }
    }
}

pub fn run_compare(input: &CompareInput) -> Result<CompareOutput> {
    let format = if requires_png_diff(&input.actual_dir, &input.expected_dir)? {
        reg_core::DiffImageFormat::Png
    } else {
        reg_core::DiffImageFormat::Webp
    };
    let result = reg_core::run(
        &input.actual_dir,
        &input.expected_dir,
        &input.diff_dir,
        reg_core::Options {
            report: Some(&input.report),
            json: Some(&input.json),
            url_prefix: if input.url_prefix.is_empty() {
                None
            } else {
                Some(url::Url::parse(&input.url_prefix)?)
            },
            matching_threshold: Some(input.matching_threshold as f32),
            threshold_rate: Some(input.threshold_rate as f32),
            threshold_pixel: input.threshold_pixel,
            concurrency: Some(input.concurrency as usize),
            enable_antialias: Some(input.enable_antialias),
            diff_image_format: Some(format),
            ..Default::default()
        },
    )
    .context("compare images with reg_core")?;
    serde_json::from_value(serde_json::to_value(result)?).context("build comparison output")
}

fn requires_png_diff(actual: &Path, expected: &Path) -> Result<bool> {
    const WEBP_MAX_DIMENSION: u32 = 16_383;
    for entry in fs::read_dir(actual)? {
        let entry = entry?;
        let actual_path = entry.path();
        let expected_path = expected.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() && expected_path.is_dir() {
            if requires_png_diff(&actual_path, &expected_path)? {
                return Ok(true);
            }
        } else if kind.is_file()
            && expected_path.is_file()
            && [&actual_path, &expected_path].into_iter().any(|path| {
                image::image_dimensions(path).is_ok_and(|(width, height)| {
                    width > WEBP_MAX_DIMENSION || height > WEBP_MAX_DIMENSION
                })
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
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
