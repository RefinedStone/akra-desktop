use super::*;
use crate::application::port::outbound::issue_work_execution_port::ConfirmedIssueControl;
use crate::domain::issue_automation::intervention::IssueInterventionRequest;

impl IssueCommentCommandService {
    pub(super) fn applied_receipt(
        &self,
        key: &IssueCommentRequestKey,
    ) -> Result<Option<IssueInterventionReceipt>> {
        Ok(self
            .store
            .get_issue_intervention(&self.workspace, &key.command_id()?)?
            .and_then(|stored| stored.receipt))
    }

    pub(super) fn authority_receipt(
        &self,
        request: &StoredIssueCommentRequest,
        record: &IssueCommentCommandRecord,
    ) -> Result<Option<IssueInterventionReceipt>> {
        let Some((action, intervention)) = action(record.kind) else {
            return Ok(None);
        };
        let command_id = request.key.command_id()?;
        let work_order_id = issue_work_order_id(&request.key.issue);
        Ok(self
            .execution()?
            .control_command_result(&self.workspace, &work_order_id, &command_id, action)?
            .map(|control| {
                receipt(
                    &request.key,
                    &request.basis,
                    (
                        command_id,
                        work_order_id,
                        intervention.label(),
                        control.authorization_epoch,
                    ),
                )
            }))
    }

    pub(super) fn reconcile_receipt(
        &self,
        record: &IssueCommentCommandRecord,
        receipt: IssueInterventionReceipt,
    ) -> Result<IssueInterventionReceipt> {
        let (_, action) = action(record.kind)
            .ok_or_else(|| anyhow!("the comment request is not an intervention"))?;
        self.store.reconcile_confirmed_comment_control(
            &self.workspace,
            &IssueInterventionRequest {
                command_id: receipt.command_id.clone(),
                issue: record.issue.clone(),
                action,
            },
            &receipt,
        )?;
        Ok(receipt)
    }

    pub(super) fn execute_accepted(
        &self,
        request: &StoredIssueCommentRequest,
        record: &IssueCommentCommandRecord,
    ) -> Result<Option<IssueInterventionReceipt>> {
        if let Some(receipt) = self.applied_receipt(&request.key)? {
            return Ok(Some(receipt));
        }
        let prior = self.authority_receipt(request, record).or_else(|error| {
            self.records
                .close_accepted_request(&request.key, IssueCommentRequestAcceptance::Uncertain)?;
            Err(error)
        })?;
        if let Some(receipt) = prior {
            return self.reconcile_receipt(record, receipt).map(Some);
        }
        let Some((action, intervention)) = action(record.kind) else {
            return Ok(None);
        };
        let work_order_id = issue_work_order_id(&request.key.issue);
        let command_id = request.key.command_id()?;
        let applied = self
            .execution()?
            .apply_confirmed_control(
                &self.workspace,
                &ConfirmedIssueControl {
                    work_order_id: &work_order_id,
                    command_id: &command_id,
                    action,
                    expected_epoch: request.basis.authorization_epoch,
                    authorize: &|| {
                        Ok(self.current_status(&request.basis, &request.key, record)?
                            == IssueCommentRequestStatus::Pending)
                    },
                },
            )
            .or_else(|error| {
                self.records.close_accepted_request(
                    &request.key,
                    IssueCommentRequestAcceptance::Uncertain,
                )?;
                Err(error)
            })?;
        let Some(control) = applied else {
            self.records
                .close_accepted_request(&request.key, IssueCommentRequestAcceptance::Refused)?;
            return Ok(None);
        };
        self.reconcile_receipt(
            record,
            receipt(
                &request.key,
                &request.basis,
                (
                    command_id,
                    work_order_id,
                    intervention.label(),
                    control.authorization_epoch,
                ),
            ),
        )
        .map(Some)
    }
}

fn receipt(
    key: &IssueCommentRequestKey,
    basis: &IssueCommentRequestBasis,
    (command_id, work_order_id, label, epoch): (String, String, &str, u64),
) -> IssueInterventionReceipt {
    IssueInterventionReceipt {
        issue: key.issue.clone(),
        command_id,
        action: label.into(),
        work_order_id: Some(work_order_id),
        authorization_epoch: epoch,
        changed: epoch != basis.authorization_epoch,
        delivery: None,
        handoff: None,
    }
}
