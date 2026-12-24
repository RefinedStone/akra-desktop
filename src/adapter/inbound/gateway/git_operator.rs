use std::io::Write;

use anyhow::{Context, Result};

/// Desktop 의 짧게 실행되는 operator 도 일반 CLI 와 같은 TOML/env/Git 설정 snapshot 을 쓴다.
pub(super) fn run(args: &[String], stdout: &mut impl Write) -> Result<()> {
    crate::configuration::reject_removed_environment_variables()?;
    let cwd =
        std::env::current_dir().context("failed to resolve Git operator working directory")?;
    let config = crate::configuration::ConfigurationService::resolve_for_startup(&cwd, &[])?;
    crate::configuration::install_process_config(config)?;
    let args = args
        .iter()
        .map(std::ffi::OsString::from)
        .collect::<Vec<_>>();
    crate::adapter::inbound::cli::git_protect::run(&args, stdout, true)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::configuration::{ConfigScope, ConfigurationService, SettingKey};
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(cwd: &Path, args: &[&str]) {
        let output = crate::test_utils::git_command()
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn desktop_operator_loads_toml_integration_branch_before_protect_list() {
        const CHILD: &str = "AKRA_TEST_GIT_OPERATOR_CONFIG";
        if std::env::var_os(CHILD).is_none() {
            let root = crate::test_utils::platform_safe_temp_dir().join(format!(
                "akra-git-operator-config-{}-{:08x}",
                std::process::id(),
                rand::random::<u32>()
            ));
            crate::private_directory::ensure_private_directory(&root).unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap());
            for (name, _) in std::env::vars_os() {
                if name.to_string_lossy().starts_with("AKRA_") || name == "CODEX_THREAD_ID" {
                    child.env_remove(name);
                }
            }
            let output = child
                .args([
                    &format!(
                        "{}::desktop_operator_loads_toml_integration_branch_before_protect_list",
                        module_path!().split_once("::").unwrap().1
                    ),
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .env("AKRA_HOME", root.join("home"))
                .current_dir(&root)
                .output()
                .unwrap();
            let verified = root.join("verified").is_file();
            let _ = fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(verified, "isolated test did not execute");
            return;
        }

        let root = std::env::current_dir().unwrap();
        let repo = root.join("repo");
        let remote = root.join("origin.git");
        let home = root.join("home");
        crate::private_directory::ensure_private_directory(&home).unwrap();
        ConfigurationService::set(
            &root,
            ConfigScope::Global,
            SettingKey::ParallelIntegrationBranch,
            "release/global",
        )
        .unwrap();
        fs::create_dir(&repo).unwrap();
        git(&root, &["init", "--bare", remote.to_str().unwrap()]);
        git(&repo, &["init", "--initial-branch", "main"]);
        git(&repo, &["config", "user.name", "Operator Fixture"]);
        git(&repo, &["config", "user.email", "operator@akra.invalid"]);
        fs::write(repo.join("base"), "base").unwrap();
        git(&repo, &["add", "base"]);
        git(&repo, &["commit", "-m", "base"]);
        git(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&repo, &["push", "origin", "main"]);
        git(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        ConfigurationService::set(
            &repo,
            ConfigScope::Project,
            SettingKey::ParallelIntegrationBranch,
            "release/custom",
        )
        .unwrap();
        std::env::set_current_dir(&repo).unwrap();
        let mut output = Vec::new();
        let _local_push = crate::adapter::outbound::github::automation::LocalPushTestGuard::allow();
        super::run(&["protect".into(), "list".into()], &mut output).unwrap();
        let shown: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(
            shown["automatic"],
            serde_json::json!(["main", "release/custom"])
        );
        assert!(
            !shown["automatic"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("prerelease"))
        );
        fs::write(root.join("verified"), "ok").unwrap();
    }
}
