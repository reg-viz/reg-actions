//! メインオーケストレーション (`src/service.ts` 移植)。

use std::fs;
use std::io::{self, Read, Seek};
use std::path::{Component, Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::client::ApiClient;
use crate::comment;
use crate::compare::{self, CompareOutput, ComparePaths};
use crate::config::{CommentMode, CommentReportFormat, Config, OutdatedCommentAction};
use crate::constants::{ACTUAL_DIR_NAME, DIFF_DIR_NAME, EXPECTED_DIR_NAME};
use crate::event::Event;
use crate::helper::target_dir;
use crate::path::workspace;
use crate::push::{push_images, PushImagesInput};
use crate::report;
use crate::run::find_run_and_artifact;

pub struct ServiceInput<'a> {
    pub event: &'a Event,
    pub run_id: u64,
    pub sha: String,
    pub date: String,
    pub config: Config,
    pub client: &'a ApiClient,
}

#[derive(Serialize, Deserialize)]
pub struct PendingComparison {
    pr_number: u64,
    artifact_name: String,
    outdated_comment_action: OutdatedCommentAction,
    comment_mode: CommentMode,
    report: PendingReport,
}

#[derive(Serialize, Deserialize)]
enum PendingReport {
    WithoutTarget {
        body: String,
    },
    WithTarget {
        run_id: u64,
        sha: String,
        date: String,
        branch: String,
        target_sha: String,
        output: Box<CompareOutput>,
        custom_report_page: Option<String>,
        disable_branch: bool,
        retention_days: u32,
        format: CommentReportFormat,
    },
}

pub async fn prepare(input: ServiceInput<'_>) -> Result<Option<PendingComparison>> {
    let ServiceInput {
        event,
        run_id,
        sha,
        date,
        config,
        client,
    } = input;

    init_workspace(&config)?;

    let Some(pr_number) = event
        .number
        .or_else(|| event.pull_request.as_ref().map(|p| p.number))
    else {
        tracing::info!("not a pull request event; preparing current images");
        compare_images(&config).await?;
        return Ok(None);
    };

    let target = match find_run_and_artifact(
        event,
        client,
        &config.artifact_name,
        config.target_hash.as_deref(),
    )
    .await
    {
        Ok(target) => target,
        Err(error) => {
            tracing::warn!(%error, "could not look up baseline artifact");
            None
        }
    };

    if let Some(target) = &target {
        tracing::info!(target_run_id = target.run.id, "found target run");
        download_expected_images(client, target.artifact.id).await?;
    } else {
        tracing::warn!("failed to find target run/artifact; preparing current images");
    }

    let output = compare_images(&config).await?;
    let report = match target {
        Some(target) => PendingReport::WithTarget {
            run_id,
            sha,
            date,
            branch: config.branch,
            target_sha: target.run.head_sha,
            output: Box::new(output),
            custom_report_page: config.custom_report_page,
            disable_branch: config.disable_branch,
            retention_days: config.retention_days,
            format: config.comment_report_format,
        },
        None if run_id > 0 && should_post_comment(config.comment_mode, &output) => {
            PendingReport::WithoutTarget {
                body: comment::create_comment_without_target(
                    &config.artifact_name,
                    config.custom_report_page.as_deref(),
                    &output,
                ),
            }
        }
        None => return Ok(None),
    };

    Ok(Some(PendingComparison {
        pr_number,
        artifact_name: config.artifact_name,
        outdated_comment_action: config.outdated_comment_action,
        comment_mode: config.comment_mode,
        report,
    }))
}

