use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};

use reg_actions::client::ApiClient;
use reg_actions::config::{github_token_from_env, Config};
use reg_actions::event;
use reg_actions::logger;
use reg_actions::repository::Repository;
use reg_actions::service::{self, PendingComparison, ServiceInput};

#[tokio::main]
async fn main() -> Result<()> {
    logger::init();

    if let Err(e) = real_main().await {
        // GitHub Actions の `::error::` マーカに合わせてエラー出力
        eprintln!("::error::{e:#}");
        std::process::exit(1);
    }
    Ok(())
}

async fn real_main() -> Result<()> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => prepare(None).await,
        [mode, state_path] if mode == "prepare" => prepare(Some(Path::new(state_path))).await,
        [mode, state_path, artifact_id] if mode == "finish" => {
            let artifact_id = artifact_id
                .to_str()
                .context("artifact ID must be a positive integer")?;
            let artifact_id = if artifact_id.is_empty() {
                None
            } else {
                Some(
                    artifact_id
                        .parse::<std::num::NonZeroU64>()
                        .context("artifact ID must be a positive integer")?
                        .get(),
                )
            };
            finish(Path::new(state_path), artifact_id).await
        }
        [mode, state_path] if mode == "finish" => finish(Path::new(state_path), None).await,
        _ => bail!("usage: reg-actions [prepare <state-path> | finish <state-path> [artifact-id]]"),
    }
}

async fn prepare(state_path: Option<&Path>) -> Result<()> {
    let config = Config::from_env().context("load config")?;
    let event = event::get_event().context("load event")?;
    let repository = Repository::from_env().context("load repository")?;

    let run_id: u64 = std::env::var("GITHUB_RUN_ID")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let sha = std::env::var("GITHUB_SHA").unwrap_or_default();
    let date = time::OffsetDateTime::now_utc().date().to_string();

    tracing::info!(run_id, sha = %sha, "starting reg-actions");

    let github_token = config.github_token.clone();
    let client = ApiClient::new(repository, github_token.clone()).context("build client")?;
    let artifact_name = config.artifact_name.clone();
    let pending = service::prepare(ServiceInput {
        event: &event,
        run_id,
        sha,
        date,
        config,
        client: &client,
    })
    .await?;

    if let Some(path) = state_path {
        fs::write(path, serde_json::to_vec(&pending)?)
            .with_context(|| format!("write report state to {}", path.display()))?;
        if let Some(path) = std::env::var_os("GITHUB_OUTPUT") {
            let mut output = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .context("open GITHUB_OUTPUT")?;
            writeln!(output, "artifact-name={artifact_name}").context("write artifact name")?;
        }
    } else if let Some(pending) = pending {
        service::finish(&client, &event, &pending, None, &github_token).await?;
    }
    Ok(())
}

async fn finish(state_path: &Path, artifact_id: Option<u64>) -> Result<()> {
    let state = fs::read(state_path)
        .with_context(|| format!("read report state from {}", state_path.display()))?;
    let Some(pending) = serde_json::from_slice::<Option<PendingComparison>>(&state)
        .context("parse report state")?
    else {
        return Ok(());
    };
    let event = event::get_event().context("load event")?;
    let repository = Repository::from_env().context("load repository")?;
    let github_token = github_token_from_env()?;
    let client = ApiClient::new(repository, github_token.clone()).context("build client")?;
    service::finish(&client, &event, &pending, artifact_id, &github_token).await
}
