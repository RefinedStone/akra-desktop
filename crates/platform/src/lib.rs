//! Host support that the ports, adapters, and services share: configuration, diagnostics, private files,
//! local IPC, and subprocesses (plan 50). It knows the domain and the native crates, and no outer layer.
//! The module names and the libtest names are the same as before the split.
#![deny(dead_code)]

// configuration owns the small, explicitly allow-listed operator settings surface.  Keeping it
// outside individual adapters prevents each entrypoint from inventing a different precedence
// rule for the same setting.
pub mod configuration;
// diagnostics는 CLI/app-server stdout을 오염시키지 않는 선택적 tracing JSONL 관측 hook이다.
pub mod diagnostics;
// Gateway 의 로컬 IPC 이름은 listener 와 Rust 클라이언트가 같이 쓴다.
pub mod gateway_endpoint;
// Windows file identity와 owner-only DACL 처리는 trace/planning 같은 private stores가 공유한다.
#[cfg(windows)]
pub mod private_fs;
// private_directory는 gateway 실행 디렉터리처럼 현재 사용자 전용이어야 하는 디렉터리를 만든다.
pub mod private_directory;
// SQLite 파일과 sidecar의 소유권·identity 경계를 공유한다.
pub mod private_sqlite;
// 저장소와 환경변수에 독립적인 OS 사용자 데이터 경로를 고른다.
pub mod private_ipc;
pub mod stable_user_data_root;
// 사용자 자원(Akra 홈, Codex 홈, Gateway profile)의 위치는 실행 파일의 시작점이 한 번 정한다.
pub mod runtime_roots;
// process liveness is shared by durable local leases that must not reclaim a live owner.
pub mod process_liveness;
pub mod shutdown;
// secure_fs는 설정과 파일 저장소가 함께 쓰는 고정된 경로의 원자적 읽기·쓰기다.
pub mod secure_fs;
// workspace_layout_migration 은 커널 잠금 아래에서 `.codex-exec-loop/`를 `.akra/`로 옮긴다 (#2588).
pub mod workspace_layout_migration;
// git_subprocess는 host-owned Git 명령의 repository/config/environment 격리를 강제한다.
pub mod git_execution_guard;
pub mod git_subprocess;
// panic_observation은 민감 작업 worker의 panic payload만 가리고 일반 panic은 기존 hook으로 위임한다.
pub mod panic_observation;
// subprocess는 외부 CLI 경계의 non-interactive timeout 실행을 모은 helper다.
pub mod subprocess;
// 다른 crate 의 시험도 쓰는 도우미이다. runtime_roots 의 값이 프로세스에 하나이므로 그 값과 같은 crate 에 둔다.
#[cfg(any(test, feature = "test-support"))]
pub mod test_utils;
// trusted executable resolution pins host-owned tools before any repository-controlled PATH entry can run.
pub mod trusted_executable;

use akra_domain::domain;
