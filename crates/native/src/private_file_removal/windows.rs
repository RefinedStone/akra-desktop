use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;

use crate::private_fs::{
    WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT, WINDOWS_FILE_SHARE_ALL, WINDOWS_GENERIC_READ,
    WINDOWS_READ_CONTROL, validate_windows_path_identity, validate_windows_private_owner_and_acl,
    windows_file_change_key, windows_file_identity_key,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
};

pub(super) fn open_file(
    directory: &PinnedPrivateDirectory,
    name: &str,
    removal: bool,
) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .access_mode(WINDOWS_GENERIC_READ | WINDOWS_READ_CONTROL | if removal { DELETE } else { 0 })
        .share_mode(if removal {
            FILE_SHARE_READ
        } else {
            WINDOWS_FILE_SHARE_ALL
        })
        .custom_flags(WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT)
        .open(directory.path().join(name))
}

pub(super) fn file_identity(file: &File) -> Result<(String, String)> {
    Ok((
        windows_file_identity_key(file)?,
        windows_file_change_key(file)?,
    ))
}

pub(super) fn verify_named_file(
    directory: &PinnedPrivateDirectory,
    name: &str,
    file: &File,
) -> Result<()> {
    directory.verify()?;
    let path = directory.file_path(name)?;
    validate_windows_path_identity(&path, file, false)?;
    validate_windows_private_owner_and_acl(&path, file)?;
    directory.verify()
}

pub(super) fn parent_identity(
    directory: &PinnedPrivateDirectory,
) -> Result<(PrivateFilePlatform, String, Option<String>)> {
    let key = windows_file_identity_key(directory.handle())?;
    // Creation belongs to the stable object key; child-dependent directory size,
    // LastWriteTime and ChangeTime are deliberately absent.
    Ok((PrivateFilePlatform::Windows, key.clone(), Some(key)))
}

pub(super) fn observe_absence(
    directory: &PinnedPrivateDirectory,
    name: &str,
) -> PrivateFileRecoveryObservation {
    match open_file(directory, name, false) {
        Ok(_) => PrivateFileRecoveryObservation::Present,
        // Only a missing final name counts. A path-not-found error could concern
        // an ancestor, and access denied may be a delete-pending name.
        Err(error) if error.raw_os_error() == Some(2) => {
            PrivateFileRecoveryObservation::ObservedAbsence
        }
        Err(error) if error.raw_os_error() == Some(303) => {
            PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::DeletePending)
        }
        Err(_) => PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::AbsenceUnconfirmed),
    }
}

pub(super) fn remove(
    directory: &PinnedPrivateDirectory,
    name: &str,
    file: File,
) -> PrivateFileRemovalObservation {
    if verify_named_file(directory, name, &file).is_err() {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::FileChanged);
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: DELETE was requested on this exact owned handle; the input structure
    // remains live. The name is never used as the deletion primitive.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::NativeUnavailable);
    }
    // Close the deletion handle before inspecting the retained parent's name.
    drop(file);
    if directory.verify().is_err() {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::ParentChanged);
    }
    let absence = observe_absence(directory, name);
    if directory.verify().is_err() {
        return PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::ParentChanged);
    }
    // Windows directory verification is not a directory fsync/power-loss guarantee.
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
