use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use crate::constants::{ACTUAL_DIR_NAME, DIFF_DIR_NAME, EXPECTED_DIR_NAME};
use crate::helper::url_encode;

const SETTINGS: &str = "window['__reg__'] = ";
const IMAGE_DIRS: [(&str, &str); 3] = [
    ("actualDir", ACTUAL_DIR_NAME),
    ("expectedDir", EXPECTED_DIR_NAME),
    ("diffDir", DIFF_DIR_NAME),
];
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn publish(workspace: &Path, destination: &Path) -> Result<()> {
    let workspace = workspace
        .canonicalize()
        .context("resolve report workspace")?;
    let artifact = workspace.join("report.html");
    let template = fs::read_to_string(&artifact).context("read comparison report")?;

    let results = workspace.join("reg.json");
    let mut data: Value =
        serde_json::from_slice(&fs::read(&results).context("read comparison JSON")?)
            .context("parse comparison JSON")?;
    set_image_dirs(&mut data, "")?;
    write_output(&artifact, render(&template, "", &data)?.as_bytes())
        .context("write artifact report")?;
    write_output(&results, serde_json::to_vec_pretty(&data)?.as_slice())
        .context("write artifact comparison JSON")?;

    let name = destination
        .file_name()
        .context("report path must name a file")?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).context("create report output directory")?;
    let parent = parent
        .canonicalize()
        .context("resolve report output directory")?;
    let local = parent.join(name);
    if local == artifact {
        return Ok(());
    }
    reject_symlink(&local)?;

    let asset_prefix = if let Ok(relative) = parent.strip_prefix(&workspace) {
        "../".repeat(relative.components().count())
    } else {
        let mut asset_name = name.to_os_string();
        asset_name.push(".assets");
        let assets = parent.join(&asset_name);
        reject_symlink(&assets)?;
        fs::create_dir_all(&assets).context("create report assets directory")?;
        ensure!(
            !assets.canonicalize()?.starts_with(&workspace),
            "report assets directory resolves inside the comparison workspace"
        );
        for (_, dir) in IMAGE_DIRS {
            copy_directory(&workspace.join(dir), &assets.join(dir))?;
        }
        format!("{}/", url_encode(&asset_name.to_string_lossy()))
    };
    write_output(&local, render(&template, &asset_prefix, &data)?.as_bytes())
        .with_context(|| format!("write report to {}", local.display()))
}

fn render(html: &str, asset_prefix: &str, results: &Value) -> Result<String> {
    let (start, tail) = html
        .split_once(SETTINGS)
        .context("find comparison report settings")?;
    let mut stream = serde_json::Deserializer::from_str(tail).into_iter::<Value>();
    let mut settings = stream.next().context("missing report settings")??;
    set_image_dirs(&mut settings, asset_prefix)?;
    if let Some(extension) = settings.get("diffImageExtention").cloned() {
        settings["diffImageExtension"] = extension;
    }
    if let Some(failed) = results["failedItems"].as_array() {
        let items = failed
            .iter()
            .filter_map(Value::as_str)
            .map(|name| {
                let name = if cfg!(windows) {
                    name.replace('\\', "/")
                } else {
                    name.to_owned()
                };
                let encoded = name
                    .split('/')
                    .map(url_encode)
                    .collect::<Vec<_>>()
                    .join("/");
                json!({ "raw": name, "encoded": encoded })
            })
            .collect::<Vec<_>>();
        settings["failedItems"] = items.into();
    }
    let encoded = serde_json::to_string(&settings)?.replace('<', "\\u003C");
    Ok(format!(
        "{start}{SETTINGS}{encoded}{}",
        &tail[stream.byte_offset()..]
    ))
}

fn set_image_dirs(data: &mut Value, asset_prefix: &str) -> Result<()> {
    let data = data
        .as_object_mut()
        .context("report settings must be an object")?;
    for (field, path) in IMAGE_DIRS {
        data.insert(field.into(), format!("{asset_prefix}{path}").into());
    }
    Ok(())
}

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    reject_symlink(destination)?;
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else if kind.is_file() {
            write_output(&target, File::open(entry.path())?)
                .with_context(|| format!("copy report image to {}", target.display()))?;
        }
    }
    Ok(())
}

fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => ensure!(
            !metadata.file_type().is_symlink(),
            "report output {} is a symbolic link",
            path.display()
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
    }
    Ok(())
}

fn write_output(destination: &Path, mut source: impl Read) -> Result<()> {
    reject_symlink(destination)?;
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp =
        destination.with_file_name(format!(".reg-report-{}-{sequence}.tmp", std::process::id()));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = io::copy(&mut source, &mut output);
    drop(output);
    if let Err(error) = written.and_then(|_| fs::rename(&temp, destination)) {
        fs::remove_file(&temp).ok();
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_items_reference_the_original_files_and_diff_format() {
        let template = r#"<script>window['__reg__'] = {"diffImageExtention":"webp","failedItems":[{"raw":"nested/image.webp","encoded":"nested/image.webp"}]};</script>"#;
        let output = render(
            template,
            "",
            &json!({ "failedItems": ["nested/image #1.png"] }),
        )
        .unwrap();
        assert!(output.contains(r#""encoded":"nested/image%20%231.png""#));
        assert!(output.contains(r#""diffImageExtension":"webp""#));
        assert!(output.contains(r#""diffDir":"0_diff""#));
    }
}
