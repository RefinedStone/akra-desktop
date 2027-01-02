//! Shared bounded journal format and validation for Unix and Windows.
use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::domain::issue_creation::{
    IssueCreationIntentRecord, IssueCreationIntentState, IssueRepositoryReference,
};
use crate::domain::issue_work::{
    ISSUE_FIELD_HASH_VERSION, IssueFieldHash, IssueProvider, IssueSharedCopy,
};

pub(super) const MAX_JOURNAL_BYTES: usize = 8 * 1024 * 1024;
/// The byte limit comes first: a record without its text has about 900 bytes.
const MAX_RECORDS: usize = 16 * 1024;

pub(super) fn decode_records(bytes: &[u8]) -> Result<Vec<IssueCreationIntentRecord>> {
    if bytes.len() > MAX_JOURNAL_BYTES {
        bail!("the issue creation journal exceeds its byte limit");
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| anyhow!("the issue creation journal is not UTF-8"))?;
    let mut records = Vec::new();
    let mut ids = HashSet::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if records.len() >= MAX_RECORDS {
            bail!("the issue creation journal contains too many records")
        }
        // Do not include source text in the parse error.
        let record: IssueCreationIntentRecord = serde_json::from_str(line)
            .map_err(|_| anyhow!("the issue creation journal contains an invalid record"))?;
        validate_record(&record)?;
        if !ids.insert(record.intent_id.clone()) {
            bail!("the issue creation journal contains duplicate intent IDs")
        }
        records.push(record);
    }
    Ok(records)
}

pub(super) fn upsert(
    records: &mut Vec<IssueCreationIntentRecord>,
    workspace: &str,
    record: &IssueCreationIntentRecord,
) -> Result<()> {
    validate_record(record)?;
    if record.repository.project_scope.workspace_dir != workspace {
        bail!("the creation intent belongs to a different workspace")
    }
    match records
        .iter_mut()
        .find(|existing| existing.intent_id == record.intent_id)
    {
        Some(existing) => {
            if existing.repository != record.repository
                || existing.predecessor_intent_id != record.predecessor_intent_id
                || (existing.approved.is_some() && existing.approved != record.approved)
            {
                bail!("an existing creation intent or approved copy cannot be replaced")
            }
            *existing = record.clone();
        }
        None => {
            if records.len() >= MAX_RECORDS {
                bail!("the issue creation journal contains too many records")
            }
            records.push(record.clone());
        }
    }
    Ok(())
}

pub(super) fn encode_records(records: &mut [IssueCreationIntentRecord]) -> Result<Vec<u8>> {
    let body = encode(records)?;
    if body.len() <= MAX_JOURNAL_BYTES {
        return Ok(body);
    }
    drop_old_texts(records);
    let body = encode(records)?;
    if body.len() > MAX_JOURNAL_BYTES {
        bail!("the issue creation journal is full")
    }
    Ok(body)
}

fn encode(records: &[IssueCreationIntentRecord]) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    for record in records {
        serde_json::to_writer(&mut body, record)
            .context("the issue creation journal could not be encoded")?;
        body.push(b'\n');
    }
    Ok(body)
}

/// Make room for new issues. Each identity, approved hash and predecessor stays: the hand-off and
/// the issue collector need them. An attempt with an unknown result keeps its text.
fn drop_old_texts(records: &mut [IssueCreationIntentRecord]) {
    let mut repositories = HashSet::new();
    for record in records.iter_mut().rev() {
        // A window shows the newest attempt of its repository.
        if repositories.insert(record.repository.clone()) {
            continue;
        }
        match record.state {
            // It never left this computer.
            IssueCreationIntentState::Abandoned => {
                record.approved = None;
                record.pending_vault_fields.clear();
            }
            IssueCreationIntentState::Confirmed if record.restore_link_finalized => {
                if let Some(approved) = &mut record.approved {
                    approved.shared_copy = IssueSharedCopy {
                        title: String::new(),
                        body: String::new(),
                    };
                }
            }
            _ => {}
        }
    }
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-=".contains(&byte))
}

