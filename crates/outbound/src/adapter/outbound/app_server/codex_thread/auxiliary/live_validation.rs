//! Shared, model-free diagnostics for explicit synthetic live validation.
use super::*;
use crate::application::port::outbound::issue_account_quota_port::IssueAccountQuota;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveReadiness {
    Ready,
    Process,
    Protocol,
    Timeout,
    Config,
    Account,
    Thread,
    InstructionSources,
    Mcp,
    Quota,
    Cleanup,
}
impl LiveReadiness {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Process => "process_unavailable",
            Self::Protocol => "protocol_error",
            Self::Timeout => "diagnostic_timeout",
            Self::Config => "configuration_or_version_unavailable",
            Self::Account => "chatgpt_account_unavailable",
            Self::Thread => "thread_policy_unavailable",
            Self::InstructionSources => "instruction_sources_present_or_unknown",
            Self::Mcp => "mcp_inventory_unavailable",
            Self::Quota => "ordinary_subscription_usage_or_account_not_confirmed",
            Self::Cleanup => "cleanup_unconfirmed",
        }
    }
    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::Process | Self::Protocol | Self::Timeout | Self::Config | Self::Cleanup
        )
    }
}

pub struct LiveReport {
    pub readiness: LiveReadiness,
    pub account: Option<OrdinaryAccount>,
    pub quota: Option<Value>,
}
impl LiveReport {
    pub fn unavailable(readiness: LiveReadiness) -> Self {
        Self {
            readiness,
            account: None,
            quota: None,
        }
    }
    pub fn public(&self) -> Value {
        json!({"status":self.readiness.label(),"classification":if self.readiness.is_error() {"error"} else if self.readiness==LiveReadiness::Ready {"ready"} else {"blocked"},
            "modelTurns":0,"quotaRead":self.quota.is_some()})
    }
}

pub async fn diagnose<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    home: &Path,
    cwd: &Path,
    model: Option<&str>,
) -> LiveReport {
    use LiveReadiness::*;
    if initialize(rpc, home, cwd).await.is_none() {
        return LiveReport::unavailable(Config);
    }
    let Some(account) = rpc
        .call("account/read", json!({"refreshToken":false}), setup_notice)
        .await
    else {
        return LiveReport::unavailable(Protocol);
    };
    if account["account"]["type"] != "chatgpt" {
        return LiveReport::unavailable(Account);
    }
    let Some(params) = isolated_thread_params(cwd, model, AuxiliaryKind::NextPrompt) else {
        return LiveReport::unavailable(Thread);
    };
    let Some(response) = rpc.call("thread/start", params, setup_notice).await else {
        return LiveReport::unavailable(Protocol);
    };
    let mut readiness = if !empty_array(&response["instructionSources"]) {
        InstructionSources
    } else if let Some(id) = checked_thread_id(&response, cwd, model) {
        match rpc
            .call("mcpServerStatus/list", json!({"threadId":id}), setup_notice)
            .await
        {
            Some(reply) if disabled_mcp_status(&reply) => Ready,
            Some(_) => Mcp,
            None => Protocol,
        }
    } else {
        Thread
    };
    if let Some(id) = valid_id(&response["thread"]["id"])
        && rpc
            .call("thread/unsubscribe", json!({"threadId":id}), setup_notice)
            .await
            .is_none()
    {
        readiness = Cleanup;
    }
    if readiness.is_error() {
        return LiveReport::unavailable(readiness);
    }
    let Some(quota) = rpc
        .call("account/rateLimits/read", json!({}), setup_notice)
        .await
    else {
        return LiveReport::unavailable(Protocol);
    };
    let Some(after) = rpc
        .call("account/read", json!({"refreshToken":false}), setup_notice)
        .await
    else {
        return LiveReport::unavailable(Protocol);
    };
    let binding = OrdinaryAccount::from_replies(&account, &quota)
        .filter(|expected| expected.matches_account(&after));
    if readiness == Ready
        && (binding.is_none()
            || super::super::account_limits::admission(quota.clone()) != IssueAccountQuota::Allowed)
    {
        readiness = Quota;
    }
    LiveReport {
        readiness,
        account: binding,
        quota: Some(quota),
    }
}

