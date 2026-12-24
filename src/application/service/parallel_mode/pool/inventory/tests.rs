use super::*;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use std::path::PathBuf;

#[test]
fn inventory_reads_a_real_isolated_git_repository() {
    let root = std::env::temp_dir().join(format!(
        "akra-inventory-contract-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir(&root).unwrap();
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let initialized = crate::test_utils::git_command()
        .args(["init", "-q"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(initialized.status.success());
    let records = load(
        &GitParallelModeRuntimeAdapter::new(),
        &root.to_string_lossy(),
    )
    .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        std::fs::canonicalize(&records[0].path).unwrap(),
        std::fs::canonicalize(&root).unwrap()
    );
}
