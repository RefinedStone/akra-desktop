//! 사용자 자원의 위치이다: Akra 홈, Codex 홈, Windows Gateway 의 profile. 실행 파일의 시작점이 한 번 정한다
//! (plan 50 §6.1). 정하지 않은 프로세스는 오류를 받는다. 기본값이 없으므로, 설정을 잊은 시험은 실제 홈이나 Gateway 를
//! 열지 않고 실패한다.

use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};

/// 값은 쓸 때 계산한다. 그래서 홈을 쓰지 않는 명령은 홈이 없거나 잘못되어도 실패하지 않는다.
pub(crate) struct RuntimeRoots {
    pub(crate) akra_home: fn() -> Result<PathBuf>,
    pub(crate) codex_home: fn() -> Result<PathBuf>,
    #[cfg(windows)]
    pub(crate) gateway_profile_id: fn() -> Result<String>,
}

static ROOTS: OnceLock<RuntimeRoots> = OnceLock::new();

pub(crate) fn install(roots: RuntimeRoots) -> Result<()> {
    ROOTS
        .set(roots)
        .map_err(|_| anyhow!("the runtime roots are already set for this process"))
}

fn installed() -> Result<&'static RuntimeRoots> {
    ROOTS
        .get()
        .context("the runtime roots are not set for this process")
}

pub(crate) fn akra_home() -> Result<PathBuf> {
    (installed()?.akra_home)()
}

pub(crate) fn codex_home() -> Result<PathBuf> {
    (installed()?.codex_home)()
}

#[cfg(windows)]
pub(crate) fn gateway_profile_id() -> Result<String> {
    (installed()?.gateway_profile_id)()
}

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
            Err("codex_unavailable")
        );
    }

    #[test]
    fn the_roots_are_set_once() {
        crate::test_utils::install_test_runtime_roots();
        let before = akra_home().unwrap();
        let second = install(RuntimeRoots {
            akra_home: || Ok(PathBuf::from("/other")),
            codex_home: || Ok(PathBuf::from("/other")),
            #[cfg(windows)]
            gateway_profile_id: || Ok("1".repeat(64)),
        });
        assert!(second.is_err());
        assert_eq!(akra_home().unwrap(), before);
    }
}
