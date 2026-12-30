//! The Windows Desktop daemon can lose gh's host configuration when APPDATA
//! fails the trust check. Keep that check and look up only gh's active github.com
//! login. Other clients and other GitHub adapters keep their own contracts.
use super::super::issue_snapshot::{GithubApiAccessError, run_gh_command};
use super::super::resource_version::gh_api_command;
use super::{
    GithubReviewPollerAdapter, LEGACY_CREDENTIAL_SCAN_ENV, MAX_GITHUB_RESPONSE_BYTES,
    VALIDATION_HTTP_STATUS_MARKER, review_http_body,
};
use crate::{subprocess, trusted_executable};
use anyhow::{Result, ensure};
use std::path::Path;

fn desktop_gateway() -> bool {
    cfg!(windows) && std::env::var_os("AKRA_DESKTOP_GATEWAY").as_deref() == Some("1".as_ref())
}

impl GithubReviewPollerAdapter {
    pub(in super::super) fn for_akra_work(root: &Path) -> Result<Self> {
        if !desktop_gateway() {
            return Self::from_local_github_credentials(root);
        }
        let gh = trusted_executable::resolve_native_from_current_path("gh", root).ok();
        let token = Self::work_token(root, gh.as_deref())?;
        Ok(Self::with_local_login(root, token))
    }

    fn work_token(root: &Path, gh: Option<&Path>) -> Result<String> {
        ensure!(
            std::env::var_os(LEGACY_CREDENTIAL_SCAN_ENV).is_none(),
            "AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN is no longer supported"
        );
        choose_token(
            Self::read_token_from_environment(),
            || match gh {
                Some(program) => Self::read_gh_auth_token_with_program(
                    root,
                    program,
                    subprocess::configured_subprocess_timeout(),
                ),
                None => Ok(None),
            },
            active_login,
        )
    }

    pub(in super::super) fn work_repository(root: &Path, arguments: &[String]) -> Result<Vec<u8>> {
        if !desktop_gateway() {
            return super::super::issue_snapshot::run_gh_api(root, arguments);
        }
        let gh = trusted_executable::resolve_native_from_current_path("gh", root).ok();
        let token = Self::work_token(root, gh.as_deref())?;
        if let Some(gh) = gh {
            let mut command = gh_api_command(root, &gh)?;
            command.env("GH_TOKEN", token);
            return run_gh_command(command, arguments);
        }

        // No trusted CLI. Reuse the bounded, non-redirecting PR transport.
        // The caller supplies the single validated repos/owner/name endpoint.
        let client = Self::new_for_workspace(token, root);
        if client.curl_resolution_error.is_some() {
            return Err(GithubApiAccessError::CliUnavailable.into());
        }
        let [endpoint] = arguments else {
            anyhow::bail!("expected a repository endpoint")
        };
        let output = client.review_http(
            &format!("/{endpoint}"),
            "application/vnd.github+json",
            None,
            MAX_GITHUB_RESPONSE_BYTES,
        )?;
        repository_body(output)
    }
}

fn repository_body(output: std::process::Output) -> Result<Vec<u8>> {
    let rejected = format!("{VALIDATION_HTTP_STATUS_MARKER}401");
    if output.status.success() && output.stdout.ends_with(rejected.as_bytes()) {
        return Err(GithubApiAccessError::LoginRequired.into());
    }
    review_http_body(output, 200)
}

// gh uses the service "gh:<host>" with an empty user for its active login.
// go-keyring joins those fields with ':' on Windows. Never enumerate accounts,
// infer an entry from repository input, or retry an API failure as another user.
const ACTIVE_TARGET: &str = "gh:github.com:";

fn choose_token(
    explicit: Option<String>,
    trusted: impl FnOnce() -> Result<Option<String>>,
    stored: impl FnOnce(&str) -> Option<Vec<u8>>,
) -> Result<String> {
    let value = match explicit {
        Some(value) => Some(value),
        None => trusted()?,
    };
    value
        .or_else(|| stored(ACTIVE_TARGET).and_then(decode_login))
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
        .ok_or_else(|| GithubApiAccessError::LoginRequired.into())
}

fn decode_login(bytes: Vec<u8>) -> Option<String> {
    // Native gh writes raw UTF-8. Windows Credential Manager can also write UTF-16LE.
    if bytes.contains(&0) {
        if !bytes.len().is_multiple_of(2) || bytes.chunks_exact(2).any(|pair| pair[1] != 0) {
            return None;
        }
        return String::from_utf8(bytes.into_iter().step_by(2).collect()).ok();
    }
    String::from_utf8(bytes).ok()
}

#[cfg(all(windows, not(test)))]
fn active_login(target: &str) -> Option<Vec<u8>> {
    keyring::Entry::new_with_target(target, "gh:github.com", "")
        .ok()?
        .get_secret()
        .ok()
}

#[cfg(any(not(windows), test))]
fn active_login(_: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_then_trusted_before_the_exact_active_login() {
        let explicit = choose_token(Some("env".into()), || panic!(), |_| panic!()).unwrap();
        assert_eq!(explicit, "env");
        let trusted = choose_token(None, || Ok(Some("trusted".into())), |_| panic!()).unwrap();
        assert_eq!(trusted, "trusted");
        for bytes in [
            b"fixture".to_vec(),
            "fixture"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        ] {
            let token = choose_token(
                None,
                || Ok(None),
                |target| {
                    assert_eq!(target, "gh:github.com:");
                    Some(bytes)
                },
            )
            .unwrap();
            assert_eq!(token, "fixture");
        }
    }

    #[test]
    fn the_cli_free_transport_keeps_http_errors_distinct_and_private() {
        let response = |status| std::process::Output {
            status: Default::default(),
            stdout: format!("private{VALIDATION_HTTP_STATUS_MARKER}{status}").into_bytes(),
            stderr: b"private".to_vec(),
        };
        assert_eq!(repository_body(response(200)).unwrap(), b"private");
        for status in [301, 401, 403, 404, 500] {
            let error = repository_body(response(status)).unwrap_err();
            assert_eq!(
                error.downcast_ref::<GithubApiAccessError>(),
                (status == 401).then_some(&GithubApiAccessError::LoginRequired)
            );
            assert!(!format!("{error:#}").contains("private"));
        }
    }

    #[test]
    fn a_refusal_or_invalid_explicit_value_cannot_switch_accounts() {
        assert!(choose_token(None, || anyhow::bail!("untrusted"), |_| panic!()).is_err());
        for source in [true, false] {
            let bad = "private fixture\r\n";
            let result = choose_token(
                source.then(|| bad.into()),
                || Ok(Some(bad.into())),
                |_| panic!(),
            );
            assert_eq!(
                result.unwrap_err().to_string(),
                "gh requires authentication"
            );
        }
    }

    #[test]
    fn a_missing_or_invalid_secret_only_reports_the_login_error() {
        for value in [
            None,
            Some(vec![]),
            Some(vec![0xff]),
            Some(vec![0x61, 0, 0x62]),
            Some(b"private\nvalue".to_vec()),
            Some(b"private\0value".to_vec()),
            Some(b"private value".to_vec()),
            Some(b"private\"value".to_vec()),
        ] {
            let error = choose_token(None, || Ok(None), |_| value).unwrap_err();
            assert_eq!(
                error.downcast_ref::<GithubApiAccessError>(),
                Some(&GithubApiAccessError::LoginRequired)
            );
            assert!(!format!("{error:#}").contains("private"));
        }
    }
}
