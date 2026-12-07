use super::*;
use std::fs;
use std::path::PathBuf;

const CONTENT: &[u8] = b"sealed output\0with bytes\xff";

struct Fixture {
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let path = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-private-removal-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>(),
        ));
        crate::private_directory::ensure_private_directory(&path).unwrap();
        let path = fs::canonicalize(path).unwrap();
        let fixture = Self { path };
        fixture.write("artifact", CONTENT);
        fixture
    }

    fn directory(&self) -> PinnedPrivateDirectory {
        PinnedPrivateDirectory::open(&self.path, false).unwrap()
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let directory = self.directory();
        let mut temporary =
            crate::stable_file::TemporaryFile::create(&directory, "capture").unwrap();
        temporary.write_all(bytes).unwrap();
        temporary.publish_noreplace(name).unwrap();
    }

    fn observation(&self) -> PrivateFileObservation {
        observe_private_file(&self.directory(), "artifact", 1024).unwrap()
    }

    fn prepare(&self, observed: &PrivateFileObservation) -> PreparedPrivateFileRemoval {
        PreparedPrivateFileRemoval::prepare(self.directory(), "artifact", observed, 1024).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn observed_private_file_is_removed_and_parent_identity_survives_normal_unlink() {
    let fixture = Fixture::new();
    let observed = fixture.observation();
    assert_eq!(observed.size_bytes, CONTENT.len() as u64);
    assert_eq!(observed.sha256, format!("{:x}", Sha256::digest(CONTENT)));
    let prepared = fixture.prepare(&observed);
    assert_eq!(prepared.observation(), &observed);
    prepared.revalidate().unwrap();
    assert_eq!(
        prepared.remove(),
        PrivateFileRemovalObservation::ObservedRemoval
    );
    assert!(!fixture.path.join("artifact").exists());
    let parent = platform::parent_identity(&fixture.directory()).unwrap();
    assert_eq!(parent.1, observed.parent_key);
    assert_eq!(parent.2, observed.parent_recovery_key);
    let recovered =
        PreparedPrivateFileRecovery::prepare(fixture.directory(), "artifact", &observed)
            .unwrap()
            .observe_absence();
    if observed.parent_recovery_key.is_some() {
        assert_eq!(recovered, PrivateFileRecoveryObservation::ObservedAbsence);
    } else {
        assert_eq!(
            recovered,
            PrivateFileRecoveryObservation::Unknown(
                RemovalUnknownReason::RecoveryIdentityUnavailable,
            )
        );
    }
}

#[test]
fn replacement_with_identical_bytes_does_not_match_the_observed_file() {
    let fixture = Fixture::new();
    let observed = fixture.observation();
    // Retain the old object under a different name so its identity cannot be reused.
    fs::rename(fixture.path.join("artifact"), fixture.path.join("previous")).unwrap();
    fixture.write("artifact", CONTENT);
    assert!(
        PreparedPrivateFileRemoval::prepare(fixture.directory(), "artifact", &observed, 1024,)
            .is_err()
    );
    assert_eq!(fs::read(fixture.path.join("artifact")).unwrap(), CONTENT);
    assert_eq!(fs::read(fixture.path.join("previous")).unwrap(), CONTENT);
}

#[test]
fn wrong_content_size_or_hash_and_bounded_overflow_never_delete() {
    let fixture = Fixture::new();
    let observed = fixture.observation();
    for changed in [
        PrivateFileObservation {
            size_bytes: observed.size_bytes + 1,
            ..observed.clone()
        },
        PrivateFileObservation {
            sha256: "0".repeat(64),
            ..observed.clone()
        },
    ] {
        assert!(
            PreparedPrivateFileRemoval::prepare(fixture.directory(), "artifact", &changed, 1024,)
                .is_err()
        );
    }
    assert!(observe_private_file(&fixture.directory(), "artifact", 1).is_err());
    assert!(observe_private_file(&fixture.directory(), "artifact", 0).is_err());
    assert_eq!(fs::read(fixture.path.join("artifact")).unwrap(), CONTENT);
}

#[test]
fn hardlinks_and_non_files_are_rejected_without_removal() {
    let fixture = Fixture::new();
    fs::hard_link(fixture.path.join("artifact"), fixture.path.join("alias")).unwrap();
    assert!(observe_private_file(&fixture.directory(), "artifact", 1024).is_err());
    assert_eq!(fs::read(fixture.path.join("alias")).unwrap(), CONTENT);
    let directory = fixture.directory().child("child", true).unwrap();
    drop(directory);
    assert!(observe_private_file(&fixture.directory(), "child", 1024).is_err());
    assert!(fixture.path.join("child").is_dir());
}

#[test]
fn recovery_requires_original_parent_generation_and_does_not_treat_presence_as_absence() {
    let fixture = Fixture::new();
    let observed = fixture.observation();
    let mut missing_generation = observed.clone();
    missing_generation.parent_recovery_key = None;
    assert_eq!(
        PreparedPrivateFileRecovery::prepare(fixture.directory(), "artifact", &missing_generation)
            .unwrap()
            .observe_absence(),
        PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::RecoveryIdentityUnavailable),
    );
    if observed.parent_recovery_key.is_some() {
        assert_eq!(
            PreparedPrivateFileRecovery::prepare(fixture.directory(), "artifact", &observed)
                .unwrap()
                .observe_absence(),
            PrivateFileRecoveryObservation::Present,
        );
    }
    if let Some(key) = observed.parent_recovery_key.as_ref() {
        let mut wrong_generation = observed.clone();
        wrong_generation.parent_recovery_key = Some(format!("{key}:replaced"));
        assert_eq!(
            PreparedPrivateFileRecovery::prepare(
                fixture.directory(),
                "artifact",
                &wrong_generation
            )
            .unwrap()
            .observe_absence(),
            PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::ParentChanged),
        );
    }
    let mut changed = observed;
    changed.parent_key.push_str(":replaced");
    assert!(
        PreparedPrivateFileRecovery::prepare(fixture.directory(), "artifact", &changed).is_err()
    );
    assert_eq!(fs::read(fixture.path.join("artifact")).unwrap(), CONTENT);
}

