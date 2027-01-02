//! 사용자 자원의 위치이다: Akra 홈, Codex 홈, Windows Gateway 의 profile. 실행 파일의 시작점이 한 번 정한다
//! (plan 50 §6.1). 정하지 않은 프로세스는 오류를 받는다. 기본값이 없으므로, 설정을 잊은 시험은 실제 홈이나 Gateway 를
//! 열지 않고 실패한다.

use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};

/// 값은 쓸 때 계산한다. 그래서 홈을 쓰지 않는 명령은 홈이 없거나 잘못되어도 실패하지 않는다.
pub struct RuntimeRoots {
    pub akra_home: fn() -> Result<PathBuf>,
    pub codex_home: fn() -> Result<PathBuf>,
    #[cfg(windows)]
    pub gateway_profile_id: fn() -> Result<String>,
}

static ROOTS: OnceLock<RuntimeRoots> = OnceLock::new();

pub fn install(roots: RuntimeRoots) -> Result<()> {
    ROOTS
        .set(roots)
        .map_err(|_| anyhow!("the runtime roots are already set for this process"))
}

fn installed() -> Result<&'static RuntimeRoots> {
    ROOTS
        .get()
        .context("the runtime roots are not set for this process")
}

/// 시험 빌드에서 위치를 정하지 않은 프로세스를 거절할 때 쓴다 (`test_utils::unit_test_user_home`).
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn ensure_installed() -> Result<()> {
    installed().map(drop)
}

pub fn akra_home() -> Result<PathBuf> {
    (installed()?.akra_home)()
}

pub fn codex_home() -> Result<PathBuf> {
    (installed()?.codex_home)()
}

#[cfg(windows)]
pub fn gateway_profile_id() -> Result<String> {
    (installed()?.gateway_profile_id)()
}

#[cfg(test)]
mod tests {
    use super::*;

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