pub async fn finish(
    client: &ApiClient,
    event: &Event,
    pending: &PendingComparison,
    artifact_id: Option<u64>,
    github_token: &str,
) -> Result<()> {
    let pr_number = pending.pr_number;
    match &pending.report {
        PendingReport::WithoutTarget { body } => {
            if pending.outdated_comment_action == OutdatedCommentAction::Minimize {
                if let Err(e) = minimize_previous(client, pr_number, &pending.artifact_name).await {
                    tracing::warn!(error = %e, "minimize_previous failed");
                }
            }
            if let Err(e) = client.post_comment(pr_number, body).await {
                tracing::warn!(error = %e, "post_comment failed");
            }
        }
        PendingReport::WithTarget {
            run_id,
            sha,
            date,
            branch,
            target_sha,
            output,
            custom_report_page,
            disable_branch,
            retention_days,
            format,
        } => {
            if !disable_branch && has_changes(output) {
                push_images(PushImagesInput {
                    github_token,
                    run_id: *run_id,
                    result: output,
                    branch,
                    target_dir: &target_dir(*run_id, &pending.artifact_name, date),
                    retention_days: *retention_days,
                })
                .await?;
            }

            if pending.comment_mode == CommentMode::Never {
                return Ok(());
            }

            let body =
                comment::create_comment_with_target(&comment::CreateCommentWithTargetInput {
                    event,
                    run_id: *run_id,
                    sha,
                    reg_branch: branch,
                    artifact_name: &pending.artifact_name,
                    target_run_head_sha: target_sha,
                    result: output,
                    date,
                    custom_report_page: custom_report_page.as_deref(),
                    disable_branch: *disable_branch,
                    comment_report_format: *format,
                    artifact_id,
                });
            if let Err(e) = handle_comment(
                client,
                pending,
                &body,
                output,
                should_post_comment(pending.comment_mode, output),
            )
            .await
            {
                tracing::warn!(error = %e, "comment handling failed");
            }
        }
    }
    Ok(())
}

fn init_workspace(config: &Config) -> Result<()> {
    let ws = workspace();
    if ws.exists() {
        fs::remove_dir_all(&ws).with_context(|| format!("rm -rf {}", ws.display()))?;
    }
    fs::create_dir_all(&ws).with_context(|| format!("mkdir -p {}", ws.display()))?;
    let actual = ws.join(ACTUAL_DIR_NAME);
    fs::create_dir_all(&actual).context("mkdir actual")?;
    fs::create_dir_all(ws.join(EXPECTED_DIR_NAME)).context("mkdir expected")?;
    fs::create_dir_all(ws.join(DIFF_DIR_NAME)).context("mkdir diff")?;

    copy_actual_images(&config.image_directory_path, &actual)?;
    Ok(())
}

fn is_image_ext(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "tiff" | "bmp" | "gif" | "webp")
    )
}

fn copy_actual_images(src: &Path, dst: &Path) -> Result<()> {
    fn walk(dir: &Path, base: &Path, dst: &Path) -> Result<()> {
        for entry in fs::read_dir(dir)?.flatten() {
            let p = entry.path();
            if p.is_dir() {
                walk(&p, base, dst)?;
            } else if is_image_ext(&p) {
                let rel = p.strip_prefix(base).unwrap_or(&p);
                let target = dst.join(rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).ok();
                }
                fs::copy(&p, &target)
                    .with_context(|| format!("copy {} -> {}", p.display(), target.display()))?;
            }
        }
        Ok(())
    }
    if !src.exists() {
        anyhow::bail!("image source dir not found: {}", src.display());
    }
    walk(src, src, dst)
}

async fn compare_images(config: &Config) -> Result<CompareOutput> {
    let ws = workspace();
    let paths = ComparePaths {
        actual: ws.join(ACTUAL_DIR_NAME),
        expected: ws.join(EXPECTED_DIR_NAME),
        diff: ws.join(DIFF_DIR_NAME),
        report_dir: ws.clone(),
    };
    let output = compare::compare(config, paths).await?;
    report::publish(&ws, &config.report_file_path)?;
    tracing::info!(
        passed = output.passed_items.len(),
        failed = output.failed_items.len(),
        new = output.new_items.len(),
        deleted = output.deleted_items.len(),
        "compare result"
    );
    Ok(output)
}

async fn download_expected_images(client: &ApiClient, artifact_id: u64) -> Result<()> {
    tracing::info!(artifact_id, "downloading expected images");
    let bytes = match client.download_artifact_zip(artifact_id).await {
        Ok(b) => b,
        Err(e) => {
            tracing::error!(error = %e, "download_artifact_zip failed");
            return Ok(());
        }
    };
    tracing::info!(size = bytes.len(), "downloaded zip");

    let archive = match zip::ZipArchive::new(io::Cursor::new(bytes)) {
        Ok(z) => z,
        Err(e) => {
            tracing::error!(error = %e, "open zip failed");
            return Ok(());
        }
    };
    extract_expected_images(archive, &workspace().join(EXPECTED_DIR_NAME))
}

