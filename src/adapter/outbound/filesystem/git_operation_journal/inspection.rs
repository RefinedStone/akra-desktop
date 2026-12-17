//! Project the existing ADE journal without going through its write-capable resolver.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;

use anyhow::{Result, ensure};
use serde::Serialize;

use super::{JOURNAL_FILE_NAME, JOURNAL_LINE_LIMIT};
use crate::domain::git_operation::{
    GIT_OPERATION_LIST_LIMIT, GitOperation, GitOperationRecord, GitOperationStatus,
    fold_git_operation_records, git_operation_id, same_git_worktree_path,
};

// The writer retains at most 2,000 rows. Also bound bytes in case a record is unexpectedly large.
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JournalStatus {
    Complete,
    Missing,
    Partial,
    LimitExceeded,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JournalInspection {
    pub(crate) status: JournalStatus,
    operations: Vec<OperationMetadata>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OperationMetadata {
    op_id: String,
    kind: &'static str,
    last_recorded_status: GitOperationStatus,
    same_worktree: bool,
    undo_candidate: Option<bool>,
}

impl JournalInspection {
    fn with_status(status: JournalStatus) -> Self {
        Self {
            status,
            operations: Vec::new(),
        }
    }
}

/// Caller must keep the verified private runtime directory anchors alive for this read.
pub(crate) fn inspect(runtime: &Path, workspace: &str) -> Result<JournalInspection> {
    let path = runtime.join(JOURNAL_FILE_NAME);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => ensure!(metadata.is_file(), "expected a regular Git journal"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(JournalInspection::with_status(JournalStatus::Missing));
        }
        Err(error) => return Err(error.into()),
    }
    let file = open_journal(&path)?;
    if file.metadata()?.len() > MAX_BYTES as u64 {
        return Ok(JournalInspection::with_status(JournalStatus::LimitExceeded));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    Ok(project(&bytes, workspace))
}

fn project(bytes: &[u8], workspace: &str) -> JournalInspection {
    if bytes.len() > MAX_BYTES {
        return JournalInspection::with_status(JournalStatus::LimitExceeded);
    }
    let mut records = Vec::new();
    let mut partial = false;
    for (i, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        if i == JOURNAL_LINE_LIMIT {
            return JournalInspection::with_status(JournalStatus::LimitExceeded);
        }
        let record = line
            .strip_suffix(b"\n")
            .and_then(|line| serde_json::from_slice::<GitOperationRecord>(line).ok());
        match record {
            Some(record)
                if is_owner_receipt_id(&record) && Path::new(&record.worktree).is_absolute() =>
            {
                records.push(record);
            }
            _ => partial = true,
        }
    }
    let operations = fold_git_operation_records(records)
        .into_iter()
        .rev()
        .take(GIT_OPERATION_LIST_LIMIT)
        .map(|record| {
            let same_worktree = same_git_worktree_path(&record.worktree, workspace);
            OperationMetadata {
                kind: kind(&record.operation),
                last_recorded_status: record.status,
                same_worktree,
                // Any missing/malformed row could have superseded an otherwise valid one.
                undo_candidate: (!partial).then(|| {
                    record.can_undo() && (!record.is_bound_to_worktree() || same_worktree)
                }),
                op_id: record.op_id,
            }
        })
        .collect();
    JournalInspection {
        status: if partial {
            JournalStatus::Partial
        } else {
            JournalStatus::Complete
        },
        operations,
    }
}

fn is_owner_receipt_id(record: &GitOperationRecord) -> bool {
    record.op_id.split_once('-').is_some_and(|(_, suffix)| {
        suffix.len() == 8
            && u32::from_str_radix(suffix, 16)
                .is_ok_and(|nonce| record.op_id == git_operation_id(record.started_at, nonce))
    })
}

fn kind(operation: &GitOperation) -> &'static str {
    match operation {
        GitOperation::Realign { .. } => "realign",
        GitOperation::Rebase { .. } => "rebase",
        GitOperation::Merge { .. } => "merge",
        GitOperation::StashSave => "stash_save",
        GitOperation::StashApply { .. } => "stash_apply",
        GitOperation::CherryPick { .. } => "cherry_pick",
        GitOperation::Reset { .. } => "reset",
        GitOperation::MoveBranch { .. } => "move_branch",
        GitOperation::CheckoutBranch { .. } => "checkout_branch",
        GitOperation::CheckoutCommit { .. } => "checkout_commit",
    }
}

#[cfg(unix)]
fn open_journal(path: &Path) -> Result<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let opened = file.metadata()?;
    let current = fs::symlink_metadata(path)?;
    // The legacy writer uses ordinary file creation inside a private 0700 directory.
    ensure!(
        opened.is_file()
            && current.is_file()
            && opened.uid() == unsafe { libc::geteuid() }
            && opened.mode() & 0o022 == 0
            && opened.nlink() == 1
            && current.dev() == opened.dev()
            && current.ino() == opened.ino(),
        "Git journal identity is unavailable"
    );
    Ok(file)
}

#[cfg(windows)]
fn open_journal(path: &Path) -> Result<File> {
    use crate::private_fs::{
        WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT, WINDOWS_FILE_SHARE_ALL, WINDOWS_GENERIC_READ,
        WINDOWS_READ_CONTROL, validate_windows_existing_git_journal_acl,
        validate_windows_path_identity,
    };
    use std::os::windows::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .read(true)
        .access_mode(WINDOWS_GENERIC_READ | WINDOWS_READ_CONTROL)
        .share_mode(WINDOWS_FILE_SHARE_ALL)
        .custom_flags(WINDOWS_FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    validate_windows_path_identity(path, &file, false)?;
    validate_windows_existing_git_journal_acl(path, &file)?;
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn open_journal(_path: &Path) -> Result<File> {
    anyhow::bail!("Git journal inspection is not supported on this platform")
}
