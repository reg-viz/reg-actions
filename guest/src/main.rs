mod options;
use anyhow::{Context, Result};
use std::{fs, path::Path};
fn main() -> Result<()> {
    let input: options::ComparisonOptions =
        serde_json::from_str(&std::env::args().nth(1).context("missing options")?)?;
    let mode = std::env::args().nth(2).context("missing phase")?;
    let actual = Path::new("/1_actual");
    let expected = Path::new("/2_expected");
    let diff = Path::new("/0_diff");
    let plan = "/plan/images.json";
    let images = if mode == "plan" {
        reg_core::find_images(expected, actual)
    } else {
        serde_json::from_slice(&fs::read(plan)?)?
    };
    let targets = images.targets();
    let mut format = reg_core::DiffImageFormat::Webp;
    if mode == "plan" {
        let (output, parallel) = layout(actual, expected, &targets);
        format = output;
        if parallel {
            fs::write(plan, serde_json::to_vec(&images)?)?;
            return Ok(());
        }
    }
    let options = reg_core::Options {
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
        concurrency: Some(1),
        enable_antialias: Some(input.enable_antialias),
        diff_image_format: Some(format),
        ..Default::default()
    };
    if mode == "plan" {
        let results = reg_core::compare_pairs(actual, expected, diff, &options, &targets)?;
        reg_core::finish(actual, expected, diff, options, images, results)?;
    } else if mode == "merge" {
        let mut results = reg_core::Results::default();
        for (index, dir) in ["/left", "/right"].iter().enumerate() {
            let dir = Path::new(dir);
            let status = fs::read(dir.join("status"))?;
            let paths = targets.iter().skip(index).step_by(2);
            anyhow::ensure!(status.len() == paths.len(), "incomplete comparison");
            // Derive paths from the read-only plan, never from worker output.
            for (name, code) in paths.zip(status) {
                match code {
                    b'P' => {
                        results.passed.insert(name.clone());
                    }
                    b'F' => {
                        results.failed.insert(name.clone());
                    }
                    b'D' => {
                        let file = name.with_extension("webp");
                        let target = diff.join(&file);
                        fs::create_dir_all(target.parent().context("missing diff parent")?)?;
                        fs::copy(dir.join("diff").join(&file), target)?;
                        results.failed.insert(name.clone());
                        results.differences.insert(file);
                    }
                    _ => anyhow::bail!("invalid worker status"),
                }
            }
        }
        reg_core::finish(actual, expected, diff, options, images, results)?;
    } else {
        let index = match mode.as_str() {
            "left" => 0,
            "right" => 1,
            _ => anyhow::bail!("invalid comparison phase"),
        };
        let paths: Vec<_> = targets.into_iter().skip(index).step_by(2).collect();
        let results =
            reg_core::compare_pairs(actual, expected, Path::new("/work/diff"), &options, &paths)?;
        let status: Vec<u8> = paths
            .iter()
            .map(|path| {
                if results.passed.contains(path) {
                    b'P'
                } else if results.differences.contains(&path.with_extension("webp")) {
                    b'D'
                } else {
                    b'F'
                }
            })
            .collect();
        fs::write("/work/status", status)?;
    }
    Ok(())
}

// Parallel stores have half the serial memory budget. Use a conservative
// pixel threshold for the expanded canvas, including mismatched dimensions.
fn layout(
    actual: &Path,
    expected: &Path,
    targets: &[std::path::PathBuf],
) -> (reg_core::DiffImageFormat, bool) {
    const WEBP_MAX_DIMENSION: u32 = 16_383;
    const PARALLEL_PIXELS: u64 = 32 * 1024 * 1024;
    let mut names = std::collections::BTreeSet::new();
    let mut parallel = targets.len() >= 2;
    for name in targets {
        let (mut width, mut height) = (0, 0);
        for root in [actual, expected] {
            if let Ok((w, h)) = image::image_dimensions(root.join(name)) {
                width = width.max(w);
                height = height.max(h);
            }
        }
        if width > WEBP_MAX_DIMENSION || height > WEBP_MAX_DIMENSION {
            return (reg_core::DiffImageFormat::Png, false);
        }
        // Preserve write order when multiple source formats share a stem.
        if u64::from(width) * u64::from(height) > PARALLEL_PIXELS
            || !names.insert(name.with_extension("webp"))
        {
            parallel = false;
        }
    }
    (reg_core::DiffImageFormat::Webp, parallel)
}