#[cfg(unix)]
#[test]
fn unix_same_inode_content_change_and_path_replacement_fail_at_consumption() {
    let fixture = Fixture::new();
    let observed = fixture.observation();
    let prepared = fixture.prepare(&observed);
    fs::write(fixture.path.join("artifact"), b"changed sealed content").unwrap();
    assert!(prepared.revalidate().is_err());
    assert!(matches!(
        prepared.remove(),
        PrivateFileRemovalObservation::Unknown(_)
    ));
    assert_eq!(
        fs::read(fixture.path.join("artifact")).unwrap(),
        b"changed sealed content"
    );

    let observed = fixture.observation();
    let prepared = fixture.prepare(&observed);
    fs::rename(fixture.path.join("artifact"), fixture.path.join("previous")).unwrap();
    fixture.write("artifact", CONTENT);
    assert!(matches!(
        prepared.remove(),
        PrivateFileRemovalObservation::Unknown(_)
    ));
    assert_eq!(fs::read(fixture.path.join("artifact")).unwrap(), CONTENT);
}

#[cfg(unix)]
#[test]
fn unix_symlink_fifo_permissions_and_replaced_parent_are_rejected() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let fixture = Fixture::new();
    symlink(fixture.path.join("artifact"), fixture.path.join("link")).unwrap();
    assert!(observe_private_file(&fixture.directory(), "link", 1024).is_err());
    let name = std::ffi::CString::new("fifo").unwrap();
    use std::os::fd::AsRawFd;
    // SAFETY: one fixture-owned name is created relative to the owned directory.
    assert_eq!(
        unsafe {
            libc::mkfifoat(
                fixture.directory().handle().as_raw_fd(),
                name.as_ptr(),
                0o600,
            )
        },
        0
    );
    assert!(observe_private_file(&fixture.directory(), "fifo", 1024).is_err());
    fs::set_permissions(
        fixture.path.join("artifact"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert!(observe_private_file(&fixture.directory(), "artifact", 1024).is_err());
    fs::set_permissions(
        fixture.path.join("artifact"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();

    let observed = fixture.observation();
    let prepared = fixture.prepare(&observed);
    let moved = fixture.path.with_extension("moved");
    fs::rename(&fixture.path, &moved).unwrap();
    crate::private_directory::ensure_private_directory(&fixture.path).unwrap();
    assert!(matches!(
        prepared.remove(),
        PrivateFileRemovalObservation::Unknown(_)
    ));
    assert_eq!(fs::read(moved.join("artifact")).unwrap(), CONTENT);
    fs::remove_dir_all(moved).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_prepared_handle_denies_writers_and_renames_until_consumed() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new();
    let observed = fixture.observation();
    let prepared = fixture.prepare(&observed);
    assert!(
        fs::OpenOptions::new()
            .write(true)
            .share_mode(crate::private_fs::WINDOWS_FILE_SHARE_ALL)
            .open(fixture.path.join("artifact"))
            .is_err()
    );
    assert!(fs::rename(fixture.path.join("artifact"), fixture.path.join("renamed")).is_err());
    assert!(fs::rename(&fixture.path, fixture.path.with_extension("moved")).is_err());
    assert_eq!(
        prepared.remove(),
        PrivateFileRemovalObservation::ObservedRemoval
    );
}

#[cfg(windows)]
#[test]
fn windows_retained_reader_leaves_delete_pending_unknown_then_recovery_observes_absence() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new();
    let observed = fixture.observation();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(crate::private_fs::WINDOWS_FILE_SHARE_ALL)
        .open(fixture.path.join("artifact"))
        .unwrap();
    let prepared = fixture.prepare(&observed);
    assert!(matches!(
        prepared.remove(),
        PrivateFileRemovalObservation::Unknown(_)
    ));
    let pending = PreparedPrivateFileRecovery::prepare(fixture.directory(), "artifact", &observed)
        .unwrap()
        .observe_absence();
    assert!(matches!(
        pending,
        PrivateFileRecoveryObservation::Unknown(_)
    ));
    drop(reader);
    assert_eq!(
        PreparedPrivateFileRecovery::prepare(fixture.directory(), "artifact", &observed)
            .unwrap()
            .observe_absence(),
        PrivateFileRecoveryObservation::ObservedAbsence,
    );
}