fn extract_expected_images(
    mut archive: zip::ZipArchive<impl Read + Seek>,
    destination: &Path,
) -> Result<()> {
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        if !file.is_file() {
            continue;
        }
        let Some(path) = file.enclosed_name() else {
            continue;
        };
        let Ok(relative) = path.strip_prefix(ACTUAL_DIR_NAME) else {
            continue;
        };
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            continue;
        }
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out =
            fs::File::create(&target).with_context(|| format!("create {}", target.display()))?;
        io::copy(&mut file, &mut out).with_context(|| format!("write {}", target.display()))?;
    }
    Ok(())
}

fn has_changes(r: &CompareOutput) -> bool {
    !r.failed_items.is_empty() || !r.new_items.is_empty() || !r.deleted_items.is_empty()
}

fn should_post_comment(mode: CommentMode, output: &CompareOutput) -> bool {
    match mode {
        CommentMode::Always => true,
        CommentMode::Changes => has_changes(output),
        CommentMode::Never => false,
    }
}

async fn minimize_previous(client: &ApiClient, pr: u64, artifact_name: &str) -> Result<()> {
    let comments = client.list_comments(pr).await?;
    for c in comments {
        if let Some(body) = c.body.as_deref() {
            if comment::is_reg_action_comment(artifact_name, body) {
                client.minimize_outdated_comment(&c.node_id).await?;
            }
        }
    }
    Ok(())
}

async fn find_existing(
    client: &ApiClient,
    pr: u64,
    artifact_name: &str,
) -> Result<Option<crate::client::IssueComment>> {
    let comments = client.list_comments(pr).await?;
    Ok(comments.into_iter().find(|c| {
        c.body
            .as_deref()
            .map(|b| comment::is_reg_action_comment(artifact_name, b))
            .unwrap_or(false)
    }))
}

async fn handle_comment(
    client: &ApiClient,
    pending: &PendingComparison,
    body: &str,
    result: &CompareOutput,
    should_post_new: bool,
) -> Result<()> {
    let changed = has_changes(result);
    let pr_number = pending.pr_number;

    match pending.outdated_comment_action {
        OutdatedCommentAction::Update => {
            let existing = find_existing(client, pr_number, &pending.artifact_name).await?;
            if changed {
                if let Some(c) = &existing {
                    tracing::info!("updating existing comment with changes");
                    client.update_comment(c.id, body).await?;
                } else if should_post_new {
                    tracing::info!("creating new comment with changes");
                    client.post_comment(pr_number, body).await?;
                } else {
                    tracing::info!("skipping new comment");
                }
                let _ = client.write_summary(body);
            } else if let Some(c) = existing {
                tracing::info!("updating existing comment to resolved");
                let resolved = comment::create_resolved_comment(&pending.artifact_name);
                client.update_comment(c.id, &resolved).await?;
                let _ = client.write_summary(&resolved);
            } else if should_post_new {
                client.post_comment(pr_number, body).await?;
                let _ = client.write_summary(body);
            }
        }
        action => {
            if should_post_new {
                if action == OutdatedCommentAction::Minimize {
                    if let Err(e) =
                        minimize_previous(client, pr_number, &pending.artifact_name).await
                    {
                        tracing::warn!(error = %e, "minimize_previous failed");
                    }
                }
                client.post_comment(pr_number, body).await?;
                let _ = client.write_summary(body);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn baseline_zip_keeps_nested_screenshot_names() {
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for (name, bytes) in [
            ("1_actual/nested/report #2..png", b"image".as_slice()),
            ("0_diff/nested/report #2..png", b"diff".as_slice()),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        let zip = zip::ZipArchive::new(writer.finish().unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("reg-baseline-{}", std::process::id()));
        extract_expected_images(zip, &dir).unwrap();
        assert_eq!(
            fs::read(dir.join("nested/report #2..png")).unwrap(),
            b"image"
        );
        assert_eq!(fs::read_dir(dir.join("nested")).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
