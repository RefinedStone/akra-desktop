//! akra-gateway 의 로컬 IPC 이름이다. Gateway listener 와 Rust 클라이언트(`akra mcp`)가 같이 쓴다.
//! - unix: `$AKRA_HOME/run/gateway.sock`
//! - Windows: `\\.\pipe\akra-gateway-<사용자 SID>-<authority profile ID>`.

#[cfg(unix)]
use std::path::{Path, PathBuf};

use anyhow::Result;

/// The stop operation has its own one-request path, not a relayed host method.
pub(crate) const STOP_PATH: &str = "/host/akra-lifecycle";
pub(crate) const STOP_REQUEST: &str =
    r#"{"jsonrpc":"2.0","id":1,"method":"akra/gateway/stop","params":{}}"#;

pub(crate) const INSTANCE_LOCK_FILE_NAME: &str = "gateway.lock";
pub(crate) const RUN_DIRECTORY_NAME: &str = "run";
#[cfg(unix)]
const SOCKET_FILE_NAME: &str = "gateway.sock";

#[cfg(unix)]
pub(crate) fn unix_socket_path(run_dir: &Path) -> PathBuf {
    run_dir.join(SOCKET_FILE_NAME)
}

#[cfg(windows)]
pub(crate) fn windows_pipe_name(profile_id: &str) -> Result<String> {
    anyhow::ensure!(
        crate::domain::provider_credentials::valid_profile_id(profile_id),
        "invalid Gateway authority profile"
    );
    Ok(format!(
        r"\\.\pipe\akra-gateway-{}-{profile_id}",
        crate::private_fs::windows_current_user_sid_string()?
    ))
}

/// Resolves the endpoint without creating profile directories or acquiring ownership.
/// The same read-only authority profile identity is used by the listener and native helpers.
/// 위치는 프로세스의 시작점이 정한 값에서 나온다. 단위 시험은 임시 값을 정하므로 개발자의 실제 Gateway 에 붙지 않는다.
/// 실제 조립으로 도는 시험(CLI, admin 의 초기화 등)이 Gateway 클라이언트를 지나기 때문이다 (plan 18 K4-9a).
pub(crate) fn client_endpoint() -> Result<String> {
    #[cfg(unix)]
    {
        let run_dir = crate::runtime_roots::akra_home()?.join(RUN_DIRECTORY_NAME);
        Ok(unix_socket_path(&run_dir).display().to_string())
    }
    #[cfg(windows)]
    {
        windows_pipe_name(&crate::runtime_roots::gateway_profile_id()?)
    }
}
