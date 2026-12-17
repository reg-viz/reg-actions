mod options;
use anyhow::{Context, Result};
use std::{fs, path::Path};
fn main() -> Result<()> {
    let input: options::ComparisonOptions =
        serde_json::from_str(&std::env::args().nth(1).context("missing options")?)?;
    let format = if requires_png_diff(Path::new("/1_actual"), Path::new("/2_expected"))? {
        reg_core::DiffImageFormat::Png
    } else {
        reg_core::DiffImageFormat::Webp
    };
    reg_core::run(
        Path::new("/1_actual"),
        Path::new("/2_expected"),
        Path::new("/0_diff"),
        reg_core::Options {
            report: Some(Path::new("/report/report.html")),
            json: Some(Path::new("/report/reg.json")),
            url_prefix: if input.url_prefix.is_empty() {
                None
            } else {
                Some(reg_core::Url::parse(&input.url_prefix)?)
            },
            matching_threshold: Some(input.matching_threshold as f32),
            threshold_rate: Some(input.threshold_rate as f32),
            threshold_pixel: input.threshold_pixel,
            concurrency: Some(if format == reg_core::DiffImageFormat::Png {
                1
            } else {
                2
            }),
            enable_antialias: Some(input.enable_antialias),
            diff_image_format: Some(format),
            ..Default::default()
        },
    )
    .context("compare images with reg_core")?;
    Ok(())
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
