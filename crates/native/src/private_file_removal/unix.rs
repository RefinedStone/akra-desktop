use super::*;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;

pub(super) fn open_file(
    directory: &PinnedPrivateDirectory,
    name: &str,
    _removal: bool,
) -> std::io::Result<File> {
    let name = CString::new(name)?;
    // SAFETY: the parent descriptor and validated single component remain live.
    let fd = unsafe {
        libc::openat(
            directory.handle().as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: successful openat returns one newly owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn validate(file: &File) -> Result<std::fs::Metadata> {
    let metadata = file.metadata()?;
    // SAFETY: geteuid has no preconditions.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.nlink() != 1
        || metadata.mode() & 0o7777 != 0o600
    {
        bail!("removal requires an owned private regular file with one link");
    }
    Ok(metadata)
}

pub(super) fn file_identity(file: &File) -> Result<(String, String)> {
    let metadata = validate(file)?;
    Ok((
        format!("unix:{}:{}", metadata.dev(), metadata.ino()),
        format!(
            "unix:{}:{}:{}:{}:{}:{}:{}:{}",
            metadata.mode(),
            metadata.uid(),
            metadata.nlink(),
            metadata.len(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec(),
        ),
    ))
}

pub(super) fn verify_named_file(
    directory: &PinnedPrivateDirectory,
    name: &str,
    file: &File,
) -> Result<()> {
    directory.verify()?;
    let expected = file_identity(file)?;
    let current = open_file(directory, name, false)?;
    if file_identity(&current)? != expected {
        bail!("private file entry changed");
    }
    directory.verify()
}

pub(super) fn parent_identity(
    directory: &PinnedPrivateDirectory,
) -> Result<(PrivateFilePlatform, String, Option<String>)> {
    let metadata = directory.handle().metadata()?;
    if !metadata.is_dir() {
        bail!("private removal parent is not a directory");
    }
    let key = format!("unix:{}:{}", metadata.dev(), metadata.ino());
    Ok((
        PrivateFilePlatform::Unix,
        key.clone(),
        parent_birth_key(&metadata, &key),
    ))
}

// Metadata::created uses the native birth/creation field and reports unsupported
// filesystems as an error. Never substitute mtime/ctime or dev+ino alone.
fn parent_birth_key(metadata: &std::fs::Metadata, key: &str) -> Option<String> {
    let birth = metadata
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    if birth.is_zero() {
        return None;
    }
    Some(format!(
        "{key}:birth:{}:{}",
        birth.as_secs(),
        birth.subsec_nanos()
    ))
}

pub(super) fn observe_absence(
    directory: &PinnedPrivateDirectory,
    name: &str,
) -> PrivateFileRecoveryObservation {
    let Ok(name) = CString::new(name) else {
        return PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::AbsenceUnconfirmed);
    };
    let mut value = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: the held parent and name remain live; no symlink is followed.
    let result = unsafe {
        libc::fstatat(
            directory.handle().as_raw_fd(),
            name.as_ptr(),
            value.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        PrivateFileRecoveryObservation::Present
    } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
        PrivateFileRecoveryObservation::ObservedAbsence
    } else {
        PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::AbsenceUnconfirmed)
    }
}

pub(super) fn remove(
    directory: &PinnedPrivateDirectory,
    name: &str,
    file: File,
) -> PrivateFileRemovalObservation {
    // The common capability just rechecked bytes and the named/held identities.
    // This final native check narrows, but cannot eliminate, a same-user rename race.
    if verify_named_file(directory, name, &file).is_err() {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::FileChanged);
    }
    let Ok(before) = file.metadata() else {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::NativeUnavailable);
    };
    let Ok(name_c) = CString::new(name) else {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::NativeUnavailable);
    };
    // SAFETY: unlinkat targets one fixed name relative to the owned parent descriptor.
    if unsafe { libc::unlinkat(directory.handle().as_raw_fd(), name_c.as_ptr(), 0) } != 0 {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::NativeUnavailable);
    }
    // Full pre-delete identity requires nlink=1 and a name, so cannot be reused here.
    let Ok(after) = file.metadata() else {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::AbsenceUnconfirmed);
    };
    if !after.is_file()
        || after.dev() != before.dev()
        || after.ino() != before.ino()
        || after.nlink() != 0
    {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::FileChanged);
    }
    drop(file);
    if directory.sync().is_err() {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::ParentChanged);
    }
    let absence = observe_absence(directory, name);
    if directory.verify().is_err() {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::ParentChanged);
    }
    match absence {
        PrivateFileRecoveryObservation::ObservedAbsence => {
            PrivateFileRemovalObservation::ObservedRemoval
        }
        PrivateFileRecoveryObservation::Present => {
            PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::AbsenceUnconfirmed)
        }
        PrivateFileRecoveryObservation::Unknown(reason) => {
            PrivateFileRemovalObservation::Unknown(reason)
        }
    }
}
