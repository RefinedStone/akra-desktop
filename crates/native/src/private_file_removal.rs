//! Policy-free removal of one observed private file through owned native handles.
//!
//! Callers persist intent and exclude their own readers before consuming a prepared
//! capability. Observations do not grant deletion authority. Unix's final name check
//! plus unlinkat is not an atomic compare-and-unlink against the same OS principal.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::private_path::PinnedPrivateDirectory;

#[cfg(unix)]
#[path = "private_file_removal/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "private_file_removal/windows.rs"]
mod platform;
#[cfg(not(any(unix, windows)))]
#[path = "private_file_removal/unsupported.rs"]
mod platform;
#[cfg(test)]
#[path = "private_file_removal/tests.rs"]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivateFilePlatform {
    Windows,
    Unix,
}

/// Bounded host-generated identities, with no pathname. Parent timestamps that
/// change when a child is removed never participate in parent identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateFileObservation {
    pub platform: PrivateFilePlatform,
    pub parent_key: String,
    pub parent_recovery_key: Option<String>,
    pub file_key: String,
    pub file_change_key: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalUnknownReason {
    NativeUnavailable,
    ParentChanged,
    FileChanged,
    ContentChanged,
    DeletePending,
    AbsenceUnconfirmed,
    RecoveryIdentityUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivateFileRemovalObservation {
    ObservedRemoval,
    Unknown(RemovalUnknownReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivateFileRecoveryObservation {
    ObservedAbsence,
    Present,
    Unknown(RemovalUnknownReason),
}

/// Existing-only and read-only. The caller keeps its authority reader lock around
/// this entire open, bounded hash and identity check.
pub fn observe_private_file(
    directory: &PinnedPrivateDirectory,
    name: &str,
    max_bytes: u64,
) -> Result<PrivateFileObservation> {
    directory.file_path(name)?;
    directory.verify()?;
    let file = platform::open_file(directory, name, false)?;
    observe_held(directory, name, &file, max_bytes)
}

/// Owns the exact file and ancestor chain; neither serializable nor cloneable.
pub struct PreparedPrivateFileRemoval {
    directory: PinnedPrivateDirectory,
    name: String,
    file: File,
    observation: PrivateFileObservation,
    max_bytes: u64,
}

impl PreparedPrivateFileRemoval {
    pub fn prepare(
        directory: PinnedPrivateDirectory,
        name: &str,
        expected: &PrivateFileObservation,
        max_bytes: u64,
    ) -> Result<Self> {
        directory.file_path(name)?;
        directory.verify()?;
        let file = platform::open_file(&directory, name, true)?;
        let observation = observe_held(&directory, name, &file, max_bytes)?;
        if &observation != expected {
            bail!("private file changed after observation");
        }
        Ok(Self {
            directory,
            name: name.into(),
            file,
            observation,
            max_bytes,
        })
    }

    pub fn observation(&self) -> &PrivateFileObservation {
        &self.observation
    }

    pub fn revalidate(&self) -> Result<()> {
        self.check().map_err(|reason| {
            anyhow::anyhow!("prepared private file validation failed: {reason:?}")
        })
    }

    /// Repeats checks at the final mutation boundary, then consumes the handles.
    /// Success means removal plus observed absence, not a database commit, disk
    /// space reclamation or power-loss durability on every filesystem.
    pub fn remove(self) -> PrivateFileRemovalObservation {
        if let Err(reason) = self.check() {
            return PrivateFileRemovalObservation::Unknown(reason);
        }
        platform::remove(&self.directory, &self.name, self.file)
    }

    fn check(&self) -> std::result::Result<(), RemovalUnknownReason> {
        self.directory
            .verify()
            .map_err(|_| RemovalUnknownReason::ParentChanged)?;
        let current = observe_held(&self.directory, &self.name, &self.file, self.max_bytes)
            .map_err(|_| RemovalUnknownReason::FileChanged)?;
        if current.platform != self.observation.platform
            || current.parent_key != self.observation.parent_key
            || current.parent_recovery_key != self.observation.parent_recovery_key
        {
            return Err(RemovalUnknownReason::ParentChanged);
        }
        if current.file_key != self.observation.file_key
            || current.file_change_key != self.observation.file_change_key
        {
            return Err(RemovalUnknownReason::FileChanged);
        }
        if current.size_bytes != self.observation.size_bytes
            || current.sha256 != self.observation.sha256
        {
            return Err(RemovalUnknownReason::ContentChanged);
        }
        Ok(())
    }
}

/// Separate consuming read-only capability. Only a caller with durable original
/// intent may construct this; it cannot turn an unproven missing name into refund.
pub struct PreparedPrivateFileRecovery {
    directory: PinnedPrivateDirectory,
    name: String,
    original: PrivateFileObservation,
}

impl PreparedPrivateFileRecovery {
    pub fn prepare(
        directory: PinnedPrivateDirectory,
        name: &str,
        original: &PrivateFileObservation,
    ) -> Result<Self> {
        directory.file_path(name)?;
        directory.verify()?;
        let (platform, parent_key, _) = platform::parent_identity(&directory)?;
        if platform != original.platform || parent_key != original.parent_key {
            bail!("private recovery parent changed");
        }
        Ok(Self {
            directory,
            name: name.into(),
            original: original.clone(),
        })
    }

    pub fn observe_absence(self) -> PrivateFileRecoveryObservation {
        let Some(expected_recovery_key) = &self.original.parent_recovery_key else {
            return PrivateFileRecoveryObservation::Unknown(
                RemovalUnknownReason::RecoveryIdentityUnavailable,
            );
        };
        if self.directory.verify().is_err() {
            return PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::ParentChanged);
        }
        let Ok((platform, key, recovery_key)) = platform::parent_identity(&self.directory) else {
            return PrivateFileRecoveryObservation::Unknown(
                RemovalUnknownReason::NativeUnavailable,
            );
        };
        if platform != self.original.platform
            || key != self.original.parent_key
            || recovery_key.as_ref() != Some(expected_recovery_key)
        {
            return PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::ParentChanged);
        }
        let result = platform::observe_absence(&self.directory, &self.name);
        if self.directory.verify().is_err() {
            return PrivateFileRecoveryObservation::Unknown(RemovalUnknownReason::ParentChanged);
        }
        result
    }
}

fn observe_held(
    directory: &PinnedPrivateDirectory,
    name: &str,
    file: &File,
    max_bytes: u64,
) -> Result<PrivateFileObservation> {
    if max_bytes == 0 {
        bail!("private file observation requires a positive byte limit");
    }
    directory.verify()?;
    platform::verify_named_file(directory, name, file)?;
    let before = platform::file_identity(file)?;
    let (platform, parent_key, parent_recovery_key) = platform::parent_identity(directory)?;
    let mut reader = file;
    reader.seek(SeekFrom::Start(0))?;
    let mut digest = Sha256::new();
    let mut size_bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let remaining = max_bytes
            .checked_sub(size_bytes)
            .context("private file exceeds its byte limit")?;
        let count = reader.read(&mut buffer[..remaining.saturating_add(1).min(65536) as usize])?;
        if count == 0 {
            break;
        }
        size_bytes = size_bytes
            .checked_add(count as u64)
            .context("private file size overflow")?;
        if size_bytes > max_bytes {
            bail!("private file exceeds its byte limit");
        }
        digest.update(&buffer[..count]);
    }
    if size_bytes == 0 || file.metadata()?.len() != size_bytes {
        bail!("private file is empty or changed size during observation");
    }
    platform::verify_named_file(directory, name, file)?;
    if platform::file_identity(file)? != before {
        bail!("private file changed while hashing");
    }
    if platform::parent_identity(directory)?
        != (platform, parent_key.clone(), parent_recovery_key.clone())
    {
        bail!("private parent changed while hashing");
    }
    directory.verify()?;
    Ok(PrivateFileObservation {
        platform,
        parent_key,
        parent_recovery_key,
        file_key: before.0,
        file_change_key: before.1,
        size_bytes,
        sha256: format!("{:x}", digest.finalize()),
    })
}
