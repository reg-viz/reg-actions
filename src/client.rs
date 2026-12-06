use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use backon::{ExponentialBuilder, Retryable};
use bytes::Bytes;
use serde_json::{json, Value};

use crate::repository::Repository;

#[derive(Debug, Clone)]
pub struct WorkflowRun {
    pub id: u64,
    pub head_sha: String,
}

#[derive(Debug, Clone)]
pub struct Artifact {
    pub id: u64,
    pub name: String,
}

pub struct ApiClient {
    pub repository: Repository,
    pub octocrab: Arc<octocrab::Octocrab>,
}

impl ApiClient {
    pub fn new(repository: Repository, github_token: String) -> Result<Self> {
        let octocrab = Arc::new(
            octocrab::OctocrabBuilder::new()
                .personal_token(github_token)
                .build()
                .context("build octocrab")?,
        );
        Ok(Self {
            repository,
            octocrab,
        })
    }

    fn backoff() -> ExponentialBuilder {
        ExponentialBuilder::default()
            .with_max_times(5)
            .with_min_delay(Duration::from_millis(500))
            .with_max_delay(Duration::from_secs(15))
    }

    pub async fn fetch_runs(&self, page: u32, per_page: u32) -> Result<Vec<WorkflowRun>> {
        let octo = self.octocrab.clone();
        let owner = self.repository.owner.clone();
        let repo = self.repository.repo.clone();
        let res: Value = (|| async {
            octo.get::<Value, _, _>(
                format!("/repos/{owner}/{repo}/actions/runs"),
                Some(&[
                    ("per_page", per_page.to_string()),
                    ("page", page.to_string()),
                ]),
            )
            .await
        })
        .retry(Self::backoff())
        .await
        .context("listWorkflowRunsForRepo")?;
        let runs = res
            .get("workflow_runs")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        Some(WorkflowRun {
                            id: r.get("id")?.as_u64()?,
                            head_sha: r.get("head_sha")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(runs)
    }

    pub async fn fetch_artifacts(&self, run_id: u64) -> Result<Vec<Artifact>> {
        let octo = self.octocrab.clone();
        let owner = self.repository.owner.clone();
        let repo = self.repository.repo.clone();
        let res: Value = (|| async {
            octo.get::<Value, _, _>(
                format!("/repos/{owner}/{repo}/actions/runs/{run_id}/artifacts"),
                Some(&[("per_page", "50".to_string())]),
            )
            .await
        })
        .retry(Self::backoff())
        .await
        .context("listWorkflowRunArtifacts")?;
        let arts = res
            .get("artifacts")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        Some(Artifact {
                            id: r.get("id")?.as_u64()?,
                            name: r.get("name")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(arts)
    }

    /// Workflow run artifact を zip でダウンロードする (REST API 経由)。
    ///
    /// `/repos/{}/actions/artifacts/{}/zip` は **302 で Azure Blob 署名 URL
    /// にリダイレクト**する仕様なので、生の `_get` だと空ボディが返って
    /// `Could not find EOCD` で zip パースに失敗する。
    /// octocrab の `actions().download_artifact()` は内部で
    /// `follow_location_to_data` を呼んで本体を取りに行ってくれるので、
    /// そちらを経由する。
    pub async fn download_artifact_zip(&self, artifact_id: u64) -> Result<Bytes> {
        use octocrab::params::actions::ArchiveFormat;
        let owner = self.repository.owner.clone();
        let repo = self.repository.repo.clone();
        let octo = self.octocrab.clone();
        let bytes = (|| async {
            octo.actions()
                .download_artifact(&owner, &repo, artifact_id.into(), ArchiveFormat::Zip)
                .await
        })
        .retry(Self::backoff())
        .await
        .context("downloadArtifact")?;
        Ok(bytes)
    }

    pub async fn list_comments(&self, issue_number: u64) -> Result<Vec<IssueComment>> {
        let owner = self.repository.owner.clone();
        let repo = self.repository.repo.clone();
        let octo = self.octocrab.clone();
        let mut out = Vec::new();
        let mut page: u32 = 1;
        loop {
            let res: Value = (|| async {
                octo.get::<Value, _, _>(
                    format!("/repos/{owner}/{repo}/issues/{issue_number}/comments"),
                    Some(&[("per_page", "100".to_string()), ("page", page.to_string())]),
                )
                .await
            })
            .retry(Self::backoff())
            .await
            .context("listComments")?;
            let arr = match res.as_array() {
                Some(a) => a.clone(),
                None => break,
            };
            if arr.is_empty() {
                break;
            }
            for c in &arr {
                if let (Some(id), Some(node_id)) = (
                    c.get("id").and_then(|v| v.as_u64()),
                    c.get("node_id").and_then(|v| v.as_str()),
                ) {
                    out.push(IssueComment {
                        id,
                        node_id: node_id.to_string(),
                        body: c
                            .get("body")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    });
                }
            }
            if arr.len() < 100 {
                break;
            }
            page += 1;
        }
        Ok(out)
    }

    pub async fn update_comment(&self, comment_id: u64, body: &str) -> Result<()> {
        let owner = self.repository.owner.clone();
        let repo = self.repository.repo.clone();
        let octo = self.octocrab.clone();
        let body = body.to_string();
        (|| async {
            octo._patch::<Value>(
                format!("/repos/{owner}/{repo}/issues/comments/{comment_id}"),
                Some(&json!({ "body": body })),
            )
            .await
        })
        .retry(Self::backoff())
        .await
        .context("updateComment")?;
        Ok(())
    }

    pub async fn post_comment(&self, issue_number: u64, body: &str) -> Result<()> {
        let owner = self.repository.owner.clone();
        let repo = self.repository.repo.clone();
        let octo = self.octocrab.clone();
        let body = body.to_string();
        (|| async {
            octo._post(
                format!("/repos/{owner}/{repo}/issues/{issue_number}/comments"),
                Some(&json!({ "body": body })),
            )
            .await
        })
        .retry(Self::backoff())
        .await
        .context("postComment")?;
        Ok(())
    }

    pub async fn minimize_outdated_comment(&self, node_id: &str) -> Result<()> {
        let octo = self.octocrab.clone();
        let q = r#"
mutation($input: MinimizeCommentInput!) {
  minimizeComment(input: $input) {
    minimizedComment { isMinimized }
  }
}"#;
        let body = json!({
            "query": q,
            "variables": { "input": { "subjectId": node_id, "classifier": "OUTDATED" } }
        });
        (|| async { octo.graphql::<Value>(&body).await })
            .retry(Self::backoff())
            .await
            .context("minimizeComment")?;
        Ok(())
    }

    /// `$GITHUB_STEP_SUMMARY` に Markdown を append する。
    pub fn write_summary(&self, raw: &str) -> Result<()> {
        let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") else {
            tracing::debug!("GITHUB_STEP_SUMMARY not set; skipping summary write");
            return Ok(());
        };
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("open {}", PathBuf::from(&path).display()))?;
        f.write_all(raw.as_bytes()).context("write summary")?;
        f.write_all(b"\n").ok();
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct IssueComment {
    pub id: u64,
    pub node_id: String,
    pub body: Option<String>,
}
