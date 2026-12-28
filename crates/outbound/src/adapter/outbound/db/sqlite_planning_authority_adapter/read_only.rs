//! Existing authority reads never create or repair a store, marker, schema or permissions.
use std::fs::{self, File, OpenOptions};
use std::path::Path;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, ffi};

use super as authority;
use crate::domain::planning::PlanningAuthorityLocation;

pub(super) struct ReadOnlyStore {
    pub connection: Connection,
    // SQLite를 먼저 닫은 뒤 파일과 디렉터리 identity anchor를 해제한다.
    _anchors: Vec<File>,
    store: authority::AuthorityStoreAnchor,
}

impl ReadOnlyStore {
    pub(super) fn verify(&self, location: &PlanningAuthorityLocation) -> Result<()> {
        authority::validate_authority_store_path_identity(
            Path::new(&location.authority_store_path),
            &self.store,
        )
    }
}

pub struct ExistingInspectionRuntime {
    pub directory: std::path::PathBuf,
    // Hold the validated private ancestors during a read of the existing artifact.
    _anchors: Vec<File>,
}

impl authority::SqlitePlanningAuthorityAdapter {
    /// Validate only the managed directories of a pre-existing Git identity.
    /// Never open the database or create/repair a marker, ACL, or directory.
    pub fn validate_existing_inspection_runtime(workspace: &str) -> Result<()> {
        Self::existing_inspection_runtime(workspace).map(|_| ())
    }

    pub fn existing_inspection_runtime(workspace: &str) -> Result<ExistingInspectionRuntime> {
        let location = Self::resolve_existing_repository_kernel_location(workspace)?
            .context("missing repository identity")?;
        let directory = std::path::PathBuf::from(location.runtime_dir);
        let anchors = runtime_anchors(&directory)?;
        Ok(ExistingInspectionRuntime {
            directory,
            _anchors: anchors,
        })
    }
}

fn runtime_anchors(parent: &Path) -> Result<Vec<File>> {
    let managed_root = parent
        .ancestors()
        .nth(2)
        .context("issue timeline store layout is invalid")?;
    let storage_root = managed_root
        .parent()
        .context("issue timeline storage root is missing")?;
    #[cfg(unix)]
    authority::validate_authority_storage_ancestor_chain(storage_root)?;
    let mut anchors = vec![authority::open_and_validate_authority_storage_root(
        storage_root,
    )?];
    anchors.push(open_private_handle(managed_root, true)?);
    let mut current = managed_root.to_path_buf();
    for component in parent.strip_prefix(managed_root)?.components() {
        current.push(component.as_os_str());
        anchors.push(open_private_handle(&current, true)?);
    }
    Ok(anchors)
}

pub(super) fn open(location: &PlanningAuthorityLocation) -> Result<Option<ReadOnlyStore>> {
    open_file(Path::new(&location.authority_store_path), |connection| {
        authority::validate_authority_store_schema(connection, location)
    })
}

/// Open another rollback-journal store of the same runtime directory with the same checks and its own schema check.
pub(super) fn open_sibling(
    location: &PlanningAuthorityLocation,
    file_name: &str,
    validate_schema: impl FnOnce(&Connection) -> Result<()>,
) -> Result<Option<ReadOnlyStore>> {
    open_file(
        &Path::new(&location.runtime_dir).join(file_name),
        validate_schema,
    )
}

fn open_file(
    path: &Path,
    validate_schema: impl FnOnce(&Connection) -> Result<()>,
) -> Result<Option<ReadOnlyStore>> {
    let length = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("failed to inspect issue timeline store"),
    };
    let parent = path
        .parent()
        .context("issue timeline store has no parent")?;
    let mut anchors = runtime_anchors(parent)?;

    let store = private_store_anchor(path)?;
    if length == 0 {
        return Ok(None);
    }
    anchor_sidecars(path, &mut anchors)?;
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .context("failed to open issue timeline store for reading")?;
    let header = read_header(&connection)?;
    if &header[..16] != b"SQLite format 3\0" || header[18] != 1 || header[19] != 1 {
        // Authority stores use DELETE journals. A WAL read may write shared memory even with mode=ro.
        bail!("issue timeline requires an existing rollback-journal authority store");
    }
    connection.busy_timeout(authority::AUTHORITY_STORE_BUSY_TIMEOUT)?;
    let journal_mode: String =
        connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("delete") {
        bail!("issue timeline store journal mode changed");
    }
    authority::validate_authority_store_path_identity(path, &store)?;
    validate_schema(&connection)?;
    anchor_sidecars(path, &mut anchors)?;
    Ok(Some(ReadOnlyStore {
        connection,
        _anchors: anchors,
        store,
    }))
}

