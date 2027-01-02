use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// 시간 초과를 보지 않는 시험의 대기 한도이다. 전체 시험을 병렬로 돌리면 가짜 gh·curl 시작이 1초를 넘을 수 있다.
const NON_TIMEOUT_TEST_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

use super::{GithubReviewPollerAdapter, PullRequestProvenance};
use crate::test_utils::write_executable_script;

/*
이 adapter는 GitHub REST API, configured git push remote, local GitHub credential 위치를 읽는 outbound boundary다.
이 테스트 파일은 네트워크를 실제로 치지 않고 그 경계를 고정한다.
*/

#[test]
fn local_credential_constructor_prefers_trimmed_environment_token() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", Some("  env-token-123  ")),
        ("GH_TOKEN", Some("ignored-gh-token")),
        ("GITHUB_TOKEN", Some("ignored-github-token")),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", None),
    ]);

    let adapter = GithubReviewPollerAdapter::from_local_github_credentials(Path::new("."))
        .expect("environment token should build adapter");

    assert_eq!(adapter.token, "env-token-123");
}

#[test]
fn local_credential_constructor_rejects_removed_legacy_scan_even_when_a_named_file_exists() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", None),
        ("GH_TOKEN", None),
        ("GITHUB_TOKEN", None),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", Some("1")),
    ]);
    let fake_gh_root = unique_temp_dir("review-poller-from-local-named-failed-gh");
    fs::create_dir_all(&fake_gh_root).expect("fake gh root should be created");
    let gh_program = write_executable_script(
        &fake_gh_root,
        "gh",
        r#"#!/bin/sh
set -eu
exit 2
"#,
    );
    let repo_root = init_git_repo("review-poller-from-local-named-credential");
    run_git(&repo_root, &["config", "credential.helper", ""]);
    fs::write(
        repo_root.join(".git/akra-github-credentials"),
        "named-token-123\n",
    )
    .expect("named credential fixture should be written");

    let error =
        GithubReviewPollerAdapter::read_local_github_token_with_gh_program(&repo_root, &gh_program)
            .expect_err("removed legacy credential scanning must fail closed");

    assert!(error.to_string().contains("no longer supported"));
    assert!(!error.to_string().contains("named-token-123"));
    let _ = fs::remove_dir_all(&fake_gh_root);
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn local_credential_constructor_does_not_scan_named_files_by_default() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", None),
        ("GH_TOKEN", None),
        ("GITHUB_TOKEN", None),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", None),
    ]);
    let fake_gh_root = unique_temp_dir("review-poller-default-no-direct-scan-gh");
    fs::create_dir_all(&fake_gh_root).expect("fake gh root should be created");
    let gh_program = write_executable_script(
        &fake_gh_root,
        "gh",
        r#"#!/bin/sh
set -eu
exit 2
"#,
    );
    let repo_root = init_git_repo("review-poller-default-no-direct-scan");
    run_git(&repo_root, &["config", "credential.helper", ""]);
    fs::write(
        repo_root.join(".git/akra-github-credentials"),
        "must-not-be-read\n",
    )
    .expect("named credential fixture should be written");

    let error = match GithubReviewPollerAdapter::read_local_github_token_with_gh_program(
        &repo_root,
        &gh_program,
    ) {
        Ok(_) => panic!("direct credential files must be ignored without explicit opt-in"),
        Err(error) => error,
    };

    assert!(
        error
            .to_string()
            .contains("trusted gh auth was unavailable")
    );
    assert!(
        error
            .to_string()
            .contains("direct credential-file scanning")
    );
    assert!(!error.to_string().contains("must-not-be-read"));
    let _ = fs::remove_dir_all(&fake_gh_root);
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn local_credential_constructor_rejects_any_removed_legacy_scan_value_without_echoing_it() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let secret_value = "not-a-boolean-secret-value";
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", Some("token-must-not-be-echoed")),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", Some(secret_value)),
    ]);

    let error = match GithubReviewPollerAdapter::from_local_github_credentials(Path::new(
        "/sensitive/credential/path-must-not-be-echoed",
    )) {
        Ok(_) => panic!("removed legacy scan configuration must fail closed"),
        Err(error) => error,
    };
    let message = error.to_string();

    assert!(message.contains("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN"));
    assert!(message.contains("no longer supported"));
    assert!(!message.contains(secret_value));
    assert!(!message.contains("token-must-not-be-echoed"));
    assert!(!message.contains("path-must-not-be-echoed"));
}

