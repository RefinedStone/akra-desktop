//! Compatibility path for the native Windows file ownership boundary.
pub use akra_native::private_fs::{
    WINDOWS_FILE_ATTRIBUTE_REPARSE_POINT, WINDOWS_FILE_FLAG_BACKUP_SEMANTICS,
    WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT, WINDOWS_FILE_SHARE_ALL, WINDOWS_GENERIC_READ,
    WINDOWS_GENERIC_WRITE, WINDOWS_READ_CONTROL, WINDOWS_WRITE_DAC, WindowsFileIdentitySnapshot,
    WindowsOwnerOnlySecurityDescriptor, set_windows_private_acl,
    validate_windows_ancestor_directory_identity, validate_windows_existing_git_journal_acl,
    validate_windows_identity_snapshot, validate_windows_owner, validate_windows_path_identity,
    validate_windows_path_identity_only, validate_windows_private_owner_and_acl,
    validate_windows_shared_private_directory, validate_windows_trusted_executable_acl,
    validate_windows_trusted_executable_path_identity, windows_current_user_sid_string,
    windows_file_identity_key, windows_file_identity_snapshot, windows_file_link_count,
    windows_local_app_data_path,
};

const IDENTITY_ATTEMPTS: usize = 8;
const IDENTITY_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(5);

/// The identity check compares timestamps too, so a concurrent writer can fail it once. A replaced object
/// fails every attempt.
pub(crate) fn retry_identity(mut check: impl FnMut() -> anyhow::Result<()>) -> anyhow::Result<()> {
    for _ in 1..IDENTITY_ATTEMPTS {
        if check().is_ok() {
            return Ok(());
        }
        std::thread::sleep(IDENTITY_RETRY_DELAY);
    }
    check()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_retry_accepts_a_transient_failure_and_returns_a_lasting_one() {
        let mut calls = 0;
        let mut fail_first = |failures: usize| {
            calls = 0;
            let result = retry_identity(|| {
                calls += 1;
                anyhow::ensure!(calls > failures, "identity changed");
                Ok(())
            });
            (result.map_err(|error| error.to_string()), calls)
        };
        assert_eq!(fail_first(2), (Ok(()), 3));
        assert_eq!(
            fail_first(usize::MAX),
            (Err("identity changed".into()), IDENTITY_ATTEMPTS)
        );
    }
}