/// Read the header through SQLite's own file handle, before any statement can touch a WAL file. Closing a second
/// descriptor of the store would release the POSIX locks of every other connection in this process.
fn read_header(connection: &Connection) -> Result<[u8; 20]> {
    let mut header = [0_u8; 20];
    let mut file: *mut ffi::sqlite3_file = std::ptr::null_mut();
    // SAFETY: SQLite owns the "main" file and its methods while `connection` is borrowed, and `xRead` writes at most
    // the given length into `header`.
    let result = unsafe {
        ffi::sqlite3_file_control(
            connection.handle(),
            c"main".as_ptr(),
            ffi::SQLITE_FCNTL_FILE_POINTER,
            (&raw mut file).cast(),
        );
        match file
            .as_ref()
            .and_then(|file| file.pMethods.as_ref())
            .and_then(|methods| methods.xRead)
        {
            Some(read) => read(
                file,
                header.as_mut_ptr().cast(),
                header.len() as std::ffi::c_int,
                0,
            ),
            None => ffi::SQLITE_ERROR,
        }
    };
    if result != ffi::SQLITE_OK {
        bail!("failed to read issue timeline store header: SQLite code {result}");
    }
    Ok(header)
}

#[cfg(unix)]
fn private_store_anchor(path: &Path) -> Result<authority::AuthorityStoreAnchor> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("failed to inspect {}", path.display()))?;
    validate_private_metadata(path, &metadata, false)?;
    Ok(metadata)
}

#[cfg(not(unix))]
fn private_store_anchor(path: &Path) -> Result<authority::AuthorityStoreAnchor> {
    open_private_handle(path, false)
}

fn anchor_sidecars(path: &Path, anchors: &mut Vec<File>) -> Result<()> {
    for suffix in authority::AUTHORITY_STORE_SIDECAR_SUFFIXES {
        let sidecar = authority::authority_store_sidecar_path(path, suffix);
        match open_private_handle(&sidecar, false) {
            Ok(anchor) => anchors.push(anchor),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn open_private_handle(path: &Path, directory: bool) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options.read(true).custom_flags(
        libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | if directory { libc::O_DIRECTORY } else { 0 },
    );
    let file = options
        .open(path)
        .with_context(|| format!("failed to open {} for reading", path.display()))?;
    validate_private_metadata(path, &file.metadata()?, directory)?;
    Ok(file)
}

#[cfg(unix)]
fn validate_private_metadata(path: &Path, metadata: &fs::Metadata, directory: bool) -> Result<()> {
    use std::os::unix::fs::MetadataExt;

    authority::validate_path_identity(path, metadata, directory)?;
    if (!directory && (!metadata.is_file() || metadata.nlink() != 1))
        || (directory && !metadata.is_dir())
        || metadata.mode() & 0o777 != if directory { 0o700 } else { 0o600 }
    {
        bail!("issue timeline path is not private: {}", path.display());
    }
    Ok(())
}

#[cfg(windows)]
fn open_private_handle(path: &Path, directory: bool) -> Result<File> {
    use crate::private_fs::{
        WINDOWS_FILE_FLAG_BACKUP_SEMANTICS, WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT,
        WINDOWS_FILE_SHARE_ALL, WINDOWS_GENERIC_READ, WINDOWS_READ_CONTROL,
        validate_windows_path_identity, validate_windows_private_owner_and_acl,
    };
    use std::os::windows::fs::OpenOptionsExt;

    let file = OpenOptions::new()
        .read(true)
        .access_mode(WINDOWS_GENERIC_READ | WINDOWS_READ_CONTROL)
        .share_mode(WINDOWS_FILE_SHARE_ALL)
        .custom_flags(
            WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT
                | if directory {
                    WINDOWS_FILE_FLAG_BACKUP_SEMANTICS
                } else {
                    0
                },
        )
        .open(path)
        .with_context(|| format!("failed to open {} for reading", path.display()))?;
    validate_windows_path_identity(path, &file, directory)?;
    validate_windows_private_owner_and_acl(path, &file)?;
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn open_private_handle(path: &Path, _directory: bool) -> Result<File> {
    bail!(
        "read-only authority-store access is unsupported: {}",
        path.display()
    )
}