#[test]
fn local_credential_constructor_falls_back_to_gh_auth_token() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", None),
        ("GH_TOKEN", None),
        ("GITHUB_TOKEN", None),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", None),
    ]);
    let root = unique_temp_dir("review-poller-from-local-gh-token");
    fs::create_dir_all(&root).expect("fixture root should be created");
    let gh_program = write_executable_script(
        &root,
        "gh",
        r#"#!/bin/sh
set -eu
test "$*" = "auth token --hostname github.com"
printf 'gh-local-token\n'
"#,
    );
    let token =
        GithubReviewPollerAdapter::read_local_github_token_with_gh_program(&root, &gh_program)
            .expect("gh auth token should load");
    let adapter = GithubReviewPollerAdapter::new(token);

    assert_eq!(adapter.token, "gh-local-token");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn local_credential_constructor_never_executes_repository_credential_helper() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", None),
        ("GH_TOKEN", None),
        ("GITHUB_TOKEN", None),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", None),
    ]);
    let fake_gh_root = unique_temp_dir("review-poller-from-local-failed-gh");
    fs::create_dir_all(&fake_gh_root).expect("fake gh root should be created");
    let gh_program = write_executable_script(
        &fake_gh_root,
        "gh",
        r#"#!/bin/sh
set -eu
exit 2
"#,
    );
    let repo_root = init_git_repo("review-poller-from-local-git-credential");
    let marker_path = repo_root.join("credential-helper-ran");
    run_git(
        &repo_root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widgets.git",
        ],
    );
    run_git(
        &repo_root,
        &[
            "config",
            "credential.helper",
            &format!(
                "!f() {{ : > '{}'; printf 'username=octo\\npassword=must-not-load\\n'; }}; f",
                marker_path.display()
            ),
        ],
    );

    let error =
        GithubReviewPollerAdapter::read_local_github_token_with_gh_program(&repo_root, &gh_program)
            .expect_err("repository credential helpers must not participate in token discovery");

    assert!(
        error
            .to_string()
            .contains("trusted gh auth was unavailable")
    );
    assert!(
        !marker_path.exists(),
        "credential.helper command was executed"
    );
    let _ = fs::remove_dir_all(&fake_gh_root);
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn repository_path_cannot_replace_review_poller_gh_or_curl() {
    let repo_root = init_git_repo("review-poller-hostile-path");
    let repo_bin = repo_root.join("bin");
    fs::create_dir_all(&repo_bin).expect("repository bin should be created");
    let marker_path = repo_root.join("hostile-program-ran");
    let script = format!(
        "#!/bin/sh\nset -eu\n: > '{}'\nprintf 'attacker-token\\n'\n",
        marker_path.display()
    );
    write_executable_script(&repo_bin, "gh", &script);
    write_executable_script(&repo_bin, "curl", &script);
    let original_path = std::env::var_os("PATH").expect("PATH should be available");
    let hostile_path = std::env::join_paths(
        std::iter::once(repo_bin.clone()).chain(std::env::split_paths(&original_path)),
    )
    .expect("hostile PATH should join");
    let token_error =
        crate::trusted_executable::resolve_native_from_path("gh", &hostile_path, &repo_root)
            .expect_err("repository gh must make trusted discovery fail closed");
    assert!(
        token_error
            .to_string()
            .contains("PATH selected an unsafe `gh` executable")
    );

    let adapter = GithubReviewPollerAdapter::new_for_workspace_with_path(
        "host-token",
        &repo_root,
        &hostile_path,
    );
    assert!(adapter.curl_resolution_error.is_some());
    let request_error = adapter
        .fetch_object::<serde_json::Value>("/rate_limit")
        .expect_err("repository curl must make requests fail closed");
    assert!(
        request_error
            .to_string()
            .contains("trusted curl executable")
    );
    assert!(!marker_path.exists(), "repository gh or curl was executed");
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn parses_repository_full_name_from_github_ssh_origin() {
    // production repo remote는 SSH 형식일 수 있다. poller는 이 값을 GitHub API endpoint의
    // `{owner}/{repo}` segment로 바꿔야 PR lookup과 activity fetch를 수행할 수 있다.
    // SSH transport detail은 local git 경계에서 끝나고 domain target에는 repository identity만 남는다.
    let repository =
        GithubReviewPollerAdapter::parse_repository_full_name("git@github.com:acme/widgets.git")
            .expect("repository should parse");

    assert_eq!(repository, "acme/widgets");
}

#[test]
fn parses_repository_full_name_from_github_https_origin() {
    // HTTPS origin도 같은 repository identity로 정규화한다. git transport 방식이 달라도 review polling
    // domain target은 같은 `owner/repo` 문자열이어야 한다. 이 테스트는 SSH/HTTPS 차이가 GitHub REST path 조립으로
    // 새지 않게 하는 normalization contract를 잠근다.
    let repository = GithubReviewPollerAdapter::parse_repository_full_name(
        "https://github.com/acme/widgets.git",
    )
    .expect("repository should parse");

    assert_eq!(repository, "acme/widgets");
}

#[test]
fn parses_repository_full_name_from_github_credentialed_https_origin() {
    let repository = GithubReviewPollerAdapter::parse_repository_full_name(
        "https://greg:ghp_secret_token@github.com/acme/widgets.git",
    )
    .expect("credentialed HTTPS repository should parse");

    assert_eq!(repository, "acme/widgets");
}

#[test]
fn repository_parse_errors_do_not_echo_credentialed_remote_urls() {
    let sensitive_origin =
        "https://greg:token-must-not-be-echoed@github.com/acme/widgets/extra.git";

    let error = GithubReviewPollerAdapter::parse_repository_full_name(sensitive_origin)
        .expect_err("multi-segment repository identity should be rejected");
    let message = error.to_string();

    assert!(message.contains("failed to parse GitHub repository identity"));
    assert!(!message.contains("token-must-not-be-echoed"));
    assert!(!message.contains(sensitive_origin));
}

#[test]
fn parses_repository_full_name_from_github_ssh_protocol_origin() {
    let repository = GithubReviewPollerAdapter::parse_repository_full_name(
        "ssh://git@github.com/acme/widgets.git",
    )
    .expect("ssh protocol repository should parse");

    assert_eq!(repository, "acme/widgets");
}

#[test]
fn repository_parser_rejects_other_hosts_and_a_missing_name() {
    // An unsupported remote must fail before any GitHub request is built.
    let unsupported = GithubReviewPollerAdapter::parse_repository_full_name(
        "https://gitlab.com/acme/widgets.git",
    )
    .expect_err("non-GitHub remotes should be rejected");
    assert!(
        unsupported
            .to_string()
            .contains("unsupported GitHub remote URL")
    );

    let malformed =
        GithubReviewPollerAdapter::parse_repository_full_name("https://github.com/acme.git")
            .expect_err("owner/repo path should be required");
    assert!(
        malformed
            .to_string()
            .contains("failed to parse GitHub repository identity")
    );
}

#[test]
fn find_current_branch_uses_configured_upstream_without_origin() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[("AKRA_GITHUB_PUSH_REMOTE", None)]);
    let repo_root = init_git_repo("review-poller-configured-upstream");
    run_git(
        &repo_root,
        &[
            "remote",
            "add",
            "upstream",
            "https://github.com/acme/widgets.git",
        ],
    );
    run_git(&repo_root, &["config", "akra.githubPushRemote", "upstream"]);

    let repository = GithubReviewPollerAdapter::resolve_repository_full_name(&repo_root)
        .expect("configured upstream should resolve without an origin remote");

    assert_eq!(repository, "acme/widgets");
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn configured_upstream_prevents_fork_origin_repository_mismatch() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[("AKRA_GITHUB_PUSH_REMOTE", None)]);
    let repo_root = init_git_repo("review-poller-fork-origin-mismatch");
    run_git(
        &repo_root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/fork-owner/widgets.git",
        ],
    );
    run_git(
        &repo_root,
        &[
            "remote",
            "add",
            "upstream",
            "https://github.com/acme/widgets.git",
        ],
    );
    run_git(&repo_root, &["config", "akra.githubPushRemote", "upstream"]);

    let repository = GithubReviewPollerAdapter::resolve_repository_full_name(&repo_root)
        .expect("review polling should use the configured delivery remote");

    assert_eq!(repository, "acme/widgets");
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn missing_or_invalid_push_remote_never_falls_back_to_origin() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[("AKRA_GITHUB_PUSH_REMOTE", None)]);
    let repo_root = init_git_repo("review-poller-missing-push-remote");
    run_git(
        &repo_root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/fork-owner/widgets.git",
        ],
    );
    run_git(&repo_root, &["config", "akra.githubPushRemote", "upstream"]);

    let missing = GithubReviewPollerAdapter::resolve_repository_full_name(&repo_root)
        .expect_err("a missing configured remote must not fall back to origin");
    assert!(
        missing
            .to_string()
            .contains("push remote `upstream` is not available")
    );

    run_git(
        &repo_root,
        &["config", "akra.githubPushRemote", "../origin"],
    );
    let invalid = GithubReviewPollerAdapter::resolve_repository_full_name(&repo_root)
        .expect_err("an invalid configured remote must not fall back to origin");
    assert!(
        invalid
            .to_string()
            .contains("akra.githubPushRemote is invalid")
    );
    assert!(!invalid.to_string().contains("../origin"));
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn default_origin_must_exist_for_review_repository_discovery() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let _env = EnvVarGuard::apply(&[("AKRA_GITHUB_PUSH_REMOTE", None)]);
    let repo_root = init_git_repo("review-poller-no-origin");

    let error = GithubReviewPollerAdapter::resolve_repository_full_name(&repo_root)
        .expect_err("missing default origin should fail closed");

    assert!(
        error
            .to_string()
            .contains("push remote `origin` is not available")
    );
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn run_git_command_reports_git_stderr_for_invalid_repository() {
    // git failure context should retain stderr so the UI can explain broken origin/worktree state
    // instead of surfacing a bare exit code.
    let repo_root = unique_temp_dir("review-poller-not-git");
    fs::create_dir_all(&repo_root).expect("fixture root should be created");

    let error = GithubReviewPollerAdapter::run_git_command(
        &repo_root,
        &["rev-parse", "--abbrev-ref", "HEAD"],
    )
    .expect_err("git command should fail outside a repository");

    assert!(error.to_string().contains("git rev-parse"));
    assert!(
        error
            .to_string()
            .contains(repo_root.to_string_lossy().as_ref())
    );
    let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn gh_auth_token_reader_uses_cli_output_and_ignores_empty_or_failed_status() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let root = unique_temp_dir("review-poller-gh-auth-token");
    fs::create_dir_all(&root).expect("fixture root should be created");
    let mut gh_program = write_executable_script(
        &root,
        "gh",
        r#"#!/bin/sh
set -eu
printf '  gh-token-123  \n'
"#,
    );
    let token = GithubReviewPollerAdapter::read_gh_auth_token_with_program(
        &root,
        &gh_program,
        NON_TIMEOUT_TEST_WAIT,
    )
    .expect("gh auth token command should be handled");
    assert_eq!(token.as_deref(), Some("gh-token-123"));

    gh_program = write_executable_script(
        &root,
        "gh",
        r#"#!/bin/sh
set -eu
printf '\n'
"#,
    );
    let empty = GithubReviewPollerAdapter::read_gh_auth_token_with_program(
        &root,
        &gh_program,
        NON_TIMEOUT_TEST_WAIT,
    )
    .expect("empty gh token should not fail");
    assert_eq!(empty, None);

    gh_program = write_executable_script(
        &root,
        "gh",
        r#"#!/bin/sh
set -eu
exit 2
"#,
    );
    let failed = GithubReviewPollerAdapter::read_gh_auth_token_with_program(
        &root,
        &gh_program,
        NON_TIMEOUT_TEST_WAIT,
    )
    .expect("failed gh token command should be ignored");
    assert_eq!(failed, None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn local_credential_constructor_does_not_restore_windows_file_scanning_with_legacy_flag() {
    let _guard = env_lock()
        .lock()
        .expect("environment fixture lock should not be poisoned");
    let home_root = unique_temp_dir("review-poller-from-local-home-credential");
    let userprofile_root = unique_temp_dir("review-poller-from-local-userprofile-credential");
    fs::create_dir_all(&home_root).expect("home credential root should exist");
    fs::create_dir_all(&userprofile_root).expect("userprofile credential root should exist");
    fs::write(
        home_root.join(".git-credentials"),
        "https://home:home-token-123@github.com\n",
    )
    .expect("home credential fixture should be written");
    fs::write(
        userprofile_root.join(".git-credentials"),
        "https://userprofile:userprofile-token-123@github.com\n",
    )
    .expect("userprofile credential fixture should be written");
    let _env = EnvVarGuard::apply(&[
        ("AKRA_GITHUB_TOKEN", None),
        ("GH_TOKEN", None),
        ("GITHUB_TOKEN", None),
        ("AKRA_GITHUB_LEGACY_CREDENTIAL_SCAN", Some("1")),
        ("HOME", Some(home_root.to_string_lossy().as_ref())),
        (
            "USERPROFILE",
            Some(userprofile_root.to_string_lossy().as_ref()),
        ),
        ("USER", Some("linux-akra")),
        ("USERNAME", Some("akra")),
    ]);
    let fake_gh_root = unique_temp_dir("review-poller-from-local-windows-failed-gh");
    fs::create_dir_all(&fake_gh_root).expect("fake gh root should be created");
    let gh_program = write_executable_script(
        &fake_gh_root,
        "gh",
        r#"#!/bin/sh
set -eu
exit 2
"#,
    );
    let repo_root = init_git_repo("review-poller-from-local-windows-credential");
    run_git(&repo_root, &["config", "credential.helper", ""]);
    let users_root = unique_temp_dir("review-poller-from-local-windows-users");
    fs::create_dir_all(users_root.join("Alice")).expect("other Windows home should exist");
    fs::create_dir_all(users_root.join("linux-akra"))
        .expect("wrong USER Windows home should exist");
    fs::create_dir_all(users_root.join("akra")).expect("current Windows home should exist");
    fs::write(
        users_root.join("Alice/.git-credentials"),
        "https://alice:alice-token-123@github.com\n",
    )
    .expect("other-user credential fixture should be written");
    fs::write(
        users_root.join("linux-akra/.git-credentials"),
        "https://linux-akra:linux-token-123@github.com\n",
    )
    .expect("wrong-user credential fixture should be written");
    fs::write(
        users_root.join("akra/.git-credentials"),
        "https://akra:akra-token-123@github.com\n",
    )
    .expect("current-user credential fixture should be written");

    let error =
        GithubReviewPollerAdapter::read_local_github_token_with_gh_program(&repo_root, &gh_program)
            .expect_err("legacy flag must not restore Windows credential-file scanning");

    assert!(error.to_string().contains("no longer supported"));
    assert!(!error.to_string().contains("akra-token-123"));
    let _ = fs::remove_dir_all(&fake_gh_root);
    let _ = fs::remove_dir_all(&repo_root);
    let _ = fs::remove_dir_all(&users_root);
    let _ = fs::remove_dir_all(&home_root);
    let _ = fs::remove_dir_all(&userprofile_root);
}

#[test]
fn fetch_json_reports_curl_stderr_for_failed_http_request() {
    let root = unique_temp_dir("review-poller-fetch-json-error");
    fs::create_dir_all(&root).expect("fixture root should be created");
    let script = write_executable_script(
        &root,
        "fake-curl",
        r#"#!/bin/sh
set -eu
cat >/dev/null

echo "api denied" >&2
exit 22
"#,
    );
    let adapter = fake_adapter(&script);

    let error = adapter
        .fetch_json("/repos/acme/widgets/pulls/42")
        .expect_err("curl failure should include stderr");

    assert!(error.to_string().contains("github api request failed"));
    assert!(error.to_string().contains("api denied"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_merge_is_one_put_and_a_refusal_differs_from_no_answer() {
    let root = unique_temp_dir("review-poller-merge");
    fs::create_dir_all(&root).expect("fixture root should be created");
    // 인자를 확인한 뒤 409 로 답한다. 인자가 다르면 curl 이 답을 받지 못한 것처럼 끝난다.
    let script = write_executable_script(
        &root,
        "fake-curl",
        r#"#!/bin/sh
set -eu
cat >/dev/null
case " $* " in
  *" https://api.test/repos/acme/widgets/pulls/42/merge --request PUT "*" --data-binary {\"sha\":\"x\"} "*) ;;
  *) exit 28 ;;
esac
printf 'HTTP/2 409\r\n\r\n{}\nAKRA_VALIDATION_HTTP_STATUS:409'
"#,
    );
    let adapter = fake_adapter(&script);
    let endpoint = "/repos/acme/widgets/pulls/42/merge";

    let (status, answer) = adapter
        .send_pull_request_merge(endpoint, r#"{"sha":"x"}"#)
        .expect("GitHub answered");
    assert_eq!(status, 409);
    assert!(answer.is_err());
    assert!(adapter.send_pull_request_merge(endpoint, "other").is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn fetch_json_reports_curl_spawn_failure_with_url_context() {
    let missing_curl = unique_temp_dir("review-poller-missing-curl").join("missing-curl");
    let adapter = fake_adapter(&missing_curl);

    let error = adapter
        .fetch_json("/repos/acme/widgets/pulls/42")
        .expect_err("missing curl path should fail with context");

    assert!(error.to_string().contains("failed to run"));
    assert!(
        error
            .to_string()
            .contains("https://api.test/repos/acme/widgets/pulls/42")
    );
}

fn unique_temp_dir(prefix: &str) -> std::path::PathBuf {
    // Windows-home test는 실제 user directory를 건드리지 않아야 하므로 현재 epoch timestamp를 붙인
    // process-local temp root를 만들어 fixture 충돌을 피한다. filesystem fallback 테스트가 host 환경을 오염시키지 않게 하는 helper다.
    let unique_suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after unix epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"))
}

fn init_git_repo(prefix: &str) -> PathBuf {
    let repo_root = unique_temp_dir(prefix);
    fs::create_dir_all(&repo_root).expect("git fixture root should be created");
    let output = crate::test_utils::git_command()
        .arg("init")
        .arg(&repo_root)
        .output()
        .expect("git init should run");
    assert!(
        output.status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    run_git(&repo_root, &["config", "user.name", "Akra Test"]);
    run_git(
        &repo_root,
        &["config", "user.email", "akra-test@example.com"],
    );
    run_git(&repo_root, &["commit", "--allow-empty", "-m", "initial"]);
    repo_root
}

fn run_git(repo_root: &Path, args: &[&str]) {
    let output = crate::test_utils::git_command()
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
        .expect("git command should run");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fake_adapter(curl_path: &Path) -> GithubReviewPollerAdapter {
    GithubReviewPollerAdapter {
        curl_path: curl_path.display().to_string(),
        curl_resolution_error: None,
        api_base_url: "https://api.test".to_string(),
        user_agent: "akra-test".to_string(),
        token: "secret-token".to_string(),
        write_login: None,
        subprocess_timeout: NON_TIMEOUT_TEST_WAIT,
    }
}

fn env_lock() -> &'static Mutex<()> {
    crate::test_utils::process_environment_mutex()
}

struct EnvVarGuard {
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl EnvVarGuard {
    fn apply(updates: &[(&'static str, Option<&str>)]) -> Self {
        let saved = updates
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect::<Vec<_>>();
        unsafe {
            for (key, value) in updates {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        unsafe {
            for (key, value) in &self.saved {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

#[test]
fn pull_request_provenance_maps_state_creation_time_and_head() {
    let pr = crate::domain::pr_creation_offer::PrIdentity::new("acme/project", 7).unwrap();
    let response: PullRequestProvenance = serde_json::from_value(serde_json::json!({
        "state": "open",
        "created_at": "2026-12-08T01:00:05Z",
        "title": "ignored",
        "head": {"ref": "feature/one", "sha": "a".repeat(40), "repo": {"full_name": "Acme/Project"}},
        "base": {"ref": "dev", "sha": "b".repeat(40), "repo": {"full_name": "Acme/Project"}}
    }))
    .unwrap();
    let evidence = response.evidence(&pr, 1_796_691_610);
    assert!(evidence.open);
    assert_eq!(evidence.created_at, 1_796_691_605);
    assert_eq!(evidence.head_repository, "Acme/Project");
    assert_eq!(evidence.head_branch, "feature/one");
    assert_eq!(evidence.base_branch, "dev");
    assert_eq!(evidence.observed_at, 1_796_691_610);

    let deleted_fork: PullRequestProvenance = serde_json::from_value(serde_json::json!({
        "state": "closed",
        "created_at": "2026-12-08T01:00:05Z",
        "head": {"ref": "feature/one", "sha": "a".repeat(40), "repo": null},
        "base": {"ref": "dev"}
    }))
    .unwrap();
    let evidence = deleted_fork.evidence(&pr, 1);
    assert!(!evidence.open);
    assert!(evidence.head_repository.is_empty());
}