pub async fn live_preflight(model: &CodexNativeAuxiliary) -> LiveReport {
    let home = model.home.clone();
    let model_name = model.model.clone();
    let slots = model.worker.slots.clone();
    let work=model.worker.run(move |handle, mut stop| {
        let directory=match IsolatedDirectory::create(){Ok(dir)=>dir,Err(_)=>return Some(LiveReport::unavailable(LiveReadiness::Process))};
        if is_stopped(&mut stop) { return Some(LiveReport::unavailable(LiveReadiness::Timeout)); }
        let Some(mut child)=start_process(&directory,&home) else { return Some(LiveReport::unavailable(LiveReadiness::Process)); };
        let report=if is_stopped(&mut stop) {
            LiveReport::unavailable(LiveReadiness::Timeout)
        } else {
            handle.block_on(async {
                let Some(mut rpc)=process_rpc(&mut child) else { return LiveReport::unavailable(LiveReadiness::Process); };
                tokio::select! {
                    biased;
                    _=&mut stop=>LiveReport::unavailable(LiveReadiness::Timeout),
                    result=tokio::time::timeout(Duration::from_secs(10), diagnose(&mut rpc,&home,&directory.cwd,model_name.as_deref()))=>
                        result.unwrap_or_else(|_| LiveReport::unavailable(LiveReadiness::Timeout)),
                }
            })
        };
        if child.terminate_and_wait().is_err() {
            slots.close();
            return Some(LiveReport::unavailable(LiveReadiness::Cleanup));
        }
        drop(child);
        drop(directory);
        Some(report)
    });
    // The worker retains ownership and the slot if blocking prepare/reap
    // outlives the caller. Timeout is an error, never a successful receipt.
    match tokio::time::timeout(Duration::from_secs(15), work).await {
        Ok(Some(report)) => report,
        Ok(None) => LiveReport::unavailable(LiveReadiness::Process),
        Err(_) => LiveReport::unavailable(LiveReadiness::Timeout),
    }
}

#[test]
fn native_auxiliary_live_diagnostic_classification_distinguishes_blockers_and_errors() {
    for readiness in [
        LiveReadiness::Process,
        LiveReadiness::Protocol,
        LiveReadiness::Timeout,
        LiveReadiness::Config,
        LiveReadiness::Cleanup,
    ] {
        assert_eq!(
            LiveReport::unavailable(readiness).public()["classification"],
            "error"
        );
    }
    for readiness in [
        LiveReadiness::Account,
        LiveReadiness::Thread,
        LiveReadiness::InstructionSources,
        LiveReadiness::Mcp,
        LiveReadiness::Quota,
    ] {
        assert_eq!(
            LiveReport::unavailable(readiness).public()["classification"],
            "blocked"
        );
    }
}

/// Test-only adapter contract for the composition-owned evaluator. Account
/// binding stays opaque; no credentials or account identity are serialized.
impl CodexNativeAuxiliary {
    pub fn is_next_prompt_only_for_evaluation(&self) -> bool {
        self.next_prompt && !self.title
    }

    /// 켜진 작업이다: `(title, next_prompt)`.
    pub fn purposes_for_evaluation(&self) -> (bool, bool) {
        (self.title, self.next_prompt)
    }

    pub fn bind_account_for_evaluation(&mut self, account: OrdinaryAccount) {
        self.ordinary_account = Some(account);
    }
}

/// Share the exact adapter quota-bucket selection and admission decision,
/// rather than reimplementing subscription policy in the evaluator.
pub fn quota_evaluation_parts(reply: &Value) -> (Option<&Value>, IssueAccountQuota) {
    (
        super::super::account_limits::selected_codex_bucket(reply),
        super::super::account_limits::admission(reply.clone()),
    )
}
