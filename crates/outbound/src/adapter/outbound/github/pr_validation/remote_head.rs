//! Read-only attestation of the current GitHub dev branch, never a tracking ref.
use super::{GithubPrValidationAdapter, GithubValidationProviderMetadata};
use crate::adapter::outbound::git::context_path_evidence::github_origin;
use crate::domain::akra_work::WorkRepository;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

pub(crate) fn read_remote_dev_head(root: &Path, repository: &WorkRepository) -> Result<String> {
    let full_name = github_origin(root)?.context("GitHub origin missing")?;
    let api = GithubPrValidationAdapter {
        api: Arc::new(super::GithubReviewPollerAdapter::for_akra_work(root)?),
    };
    read_from(&api, &full_name, repository)
}

fn read_from(
    api: &GithubPrValidationAdapter,
    full_name: &str,
    repository: &WorkRepository,
) -> Result<String> {
    ensure!(
        repository.base_branch.0 == "dev" && !repository.id.0.trim().is_empty(),
        "invalid repair target"
    );
    let endpoint = format!("/repos/{full_name}");
    let branch = format!("{endpoint}/branches/dev");
    let mut meta = GithubValidationProviderMetadata::default();
    let mut read = |url: &str| api.get_json::<Value>(url, &mut meta);
    let same_repo = |v: Value| v["node_id"] == repository.id.0;
    let dev_head = |v: Value| -> Option<String> {
        let sha = v["commit"]["sha"].as_str()?;
        (v["name"] == "dev" && sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| sha.to_owned())
    };
    ensure!(same_repo(read(&endpoint)?), "repository changed");
    let head = dev_head(read(&branch)?).context("dev identity unavailable")?;
    ensure!(
        same_repo(read(&endpoint)?),
        "repository changed during check"
    );
    ensure!(
        dev_head(read(&branch)?).as_ref() == Some(&head),
        "dev changed during check"
    );
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::super::{GithubPrValidationError, GithubValidationApi, GithubValidationApiResponse};
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct Fixture(Mutex<VecDeque<(&'static str, Option<Value>)>>);
    impl GithubValidationApi for Fixture {
        fn get(
            &self,
            url: &str,
        ) -> std::result::Result<GithubValidationApiResponse, GithubPrValidationError> {
            let (expected, response) = self.0.lock().unwrap().pop_front().expect("unexpected read");
            assert_eq!(url, expected);
            let response = response
                .ok_or_else(|| GithubPrValidationError::integrity_failed("fixture outage"))?;
            Ok(GithubValidationApiResponse {
                body: response.to_string(),
                metadata: GithubValidationProviderMetadata::default(),
            })
        }

        fn post(
            &self,
            _: &str,
            _: &str,
        ) -> std::result::Result<GithubValidationApiResponse, GithubPrValidationError> {
            panic!("remote HEAD attestation must not write")
        }
    }

    #[test]
    fn remote_identity_and_exact_dev_head_must_be_fresh_and_complete() {
        let head = "a".repeat(40);
        let repo = json!({"node_id":"R_1"});
        let branch = json!({"name":"dev","commit":{"sha":head}});
        let sequence = [
            ("/repos/acme/widgets", Some(repo.clone())),
            ("/repos/acme/widgets/branches/dev", Some(branch.clone())),
            ("/repos/acme/widgets", Some(repo)),
            ("/repos/acme/widgets/branches/dev", Some(branch)),
        ];
        let repository = WorkRepository {
            id: "R_1".into(),
            workspace: "fixture".into(),
            base_branch: "dev".into(),
        };
        let run = |replies| {
            let fixture = Arc::new(Fixture(Mutex::new(replies)));
            let api = GithubPrValidationAdapter {
                api: fixture.clone(),
            };
            read_from(&api, "acme/widgets", &repository)
        };
        assert_eq!(run(sequence.clone().into()).unwrap(), head);
        for (i, bad) in [
            (0, Some(json!({"node_id":"R_2"}))),
            (1, Some(json!({"name":"main","commit":{"sha":head}}))),
            (1, Some(json!({"name":"dev","commit":{"sha":"abc"}}))),
            (1, None),
            (2, Some(json!({"node_id":"R_2"}))),
            (
                3,
                Some(json!({"name":"dev","commit":{"sha":"b".repeat(40)}})),
            ),
            (3, None),
        ] {
            let mut replies = sequence.clone();
            replies[i].1 = bad;
            assert!(run(replies.into()).is_err(), "{i}");
        }
        let mut other_branch = repository.clone();
        other_branch.base_branch = "main".into();
        let api = GithubPrValidationAdapter {
            api: Arc::new(Fixture(Mutex::default())),
        };
        assert!(read_from(&api, "acme/widgets", &other_branch).is_err());
    }
}
