//! The adapters to the systems outside the kernel: Codex, SQLite, files, Git, GitHub, and others (plan 50).
//! It knows the ports, the platform, and the domain. It does not know the services, the composition, or the
//! inbound adapters. The module paths and the libtest names are the same as before the split.
#![deny(dead_code)]

pub mod adapter;
mod git_subprocess;

use std::path::Path;

use akra_domain::domain;
#[cfg(windows)]
use akra_platform::private_fs;
#[cfg(any(test, feature = "test-support"))]
use akra_platform::test_utils;
use akra_platform::{
    configuration, diagnostics, gateway_endpoint, git_execution_guard, private_directory,
    private_ipc, private_sqlite, process_liveness, runtime_roots, secure_fs, stable_user_data_root,
    subprocess, trusted_executable, workspace_layout_migration,
};
use akra_ports::application;

/// The checkout that this program was built from. The path is lexical, because an installed program does not
/// have the checkout, and the security checks must reject that path there too.
fn source_checkout() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the package is in crates/ of the checkout")
}

#[cfg(test)]
mod tests {
    /// 이 경로는 저장소의 실행 파일을 거부하는 검사의 기준이다. package 가 다른 깊이로 가면 여기서 실패한다.
    #[test]
    fn source_checkout_is_the_workspace_root() {
        let checkout = super::source_checkout();
        assert!(checkout.join("Cargo.lock").is_file());
        assert!(checkout.join("crates/outbound/Cargo.toml").is_file());
    }
}
