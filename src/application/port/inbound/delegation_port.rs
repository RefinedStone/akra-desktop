//! The background poller may advance registered jobs, but cannot supply PR inputs.

use std::sync::Arc;

use anyhow::Result;
use futures_util::future::BoxFuture;

use crate::application::port::outbound::{
    agent_backend_port::{AgentBackendPort, TextDispatchProfile},
    delegation_store_port::{DelegationStorePort, Job},
};

#[derive(Clone, Copy)]
pub(crate) struct InteractiveBackends<'a> {
    pub chat: &'a dyn AgentBackendPort,
    pub codex: &'a dyn AgentBackendPort,
    pub workspace: &'a str,
    pub issue_review_profile: TextDispatchProfile,
}

/// Only poll a selected conversation's account when the durable job can be claimed.
pub(crate) type SelectedAccount<'a> = BoxFuture<'a, Option<(String, [u8; 32])>>;

pub(crate) trait DelegationReconcilePort: Send + Sync {
    fn reconcile<'a>(
        &'a self,
        store: &'a Arc<dyn DelegationStorePort>,
        job: Job,
        backends: InteractiveBackends<'a>,
        account: SelectedAccount<'a>,
    ) -> BoxFuture<'a, Result<()>>;
}
