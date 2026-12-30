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
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

struct WorkLogin<'a> {
    root: &'a Path,
    gh: Option<PathBuf>,
    token: String,
}

impl GithubReviewPollerAdapter {
    pub(in super::super) fn for_akra_work(root: &Path) -> Result<Self> {
        match WorkLogin::desktop(root)? {
            None => Self::from_local_github_credentials(root),
            Some(login) => Ok(login.client()),
        }
    }

    pub(in super::super) fn work_repository(root: &Path, arguments: &[String]) -> Result<Vec<u8>> {
        match WorkLogin::desktop(root)? {
            None => super::super::issue_snapshot::run_gh_api(root, arguments),
            Some(login) => login.repository(arguments),
        }
    }
}

impl<'a> WorkLogin<'a> {
    fn desktop(root: &'a Path) -> Result<Option<Self>> {
        Self::if_started(
            root,
            cfg!(windows),
            std::env::var_os("AKRA_DESKTOP_GATEWAY").as_deref(),
            || {
                ensure!(
                    std::env::var_os(LEGACY_CREDENTIAL_SCAN_ENV).is_none(),
                    "AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN is no longer supported"
                );
                let gh = trusted_executable::resolve_native_from_current_path("gh", root).ok();
                Ok((gh, GithubReviewPollerAdapter::read_token_from_environment()))
            },
            active_login,
        )
    }

    fn if_started(
        root: &'a Path,
        windows: bool,
        marker: Option<&OsStr>,
        sources: impl FnOnce() -> Result<(Option<PathBuf>, Option<String>)>,
        stored: impl FnOnce(&str) -> Option<Vec<u8>>,
    ) -> Result<Option<Self>> {
        if !windows || marker != Some(OsStr::new("1")) {
            return Ok(None);
        }
        let (gh, explicit) = sources()?;
        let token = choose_token(
            explicit,
            || match &gh {
                Some(program) => GithubReviewPollerAdapter::read_gh_auth_token_with_program(
                    root,
                    program,
                    subprocess::configured_subprocess_timeout(),
                ),
                None => Ok(None),
            },
            stored,
        )?;
        Ok(Some(Self { root, gh, token }))
    }

    fn client(self) -> GithubReviewPollerAdapter {
        GithubReviewPollerAdapter::with_local_login(self.root, self.token)
    }

    fn repository(self, arguments: &[String]) -> Result<Vec<u8>> {
        if let Some(gh) = &self.gh {
            let mut command = gh_api_command(self.root, gh)?;
            command.env("GH_TOKEN", self.token);
            return run_gh_command(command, arguments);
        }

        // No trusted CLI. Reuse the bounded, non-redirecting PR transport.
        // The caller supplies the single validated repos/owner/name endpoint.
        let client = GithubReviewPollerAdapter::new_for_workspace(self.token, self.root);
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

#[cfg(test)]
mod integration {
    use super::*;

    #[test]
    fn only_a_started_windows_daemon_loads_the_active_login_for_the_work_client() {
        let root = crate::test_utils::platform_safe_temp_dir();
        let started = Some(OsStr::new("1"));
        for (windows, flag) in [
            (false, started),
            (true, None),
            (true, Some(OsStr::new("0"))),
        ] {
            assert!(
                WorkLogin::if_started(&root, windows, flag, || panic!(), |_| panic!())
                    .unwrap()
                    .is_none()
            );
        }
        let work = |credential| {
            WorkLogin::if_started(
                &root,
                true,
                started,
                || Ok((None, None)),
                |key| {
                    assert_eq!(key, ACTIVE_TARGET);
                    credential
                },
            )
        };
        let missing = work(None).err().unwrap();
        assert_eq!(
            missing.downcast_ref::<GithubApiAccessError>(),
            Some(&GithubApiAccessError::LoginRequired)
        );
        let login = work(Some(b"sample".to_vec())).unwrap().unwrap();
        assert_eq!(login.client().token, "sample");
        let explicit = WorkLogin::if_started(
            &root,
            true,
            started,
            || Ok((None, Some("selected".into()))),
            |_| panic!(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(explicit.client().token, "selected");
    }

    #[cfg(unix)]
    #[test]
    fn repository_and_pull_client_use_the_same_login_and_refuse_another_writer() {
        use super::super::super::repository::read_with;
        use crate::test_utils::write_executable_script;
        use std::fs;

        let root = crate::test_utils::platform_safe_temp_dir()
            .join(format!("work-login-{:x}", rand::random::<u64>()));
        fs::create_dir(&root).unwrap();
        let gh = write_executable_script(
            &root,
            "gh",
            r#"#!/bin/sh
set -eu
case "$*" in
  "auth token --hostname github.com") exit 1 ;;
  "api --hostname github.com repos/sample/widgets")
    test "$GH_TOKEN" = "sample"
    printf '%s' '{"node_id":"R_sample","full_name":"sample/widgets","default_branch":"dev"}'
    ;;
  *) exit 2 ;;
esac
"#,
        );
        let login = || {
            WorkLogin::if_started(
                &root,
                true,
                Some(OsStr::new("1")),
                || Ok((Some(gh.clone()), None)),
                |key| {
                    assert_eq!(key, ACTIVE_TARGET);
                    Some(b"sample".to_vec())
                },
            )
            .map(|result| result.unwrap())
        };
        let repo = read_with("sample/widgets", |args| login()?.repository(args)).unwrap();
        assert_eq!(repo.id, "R_sample");
        assert_eq!(repo.default_branch, "dev");
        let curl = write_executable_script(
            &root,
            "curl",
            r#"#!/bin/sh
set -eu
grep -q 'Authorization: Bearer sample' || exit 1
case "$*" in
  *" https://api.github.com/user") printf '{"login":"expected"}' ;;
  *) exit 2 ;;
esac
"#,
        );
        let mut client = login().unwrap().client();
        client.curl_path = curl.display().to_string();
        client.curl_resolution_error = None;
        client.write_login = Some("other".into());
        assert!(client.ensure_write_identity().is_err());
        client.write_login = Some("expected".into());
        client.ensure_write_identity().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
