// DB outbound adapter 영역은 planning authority를 SQLite에 저장하고 읽는 구현을 담는다.
// 이 module declaration이 실제 adapter 파일을 `adapter::outbound::db` namespace에 연결한다.
pub mod planning_repository_identity;
pub mod sqlite_akra_work_store;
pub mod sqlite_delegation_store;
pub mod sqlite_issue_automation_restart_registry;
pub mod sqlite_issue_automation_store;
pub mod sqlite_issue_source_claims;
pub use sqlite_issue_automation_restart_registry::SqliteIssueAutomationRestartRegistryAdapter;
pub mod sqlite_planning_authority_adapter;
pub mod sqlite_pr_creation_offers;
pub mod sqlite_pr_review_journal;
pub mod sqlite_work_context_store;

// re-export는 wiring code가 긴 하위 경로 대신 public adapter 이름만 의존하게 한다.
pub use self::sqlite_planning_authority_adapter::{
    SqlitePlanningAuthorityAdapter, SqliteTelegramGlobalRunnerLeaseAdapter, StoredPlanning,
};

pub use self::sqlite_issue_automation_store::SqliteIssueAutomationStoreAdapter;
pub mod extension_state_store;

pub mod sqlite_provider_credentials;

pub use sqlite_provider_credentials::SqliteProviderCredentialLedgerAdapter;

pub mod conversation_workspace_store;
pub mod goal_store;

pub mod engine_settings;

pub mod sqlite_project_context_store;

pub mod sqlite_talk_index;
