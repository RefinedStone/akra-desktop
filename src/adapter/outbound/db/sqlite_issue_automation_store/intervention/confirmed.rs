use super::*;
use crate::domain::issue_automation::comment_command::COMMENT_REQUEST_CONTROL_PREFIX;
use crate::domain::issue_automation::coordinator::issue_work_order_id;

pub(in crate::adapter::outbound::db::sqlite_issue_automation_store) fn reconcile(
    adapter: &SqliteIssueAutomationStoreAdapter,
    workspace: &str,
    request: &IssueInterventionRequest,
    receipt: &IssueInterventionReceipt,
) -> Result<()> {
    request.validate()?;
    validate_reference_scope(workspace, &request.issue)?;
    if !request
        .command_id
        .starts_with(COMMENT_REQUEST_CONTROL_PREFIX)
        || !matches!(
            request.action,
            IssueInterventionAction::Release | IssueInterventionAction::Retriage
        )
        || request.command_id != receipt.command_id
        || receipt.work_order_id.as_deref() != Some(issue_work_order_id(&request.issue).as_str())
        || receipt.delivery.is_some()
        || receipt.handoff.is_some()
    {
        bail!("reconciliation requires the exact confirmed comment control receipt");
    }
    adapter.with_connection(workspace, |connection, guard| {
        transaction(connection, guard, |tx| {
            begin_in_transaction(tx, workspace, request)?;
            finish_in_transaction(tx, workspace, receipt)
        })
    })
}

pub(super) fn projects_held(
    connection: &Connection,
    workspace: &str,
    receipt: &IssueInterventionReceipt,
) -> Result<bool> {
    if !receipt
        .command_id
        .starts_with(COMMENT_REQUEST_CONTROL_PREFIX)
    {
        return Ok(true);
    }
    // A delayed Release still needs its receipt, but must not undo a later Hold or TakeOver.
    // A later Retriage advances the epoch without writing Held, so it does not supersede Release.
    Ok(connection.query_row(
        "SELECT NOT EXISTS (
            SELECT 1 FROM issue_intervention_commands
            WHERE workspace_dir=?1 AND issue_key=?2
              AND json_extract(receipt_json,'$.authorizationEpoch')>?3
              AND json_extract(request_json,'$.action.kind') IN ('hold', 'take_over', 'release')
        )",
        params![
            workspace,
            issue_key(&receipt.issue)?,
            i64::try_from(receipt.authorization_epoch)?
        ],
        |row| row.get(0),
    )?)
}
