//! 값은 `akra-platform` 이 가진다. 정하지 않은 상태를 바깥 계층에서 보는 시험은 그 계층이 보이는 루트에 둔다.
pub(crate) use akra_platform::runtime_roots::*;

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD_ENV: &str = "AKRA_TEST_RUNTIME_ROOTS_UNSET";

    /// 값은 프로세스에 하나이고 다른 시험이 이미 정했을 수 있다. 그래서 정하지 않은 상태는 자식 프로세스에서 본다.
    #[test]
    fn a_process_that_does_not_set_the_roots_gets_an_error() {
        if std::env::var_os(CHILD_ENV).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "runtime_roots::tests::a_process_that_does_not_set_the_roots_gets_an_error",
                ])
                .env(CHILD_ENV, "1")
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let errors = [
            akra_home().unwrap_err(),
            codex_home().unwrap_err(),
            crate::gateway_endpoint::client_endpoint().unwrap_err(),
            crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter::authority_home_root()
                .unwrap_err(),
        ];
        for error in errors {
            assert_eq!(
                error.to_string(),
                "the runtime roots are not set for this process"
            );
        }
        // Codex 홈이 없으면 app-server 프로세스를 띄우기 전에 끝난다.
        assert_eq!(
            crate::adapter::outbound::app_server::codex_thread::CodexThreadBackend::default()
                .readiness(),
            Err("codex_unavailable".into())
        );
    }
}