fn valid_hash(hash: &IssueFieldHash) -> bool {
    hash.version == ISSUE_FIELD_HASH_VERSION
        && hash.sha256.len() == 64
        && hash
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_repository(repository: &IssueRepositoryReference) -> Result<()> {
    if !valid_id(&repository.repository_id)
        || repository.server_id != "github.com"
        || repository.provider != IssueProvider::GitHub
        || !Path::new(&repository.project_scope.workspace_dir).is_absolute()
    {
        bail!("the issue creation journal contains an invalid repository")
    }
    Ok(())
}

fn validate_record(record: &IssueCreationIntentRecord) -> Result<()> {
    validate_repository(&record.repository)?;
    if !valid_id(&record.intent_id)
        || record
            .predecessor_intent_id
            .as_ref()
            .is_some_and(|previous| !valid_id(previous) || previous == &record.intent_id)
    {
        bail!("the issue creation journal contains an invalid intent ID")
    }
    if record
        .observed_hash
        .as_ref()
        .is_some_and(|hash| !valid_hash(hash))
    {
        bail!("the issue creation journal contains an invalid observed hash")
    }
    match &record.approved {
        Some(approved) => {
            if approved.approval.intent_id != record.intent_id
                || approved.approval.repository != record.repository
                || !valid_hash(&approved.approval.shared_copy_hash)
                || !record.approved_text_is_intact()
            {
                bail!("the issue creation journal contains an inconsistent approved copy")
            }
        }
        None => {
            if !matches!(
                record.state,
                IssueCreationIntentState::Prepared | IssueCreationIntentState::Abandoned
            ) || !record.pending_vault_fields.is_empty()
                || record.created.is_some()
                || record.observed_hash.is_some()
                || record.restore_link_finalized
                || record.write_response_mismatch
            {
                bail!("the issue creation journal contains an unapproved result")
            }
        }
    }
    if record.pending_vault_fields.len() > 2
        || (record.pending_vault_fields.len() == 2
            && record.pending_vault_fields[0] == record.pending_vault_fields[1])
    {
        bail!("the issue creation journal contains duplicate Vault fields")
    }
    if let Some(created) = &record.created {
        let locator = &created.locator;
        let valid_name = |name: &str, extra: &[u8]| {
            !name.is_empty()
                && name.len() <= 100
                && name != "."
                && name != ".."
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || extra.contains(&byte))
        };
        if !record.repository.contains(&created.issue)
            || !valid_id(&created.issue.issue_id)
            || !valid_name(&locator.owner, b"-_")
            || !valid_name(&locator.repository, b"-_.")
            || locator.number == 0
            || locator.number > i32::MAX as u64
            || created.url
                != format!(
                    "https://github.com/{}/{}/issues/{}",
                    locator.owner, locator.repository, locator.number
                )
        {
            bail!("the issue creation journal contains a different creation target")
        }
    }
    if record.state == IssueCreationIntentState::Confirmed
        && (record.created.is_none()
            || record.observed_hash.as_ref()
                != record
                    .approved
                    .as_ref()
                    .map(|approved| &approved.approval.shared_copy_hash))
    {
        bail!("the issue creation journal contains an unverified confirmed result")
    }
    if record.restore_link_finalized && record.state != IssueCreationIntentState::Confirmed {
        bail!("the issue creation journal contains an unconfirmed restore link")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::issue_creation::{
        IssueCreatedLocation, IssueCreationApproval, IssueCreationApprovedCopy,
    };
    use crate::domain::issue_work::{IssueLocator, IssueProjectScope, IssueReference};

    fn record(number: u64, state: IssueCreationIntentState) -> IssueCreationIntentRecord {
        let repository = IssueRepositoryReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".into(),
            repository_id: "R_1".into(),
            project_scope: IssueProjectScope {
                workspace_dir: std::env::temp_dir().to_str().unwrap().into(),
            },
        };
        let copy = IssueSharedCopy {
            title: format!("Issue {number}"),
            body: "x".repeat(100_000),
        };
        let hash = IssueFieldHash::of_fields(&copy.title, &copy.body);
        let intent_id = format!("intent-{number}");
        let confirmed = state == IssueCreationIntentState::Confirmed;
        IssueCreationIntentRecord {
            created: confirmed.then(|| IssueCreatedLocation {
                issue: IssueReference {
                    provider: repository.provider,
                    server_id: repository.server_id.clone(),
                    repository_id: repository.repository_id.clone(),
                    issue_id: format!("I_{number}"),
                    project_scope: repository.project_scope.clone(),
                },
                locator: IssueLocator {
                    owner: "o".into(),
                    repository: "r".into(),
                    number,
                },
                url: format!("https://github.com/o/r/issues/{number}"),
            }),
            observed_hash: confirmed.then(|| hash.clone()),
            restore_link_finalized: confirmed,
            approved: Some(IssueCreationApprovedCopy {
                approval: IssueCreationApproval {
                    repository: repository.clone(),
                    intent_id: intent_id.clone(),
                    shared_copy_hash: hash,
                    policy_version: "policy-1".into(),
                    template_version: None,
                },
                shared_copy: copy,
            }),
            predecessor_intent_id: (number > 1).then(|| format!("intent-{}", number - 1)),
            intent_id,
            repository,
            state,
            pending_vault_fields: Vec::new(),
            write_response_mismatch: false,
            shared_copy_only: true,
        }
    }

    #[test]
    fn a_full_journal_makes_room_and_keeps_what_later_reads_need() {
        use IssueCreationIntentState::*;
        let mut records = vec![record(1, NeedsConfirmation), record(2, Abandoned)];
        records.extend((3..=200).map(|number| record(number, Confirmed)));
        let before = records.clone();

        let body = encode_records(&mut records).unwrap();
        assert!(body.len() <= MAX_JOURNAL_BYTES);
        let kept = decode_records(&body).unwrap();
        assert_eq!(kept.len(), before.len());
        assert_eq!(kept[0], before[0], "an unknown result keeps its text");
        assert_eq!(kept[1].approved, None);
        assert_eq!(
            kept[1].predecessor_intent_id,
            before[1].predecessor_intent_id
        );
        assert_eq!(kept[199], before[199], "a window can show the newest text");
        for (old, new) in before[2..199].iter().zip(&kept[2..199]) {
            assert_eq!(new.created, old.created);
            let (old, new) = (old.approved.as_ref(), new.approved.as_ref().unwrap());
            assert_eq!(new.approval, old.unwrap().approval);
            assert_eq!(new.shared_copy.body, "");
        }
    }

    #[test]
    fn texts_stay_below_the_limit_and_only_a_finished_issue_may_lose_its_text() {
        let mut records = vec![
            record(1, IssueCreationIntentState::Confirmed),
            record(2, IssueCreationIntentState::Confirmed),
        ];
        let before = records.clone();
        encode_records(&mut records).unwrap();
        assert_eq!(records, before);

        records[0].approved.as_mut().unwrap().shared_copy = IssueSharedCopy {
            title: String::new(),
            body: String::new(),
        };
        assert!(validate_record(&records[0]).is_ok());
        records[0].restore_link_finalized = false;
        assert!(validate_record(&records[0]).is_err());

        let unknown = IssueCreationIntentState::NeedsConfirmation;
        let mut full: Vec<_> = (1..=100).map(|number| record(number, unknown)).collect();
        assert!(encode_records(&mut full).is_err());
    }
}
