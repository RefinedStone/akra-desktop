//! macOS volumes: the catalog, the identity of an open root, and the folders that a scan leaves closed.
use super::native::NativeMetadata;
use crate::domain::storage_analysis::StorageVolume;
use anyhow::{Result, bail};
use std::{
    ffi::{CStr, OsStr},
    fs::File,
    os::{
        fd::AsRawFd,
        macos::fs::MetadataExt as _,
        unix::{ffi::OsStrExt, fs::MetadataExt as _},
    },
    path::{Component, Path, PathBuf},
};

const SF_DATALESS: u32 = 0x4000_0000;

fn mounts() -> Result<Vec<libc::statfs>> {
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // A volume that is mounted between the two calls is absent until the next call.
    let mut list = Vec::<libc::statfs>::with_capacity(count as usize);
    let bytes = libc::c_int::try_from(count as usize * std::mem::size_of::<libc::statfs>())?;
    let filled = unsafe { libc::getfsstat(list.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    if filled < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    unsafe { list.set_len((filled as usize).min(count as usize)) };
    Ok(list)
}

fn mount_point(mount: &libc::statfs) -> PathBuf {
    let name = unsafe { CStr::from_ptr(mount.f_mntonname.as_ptr()) };
    PathBuf::from(OsStr::from_bytes(name.to_bytes()))
}

/// A folder where another volume is attached. It is not a part of the scanned volume.
pub(super) fn is_mount_point(path: &Path) -> bool {
    mounts().is_ok_and(|mounts| mounts.iter().any(|mount| mount_point(mount) == path))
}

/// The startup volume and the attached local volumes that the Finder shows.
pub(super) fn list_volumes() -> Result<Vec<StorageVolume>> {
    let mut volumes = Vec::new();
    for mount in mounts()? {
        let path = mount_point(&mount);
        let has = |flag: libc::c_int| mount.f_flags & flag as u32 != 0;
        let startup = path == Path::new("/");
        // The startup volume is mounted read-only. Another read-only volume is a disk image or a snapshot.
        if !startup && (!has(libc::MNT_LOCAL) || has(libc::MNT_DONTBROWSE) || has(libc::MNT_RDONLY))
        {
            continue;
        }
        let Ok(id) = File::open(&path)
            .map_err(anyhow::Error::from)
            .and_then(|root| volume_id(&root))
        else {
            continue;
        };
        let label = match path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => "/".into(),
        };
        let bytes = |blocks: u64| {
            blocks
                .checked_mul(mount.f_bsize.into())
                .map(|v| v.to_string())
        };
        volumes.push(StorageVolume {
            id,
            label,
            root_path: path.to_string_lossy().into_owned(),
            kind: if startup { "local" } else { "removable" }.into(),
            supported: true,
            capacity_bytes: bytes(mount.f_blocks),
            available_bytes: bytes(mount.f_bavail),
        });
    }
    volumes.sort_by(|a, b| a.root_path.cmp(&b.root_path));
    Ok(volumes)
}

/// The volume UUID stays the same after a restart; a device number does not.
pub(super) fn volume_id(root: &File) -> Result<String> {
    #[repr(C)]
    #[derive(Default)]
    struct Answer {
        length: u32,
        uuid: [u8; 16],
    }
    let mut request: libc::attrlist = unsafe { std::mem::zeroed() };
    request.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
    request.volattr = libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID;
    let mut answer = Answer::default();
    let size = std::mem::size_of::<Answer>();
    let status = unsafe {
        libc::fgetattrlist(
            root.as_raw_fd(),
            (&raw mut request).cast(),
            (&raw mut answer).cast(),
            size,
            0,
        )
    };
    if status != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if answer.length as usize != size || answer.uuid == [0; 16] {
        bail!("storage_volume_unverified");
    }
    let hex: String = answer
        .uuid
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(format!("macos-volume-{hex}"))
}

/// Reads the UUID from the open folder and compares that folder with the metadata that the scan uses.
pub(super) fn verify_root(path: &Path, root: &NativeMetadata, requested: &str) -> Result<()> {
    if !requested.starts_with("macos-volume-") {
        bail!("storage_volume_unverified");
    }
    let open = File::open(path)?;
    let current = open.metadata()?;
    let identity = format!("{}:{}", current.dev(), current.ino());
    if root.identity.as_deref() != Some(identity.as_str()) || volume_id(&open)? != requested {
        bail!("storage_volume_changed");
    }
    Ok(())
}

/// `/System/Volumes` shows the startup volume again below another path (`/System/Volumes/Data/Users` is `/Users`).
pub(super) fn repeats_startup_volume(path: &Path) -> bool {
    path == Path::new("/System/Volumes")
}

/// Opening these folders shows a permission window for each app, or starts a download. A scan does neither.
pub(super) fn is_private(path: &Path) -> bool {
    let library = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("photoslibrary"));
    let mut parts = path.components().filter_map(|part| match part {
        Component::Normal(name) => name.to_str(),
        _ => None,
    });
    let inside_home = parts.next() == Some("Users") && parts.next().is_some();
    let rest: Vec<&str> = parts.collect();
    library
        || inside_home
            && matches!(
                rest.as_slice(),
                [
                    "Library",
                    "Containers"
                        | "Group Containers"
                        | "Mobile Documents"
                        | "CloudStorage"
                        | "Calendars"
                        | "Reminders"
                ] | ["Library", "Application Support", "AddressBook"]
            )
}

/// The contents are only in the cloud. Listing the folder downloads them.
pub(super) fn is_dataless(entry: &std::fs::Metadata) -> bool {
    entry.st_flags() & SF_DATALESS != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_analysis_macos_startup_volume_has_a_stable_identity_and_its_size() {
        let volumes = list_volumes().unwrap();
        let startup: Vec<_> = volumes.iter().filter(|v| v.root_path == "/").collect();
        assert_eq!(startup.len(), 1);
        assert!(startup[0].supported);
        assert_eq!(startup[0].id.len(), "macos-volume-".len() + 32);
        let number = |value: &Option<String>| value.as_ref().unwrap().parse::<u64>().unwrap();
        assert!(number(&startup[0].capacity_bytes) >= number(&startup[0].available_bytes));
        assert_eq!(list_volumes().unwrap()[0].id, volumes[0].id);
        assert!(
            volumes
                .iter()
                .all(|v| !v.root_path.starts_with("/System/Volumes"))
        );
    }

    #[test]
    fn storage_analysis_macos_leaves_private_and_repeated_folders_closed() {
        for closed in [
            "/Users/minji/Library/Containers",
            "/Users/minji/Library/Group Containers",
            "/Users/minji/Library/Mobile Documents",
            "/Users/minji/Library/CloudStorage",
            "/Users/minji/Library/Application Support/AddressBook",
            "/Users/minji/Pictures/Photos Library.photoslibrary",
        ] {
            assert!(is_private(Path::new(closed)), "{closed}");
        }
        for open in [
            "/Users/minji/Library",
            "/Users/minji/Library/Caches",
            "/Users/minji/work/Containers",
            "/Users/minji/work/Library/Containers",
            "/Library/Containers",
            "/Users/Library/Containers",
        ] {
            assert!(!is_private(Path::new(open)), "{open}");
        }
        assert!(repeats_startup_volume(Path::new("/System/Volumes")));
        assert!(is_mount_point(Path::new("/dev")));
        assert!(!is_mount_point(Path::new("/Users")));
    }
}
