//! 처리한 이슈 댓글 명령의 기록이다 (IA8-2, #2567). 댓글의 글은 저장하지 않는다.
use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};

use super::{SqliteIssueAutomationStoreAdapter, validate_reference_scope};
use crate::application::port::outbound::issue_comment_command_port::IssueCommentCommandStorePort;
use crate::domain::issue_automation::collection::IssueCollectionItem;
use crate::domain::issue_automation::comment_command::{
    IssueCommentCommandKind, IssueCommentCommandRecord, IssueCommentRequestAcceptance,
    IssueCommentRequestBasis, IssueCommentRequestKey, StoredIssueCommentRequest,
};
use crate::domain::issue_work::IssueReference;

pub(super) const TABLE: &str = "issue_comment_commands";
pub(super) const SCHEMA: &str = r#"
CREATE TABLE issue_comment_commands (
    workspace_dir TEXT COLLATE BINARY NOT NULL,
    issue_key TEXT COLLATE BINARY NOT NULL,
    comment_id TEXT COLLATE BINARY NOT NULL,
    author_id TEXT COLLATE BINARY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('hold', 'release', 'retriage', 'approve')),
    intervention_command_id TEXT COLLATE BINARY,
    PRIMARY KEY (workspace_dir, issue_key, comment_id),
    CHECK ((kind = 'hold') = (intervention_command_id IS NOT NULL))
) STRICT, WITHOUT ROWID
"#;
pub(super) const REQUEST_TABLE: &str = "issue_comment_requests";
pub(super) const REQUEST_SCHEMA: &str = r#"
CREATE TABLE issue_comment_requests (
    workspace_dir TEXT COLLATE BINARY NOT NULL,
    issue_key TEXT COLLATE BINARY NOT NULL,
    comment_id TEXT COLLATE BINARY NOT NULL,
    basis_json TEXT NOT NULL,
    accepted INTEGER NOT NULL DEFAULT 0 CHECK (accepted IN (0, 1, 2, 3)),
    PRIMARY KEY (workspace_dir, issue_key, comment_id),
    FOREIGN KEY (workspace_dir, issue_key, comment_id)
        REFERENCES issue_comment_commands (workspace_dir, issue_key, comment_id)
) STRICT, WITHOUT ROWID
"#;

pub(super) fn create_schema(connection: &Connection) -> Result<()> {
    connection.execute_batch(SCHEMA)?;
    Ok(())
}

fn issue_key(issue: &IssueReference) -> Result<String> {
    Ok(serde_json::to_string(issue)?)
}

fn kind_label(kind: IssueCommentCommandKind) -> &'static str {
    match kind {
        IssueCommentCommandKind::Hold => "hold",
        IssueCommentCommandKind::Release => "release",
        IssueCommentCommandKind::Retriage => "retriage",
        IssueCommentCommandKind::Approve => "approve",
    }
}

fn parse_kind(label: &str) -> Result<IssueCommentCommandKind> {
    Ok(match label {
        "hold" => IssueCommentCommandKind::Hold,
        "release" => IssueCommentCommandKind::Release,
        "retriage" => IssueCommentCommandKind::Retriage,
        "approve" => IssueCommentCommandKind::Approve,
        _ => bail!("the issue comment command kind is unknown"),
    })
}

fn validate_id(value: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        bail!("an issue comment command requires bounded stable IDs")
    }
    Ok(())
}

