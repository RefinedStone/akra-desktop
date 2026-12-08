//! Explicit, non-destructive import of the released v1.3.5 authority into the current namespace (#2588).
//!
//! The caller holds the repository kernel lock, so no current Akra writer races this import. The
//! source is read through SQLite (`VACUUM INTO`), which gives a consistent snapshot even while an
//! old v1.3.5 process still has the file open. The source file is never written. The copy is
//! validated and migrated before it is published with a no-overwrite hard link.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};

use super::super::{
    AUTHORITY_STORE_BUSY_TIMEOUT, AUTHORITY_STORE_SIDECAR_SUFFIXES, SqlitePlanningAuthorityAdapter,
    authority_store_sidecar_path, open_authority_connection,
    prepare_private_authority_directory_tree, prepare_private_authority_store_file,
    read_metadata_string_connection, table_exists,
};
use super::{AUTHORITY_STORE_FILE_NAME, RUNTIME_DIRECTORY};
use crate::application::port::outbound::planning_legacy_namespace_port::{
    PlanningLegacyImportResponse, PlanningRecoveryResponse,
};

/// Metadata key that binds an imported store to its source. A rerun with the same source is a no-op.
const LEGACY_IMPORT_SOURCE_KEY: &str = "legacy_import_source";

pub(super) fn import(workspace: &Path, source: &Path) -> Result<PlanningLegacyImportResponse> {
    let diagnosed = match super::legacy_diagnosis::inspect(workspace)? {
        PlanningRecoveryResponse::Occupied(path) => path,
        PlanningRecoveryResponse::Absent => bail!(
            "현재 프로필에 구형 저장 경로가 없습니다. 가져올 것이 없습니다. 이전에 사용한 AKRA_HOME을 확인하세요."
        ),
        PlanningRecoveryResponse::SameAsCurrentNamespace(path) => bail!(
            "현재 저장소가 이미 구형 저장 경로를 사용합니다: {}. 가져올 필요가 없습니다.",
            path.display()
        ),
    };
    let confirmed = fs::canonicalize(source)
        .with_context(|| format!("--source 경로를 확인할 수 없습니다: {}", source.display()))?;
    let historical = fs::canonicalize(&diagnosed).with_context(|| {
        format!(
            "구형 저장 경로를 확인할 수 없습니다: {}",
            diagnosed.display()
        )
    })?;
    if confirmed != historical {
        bail!(
            "--source는 `akra planning-recovery diagnose`가 출력한 경로와 같아야 합니다: {}",
            diagnosed.display()
        );
    }
    let legacy_store = historical
        .join(RUNTIME_DIRECTORY)
        .join(AUTHORITY_STORE_FILE_NAME);
    match fs::symlink_metadata(&legacy_store) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => bail!(
            "구형 DB가 일반 파일이 아닙니다. 가져오지 않습니다: {}",
            legacy_store.display()
        ),
        Err(error) => {
            return Err(error).with_context(|| {
                format!("구형 DB를 찾을 수 없습니다: {}", legacy_store.display())
            });
        }
    }
    reject_sidecars(
        &legacy_store,
        "구형 버전이 아직 실행 중이거나 비정상 종료했습니다. 구형 버전을 종료한 뒤 다시 실행하세요",
    )?;

    let workspace_text = workspace
        .to_str()
        .context("작업 디렉터리 경로가 UTF-8이 아닙니다.")?;
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(workspace_text)?;
    let destination = PathBuf::from(&location.authority_store_path);
    let source_marker = historical.display().to_string();

    let existing = destination_state(&destination, &source_marker)?;
    if existing == DestinationState::AlreadyImported {
        return Ok(PlanningLegacyImportResponse::AlreadyImported { destination });
    }

    let temporary = destination.with_file_name(format!(
        "{AUTHORITY_STORE_FILE_NAME}.legacy-import-{}-{:016x}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let prepared = snapshot_and_migrate(&legacy_store, &temporary, &location, &source_marker);
    let task_count = match prepared {
        Ok(count) => count,
        Err(error) => {
            remove_temporary(&temporary);
            return Err(error.context(
                "구형 DB를 가져오지 못했습니다. 원본은 바뀌지 않았고 현재 DB도 그대로입니다",
            ));
        }
    };

    let set_aside = if existing == DestinationState::EmptyStore {
        let aside = destination.with_file_name(format!(
            "{AUTHORITY_STORE_FILE_NAME}.before-legacy-import-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or_default()
        ));
        if let Err(error) = fs::rename(&destination, &aside) {
            remove_temporary(&temporary);
            return Err(error).with_context(|| {
                format!(
                    "작업이 없는 현재 DB를 옮기지 못했습니다. 아무것도 바뀌지 않았습니다. Akra를 모두 종료한 뒤 다시 실행하세요: {}",
                    destination.display()
                )
            });
        }
        Some(aside)
    } else {
        None
    };
    // A hard link never replaces an existing file, unlike rename on Windows.
    if let Err(error) = fs::hard_link(&temporary, &destination) {
        if let Some(aside) = &set_aside
            && let Err(restore) = fs::rename(aside, &destination)
        {
            tracing::warn!(error = %restore, path = %aside.display(), "failed to restore the set-aside authority store");
        }
        remove_temporary(&temporary);
        return Err(error).with_context(|| {
            format!(
                "가져온 DB를 게시하지 못했습니다. 원본은 바뀌지 않았습니다: {}",
                destination.display()
            )
        });
    }
    remove_temporary(&temporary);
    Ok(PlanningLegacyImportResponse::Imported {
        destination,
        task_count,
        set_aside,
    })
}

#[derive(Debug, PartialEq, Eq)]
enum DestinationState {
    Absent,
    /// A store that a new version opened once. It has no planning task, so nothing is merged.
    EmptyStore,
    AlreadyImported,
}

fn destination_state(destination: &Path, source_marker: &str) -> Result<DestinationState> {
    match fs::symlink_metadata(destination) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(DestinationState::Absent),
        Err(error) => {
            return Err(error).with_context(|| {
                format!("현재 DB를 확인할 수 없습니다: {}", destination.display())
            });
        }
        Ok(_) => {}
    }
    let state = {
        // Read-only: a refused import must not migrate the current store, or an older binary
        // could no longer open it.
        let connection = open_read_only(destination)?;
        let has_metadata = table_exists(&connection, "authority_metadata")?;
        let has_tasks = table_exists(&connection, "planning_tasks")?;
        if has_metadata
            && read_metadata_string_connection(&connection, LEGACY_IMPORT_SOURCE_KEY)?.as_deref()
                == Some(source_marker)
        {
            DestinationState::AlreadyImported
        } else if has_tasks && task_count(&connection)? > 0 {
            bail!(
                "현재 DB에 이미 작업이 있습니다: {}. 두 DB를 병합하거나 덮어쓰지 않습니다. 구형 데이터는 원래 자리에 그대로 있습니다.",
                destination.display()
            );
        } else {
            DestinationState::EmptyStore
        }
    };
    if state == DestinationState::EmptyStore {
        reject_sidecars(
            destination,
            "현재 DB를 다른 Akra 프로세스가 쓰고 있습니다. Akra를 모두 종료한 뒤 다시 실행하세요",
        )?;
    }
    Ok(state)
}

