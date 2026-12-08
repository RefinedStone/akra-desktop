use super::*;

pub(super) fn open_file(_: &PinnedPrivateDirectory, _: &str, _: bool) -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "private file removal is unsupported",
    ))
}
pub(super) fn file_identity(_: &File) -> Result<(String, String)> {
    bail!("private file removal is unsupported")
}
pub(super) fn verify_named_file(_: &PinnedPrivateDirectory, _: &str, _: &File) -> Result<()> {
    bail!("private file removal is unsupported")
}
pub(super) fn parent_identity(
    _: &PinnedPrivateDirectory,
) -> Result<(PrivateFilePlatform, String, Option<String>)> {
    bail!("private file removal is unsupported")
}
pub(super) fn observe_absence(
    _: &PinnedPrivateDirectory,
    _: &str,
) -> PrivateFileRecoveryObservation {
    PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::NativeUnavailable)
}
pub(super) fn remove(
    _: &PinnedPrivateDirectory,
    _: &str,
    _: File,
) -> PrivateFileRemovalObservation {
    PrivateFileRemovalObservation::Unknown(RemovalUnknownReason::NativeUnavailable)
}