impl IssueCommentCommandStorePort for SqliteIssueAutomationStoreAdapter {
    fn current_request_issue(
        &self,
        key: &IssueCommentRequestKey,
    ) -> Result<Option<IssueCollectionItem>> {
        let workspace = &key.issue.project_scope.workspace_dir;
        self.with_connection(workspace, |connection, _guard| {
            let snapshot =
                connection.transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)?;
            let item = super::collection::queries::item(&snapshot, workspace, &key.issue)?;
            snapshot.commit()?;
            Ok(item)
        })
    }
    fn record_comment_request(
        &self,
        record: &IssueCommentCommandRecord,
        basis: &IssueCommentRequestBasis,
    ) -> Result<bool> {
        let workspace = &record.issue.project_scope.workspace_dir;
        self.with_connection(workspace, |connection, guard| {
            super::transaction(connection, guard, |transaction| {
                if !insert_record(transaction, workspace, record)? {
                    return Ok(false);
                }
                transaction.execute(
                "INSERT INTO issue_comment_requests (workspace_dir, issue_key, comment_id, basis_json)
                 VALUES (?1, ?2, ?3, ?4)",
                params![workspace, issue_key(&record.issue)?, record.comment_id, serde_json::to_string(basis)?],
                )?;
                Ok(true)
            })
        })
    }

    fn request_state(
        &self,
        key: &IssueCommentRequestKey,
    ) -> Result<Option<(IssueCommentRequestBasis, IssueCommentRequestAcceptance)>> {
        let workspace = &key.issue.project_scope.workspace_dir;
        validate_reference_scope(workspace, &key.issue)?;
        self.with_connection(workspace, |connection, _guard| {
            let state: Option<(String, i64)> = connection
                .query_row(
                    "SELECT basis_json, accepted FROM issue_comment_requests
                 WHERE workspace_dir=?1 AND issue_key=?2 AND comment_id=?3",
                    params![workspace, issue_key(&key.issue)?, key.comment_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            state
                .map(|(basis, accepted)| {
                    let acceptance = match accepted {
                        0 => IssueCommentRequestAcceptance::Pending,
                        1 => IssueCommentRequestAcceptance::Accepted,
                        2 => IssueCommentRequestAcceptance::Refused,
                        3 => IssueCommentRequestAcceptance::Uncertain,
                        _ => bail!("unknown comment request acceptance state"),
                    };
                    Ok((serde_json::from_str(&basis)?, acceptance))
                })
                .transpose()
        })
    }

    fn claim_request(&self, request: &StoredIssueCommentRequest) -> Result<bool> {
        let workspace = &request.key.issue.project_scope.workspace_dir;
        validate_reference_scope(workspace, &request.key.issue)?;
        self.with_connection(workspace, |connection, _guard| {
            Ok(connection.execute(
                "UPDATE issue_comment_requests SET accepted=1
                 WHERE workspace_dir=?1 AND issue_key=?2 AND comment_id=?3 AND basis_json=?4 AND accepted=0",
                params![workspace, issue_key(&request.key.issue)?, request.key.comment_id, serde_json::to_string(&request.basis)?],
            )? == 1)
        })
    }

    fn recoverable_requests(
        &self,
        workspace: &str,
    ) -> Result<Vec<(StoredIssueCommentRequest, IssueCommentRequestAcceptance)>> {
        self.with_connection(workspace, |connection, _guard| {
            let mut statement = connection.prepare(
                "SELECT issue_key, comment_id, basis_json, accepted FROM issue_comment_requests
                 WHERE workspace_dir=?1 AND accepted IN (1, 3) ORDER BY issue_key, comment_id",
            )?;
            let mut rows = statement.query([workspace])?;
            let mut requests = Vec::new();
            while let Some(row) = rows.next()? {
                let request = StoredIssueCommentRequest {
                    key: IssueCommentRequestKey {
                        issue: serde_json::from_str(row.get_ref(0)?.as_str()?)?,
                        comment_id: row.get(1)?,
                    },
                    basis: serde_json::from_str(row.get_ref(2)?.as_str()?)?,
                };
                let acceptance = match row.get::<_, i64>(3)? {
                    1 => IssueCommentRequestAcceptance::Accepted,
                    3 => IssueCommentRequestAcceptance::Uncertain,
                    _ => bail!("unknown recoverable comment request state"),
                };
                requests.push((request, acceptance));
            }
            Ok(requests)
        })
    }
    fn close_accepted_request(
        &self,
        key: &IssueCommentRequestKey,
        state: IssueCommentRequestAcceptance,
    ) -> Result<()> {
        let state = match state {
            IssueCommentRequestAcceptance::Refused => 2,
            IssueCommentRequestAcceptance::Uncertain => 3,
            IssueCommentRequestAcceptance::Pending | IssueCommentRequestAcceptance::Accepted => {
                bail!("closing a comment request requires a terminal outcome");
            }
        };
        let workspace = &key.issue.project_scope.workspace_dir;
        validate_reference_scope(workspace, &key.issue)?;
        self.with_connection(workspace, |connection, _guard| {
            connection.execute(
                "UPDATE issue_comment_requests SET accepted=?4
                 WHERE workspace_dir=?1 AND issue_key=?2 AND comment_id=?3 AND accepted=1",
                params![workspace, issue_key(&key.issue)?, key.comment_id, state],
            )?;
            Ok(())
        })
    }
    fn recorded_requests(
        &self,
        workspace: &str,
        issue: &IssueReference,
    ) -> Result<Vec<IssueCommentCommandRecord>> {
        validate_reference_scope(workspace, issue)?;
        self.with_connection(workspace, |connection, _guard| {
            let mut statement = connection.prepare("SELECT comment_id, author_id, kind FROM issue_comment_commands WHERE workspace_dir = ?1 AND issue_key = ?2 AND kind IN ('release','retriage','approve') ORDER BY comment_id LIMIT 100")?;
            let mut rows = statement.query(params![workspace, issue_key(issue)?])?;
            let mut records = Vec::new();
            while let Some(row) = rows.next()? {
                records.push(IssueCommentCommandRecord { issue: issue.clone(), comment_id: row.get(0)?, author_id: row.get(1)?, kind: parse_kind(row.get_ref(2)?.as_str()?)?, intervention_command_id: None });
            }
            Ok(records)
        })
    }
    fn issue_comment_command(
        &self,
        workspace: &str,
        issue: &IssueReference,
        comment_id: &str,
    ) -> Result<Option<IssueCommentCommandRecord>> {
        validate_reference_scope(workspace, issue)?;
        self.with_connection(workspace, |connection, _guard| {
            let row: Option<(String, String, Option<String>)> = connection
                .query_row(
                    "SELECT author_id, kind, intervention_command_id FROM issue_comment_commands \
                     WHERE workspace_dir=?1 AND issue_key=?2 AND comment_id=?3",
                    params![workspace, issue_key(issue)?, comment_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            row.map(|(author_id, kind, intervention_command_id)| {
                Ok(IssueCommentCommandRecord {
                    issue: issue.clone(),
                    comment_id: comment_id.to_owned(),
                    author_id,
                    kind: parse_kind(&kind)?,
                    intervention_command_id,
                })
            })
            .transpose()
        })
    }

    fn record_issue_comment_command(
        &self,
        workspace: &str,
        record: &IssueCommentCommandRecord,
    ) -> Result<bool> {
        self.with_connection(workspace, |connection, _guard| {
            insert_record(connection, workspace, record)
        })
    }
}

fn insert_record(
    connection: &Connection,
    workspace: &str,
    record: &IssueCommentCommandRecord,
) -> Result<bool> {
    validate_reference_scope(workspace, &record.issue)?;
    validate_id(&record.comment_id)?;
    validate_id(&record.author_id)?;
    if let Some(command_id) = &record.intervention_command_id {
        validate_id(command_id)?;
    }
    let inserted = connection.execute(
        "INSERT INTO issue_comment_commands \
                 (workspace_dir, issue_key, comment_id, author_id, kind, intervention_command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING",
        params![
            workspace,
            issue_key(&record.issue)?,
            record.comment_id,
            record.author_id,
            kind_label(record.kind),
            record.intervention_command_id,
        ],
    )?;
    Ok(inserted == 1)
}

#[cfg(test)]
mod tests {
    use super::super::tests::Fixture;
    use super::*;
    use crate::domain::issue_work::{IssueProjectScope, IssueProvider};

    fn record(workspace: &str, kind: IssueCommentCommandKind) -> IssueCommentCommandRecord {
        IssueCommentCommandRecord {
            issue: IssueReference {
                provider: IssueProvider::GitHub,
                server_id: "github.com".into(),
                repository_id: "R_1".into(),
                issue_id: "I_1".into(),
                project_scope: IssueProjectScope {
                    workspace_dir: workspace.into(),
                },
            },
            comment_id: "IC_1".into(),
            author_id: "U_1".into(),
            kind,
            intervention_command_id: (kind == IssueCommentCommandKind::Hold)
                .then(|| "issue-comment:IC_1".into()),
        }
    }

    #[test]
    fn request_list_excludes_hold_and_other_issues_without_losing_the_author() {
        let fixture = Fixture::new("comment-request-detail");
        let workspace = fixture.cwd();
        let store = fixture.adapter();
        let release = record(workspace, IssueCommentCommandKind::Release);
        let mut held = record(workspace, IssueCommentCommandKind::Hold);
        held.comment_id = "IC_hold".to_owned();
        let mut elsewhere = record(workspace, IssueCommentCommandKind::Retriage);
        elsewhere.issue.issue_id = "I_other".to_owned();
        for entry in [&release, &held, &elsewhere] {
            store
                .record_issue_comment_command(workspace, entry)
                .unwrap();
        }
        assert_eq!(
            store.recorded_requests(workspace, &release.issue).unwrap(),
            [release]
        );
    }

    #[test]
    fn the_same_comment_is_recorded_once_and_survives_reopening() {
        let fixture = Fixture::new("comment-command-once");
        let workspace = fixture.cwd();
        let first = record(workspace, IssueCommentCommandKind::Hold);
        assert!(
            fixture
                .adapter()
                .record_issue_comment_command(workspace, &first)
                .unwrap()
        );
        let mut replay = first.clone();
        replay.kind = IssueCommentCommandKind::Approve;
        replay.intervention_command_id = None;
        let reopened = fixture.adapter();
        assert!(
            !reopened
                .record_issue_comment_command(workspace, &replay)
                .unwrap()
        );
        assert_eq!(
            reopened
                .issue_comment_command(workspace, &first.issue, "IC_1")
                .unwrap(),
            Some(first.clone())
        );
        assert_eq!(
            reopened
                .issue_comment_command(workspace, &first.issue, "IC_2")
                .unwrap(),
            None
        );
    }

    #[test]
    fn a_record_outside_the_workspace_or_without_a_hold_link_is_rejected() {
        let fixture = Fixture::new("comment-command-reject");
        let workspace = fixture.cwd();
        let store = fixture.adapter();
        let mut unlinked = record(workspace, IssueCommentCommandKind::Hold);
        unlinked.intervention_command_id = None;
        assert!(
            store
                .record_issue_comment_command(workspace, &unlinked)
                .is_err()
        );
        let other = fixture.root.join("other");
        assert!(
            store
                .record_issue_comment_command(
                    other.to_str().unwrap(),
                    &record(workspace, IssueCommentCommandKind::Release)
                )
                .is_err()
        );
    }

    #[test]
    fn a_version_14_ledger_gains_the_empty_comment_table() {
        let fixture = Fixture::new("comment-command-migration");
        let workspace = fixture.cwd();
        let command = record(workspace, IssueCommentCommandKind::Retriage);
        let store = fixture.adapter();
        assert_eq!(
            store
                .issue_comment_command(workspace, &command.issue, "IC_1")
                .unwrap(),
            None
        );
        let connection = Connection::open(fixture.database()).unwrap();
        super::super::tests::make_pre_comment_command_schema(&connection);
        connection.pragma_update(None, "user_version", 15).unwrap();
        drop(connection);
        assert!(
            fixture
                .adapter()
                .record_issue_comment_command(workspace, &command)
                .unwrap()
        );
        let connection = Connection::open(fixture.database()).unwrap();
        assert_eq!(
            super::super::schema_identity(&connection).unwrap(),
            (super::super::APPLICATION_ID, super::super::SCHEMA_VERSION)
        );
    }
}
