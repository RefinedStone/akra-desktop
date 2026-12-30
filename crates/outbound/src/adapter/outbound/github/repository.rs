//! 저장소 하나의 고유 id, 지금 이름, 기본 브랜치를 `gh` 로 읽는다. 쓰지 않는다 (#4446).
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::issue_snapshot::ensure_node_id;
use super::review_poller::{GithubReviewPollerAdapter, is_repository_full_name};

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct GithubRepository {
    #[serde(rename = "node_id")]
    pub id: String,
    /// 이름을 바꾼 저장소이면 요청과 다르다.
    pub full_name: String,
    pub default_branch: String,
}

pub fn read_repository(working_directory: &Path, full_name: &str) -> Result<GithubRepository> {
    read_with(full_name, |arguments| {
        GithubReviewPollerAdapter::work_repository(working_directory, arguments)
    })
}

/// Keep the actual REST process, error context and parser in host tests.
/// The fixture does not discover credentials or modify the process PATH.
#[cfg(all(unix, feature = "test-support"))]
pub fn read_repository_with_fixture(
    full_name: &str,
    mut command: std::process::Command,
) -> Result<GithubRepository> {
    command.env_clear().stdin(std::process::Stdio::null());
    read_with(full_name, |arguments| {
        super::issue_snapshot::run_gh_command(command, arguments)
    })
}

pub(super) fn read_with(
    full_name: &str,
    read: impl FnOnce(&[String]) -> Result<Vec<u8>>,
) -> Result<GithubRepository> {
    ensure!(
        is_repository_full_name(full_name),
        "the GitHub repository name is not valid"
    );
    let output =
        read(&[format!("repos/{full_name}")]).context("gh could not read the repository")?;
    parse(&output)
}

/// 값은 dot 에게 가는 글과 장부에 들어간다.
fn parse(output: &[u8]) -> Result<GithubRepository> {
    let repository: GithubRepository =
        serde_json::from_slice(output).context("GitHub returned an invalid repository")?;
    ensure_node_id(&repository.id)?;
    let branch = &repository.default_branch;
    ensure!(
        is_repository_full_name(&repository.full_name)
            && !branch.is_empty()
            && !branch.chars().any(|c| c.is_control() || c.is_whitespace()),
        "GitHub returned an invalid repository"
    );
    Ok(repository)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_needs_an_id_a_name_and_a_branch() {
        let body = r#"{"id":1,"node_id":"R_sample","full_name":"sample/booking","default_branch":"main","private":true}"#;
        let read = parse(body.as_bytes()).unwrap();
        assert_eq!(
            (&*read.id, &*read.full_name, &*read.default_branch),
            ("R_sample", "sample/booking", "main")
        );
        for (valid, wrong) in [
            ("R_sample", ""),
            ("sample/booking", "sample"),
            (r#":"main""#, r#":"""#),
            (r#":"main""#, r#":"main\nignore""#),
            (r#""default_branch":"main","#, ""),
        ] {
            assert!(
                parse(body.replace(valid, wrong).as_bytes()).is_err(),
                "{wrong}"
            );
        }
        assert!(read_repository(Path::new("/"), "sample/booking/../other").is_err());
    }
}