/// Copy a consistent snapshot into a new private file, then validate and migrate only the copy.
fn snapshot_and_migrate(
    legacy_store: &Path,
    temporary: &Path,
    location: &crate::domain::planning::PlanningAuthorityLocation,
    source_marker: &str,
) -> Result<usize> {
    let _directories = prepare_private_authority_directory_tree(Path::new(&location.runtime_dir))?;
    drop(prepare_private_authority_store_file(temporary)?);
    {
        let source = open_read_only(legacy_store)?;
        let target = temporary
            .to_str()
            .context("가져오기 임시 경로가 UTF-8이 아닙니다.")?;
        source
            .execute("VACUUM INTO ?1", params![target])
            .context("구형 DB의 일관된 사본을 만들지 못했습니다")?;
    }
    let mut copy_location = location.clone();
    copy_location.authority_store_path = temporary.display().to_string();
    // The normal open checks mode, schema range and the canonical checkout binding, then migrates.
    let mut connection = open_authority_connection(&copy_location)?;
    let count = task_count(&connection)?;
    let transaction = connection.transaction()?;
    super::super::upsert_metadata(&transaction, LEGACY_IMPORT_SOURCE_KEY, source_marker)?;
    transaction.commit()?;
    Ok(count)
}

fn open_read_only(path: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .with_context(|| format!("DB를 읽기 전용으로 열 수 없습니다: {}", path.display()))?;
    connection.busy_timeout(AUTHORITY_STORE_BUSY_TIMEOUT)?;
    Ok(connection)
}

fn task_count(connection: &Connection) -> Result<usize> {
    let count: i64 = connection
        .query_row("SELECT COUNT(*) FROM planning_tasks", [], |row| row.get(0))
        .context("failed to count planning tasks")?;
    Ok(usize::try_from(count).unwrap_or_default())
}

fn reject_sidecars(store: &Path, reason: &str) -> Result<()> {
    for suffix in AUTHORITY_STORE_SIDECAR_SUFFIXES {
        let sidecar = authority_store_sidecar_path(store, suffix);
        if fs::symlink_metadata(&sidecar).is_ok() {
            bail!("{reason}: {}", sidecar.display());
        }
    }
    Ok(())
}

fn remove_temporary(path: &Path) {
    for candidate in std::iter::once(path.to_path_buf()).chain(
        AUTHORITY_STORE_SIDECAR_SUFFIXES.map(|suffix| authority_store_sidecar_path(path, suffix)),
    ) {
        if let Err(error) = fs::remove_file(&candidate)
            && error.kind() != ErrorKind::NotFound
        {
            tracing::warn!(error = %error, path = %candidate.display(), "failed to remove a legacy import copy");
        }
    }
}
