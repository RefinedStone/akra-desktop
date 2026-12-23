/*
 * composition은 process-level production wiring root다.
 *
 * application layer는 concrete adapter를 알면 안 되고, inbound adapter도 production
 * outbound graph를 직접 조립하지 않는다. 이 top-level 모듈만 실제 outbound adapter를
 * application port/service 계약에 연결한다.
 */
pub(crate) mod attention;
pub(crate) mod pr_creation_offer;
// ChatGPT PoC shim host 등록 (plan 37 A1). 임시 기능이다. 제거 단위의 일부이다.
mod chatgpt_shim;
pub(crate) mod claude_host;
pub(crate) mod conversation_auxiliary;
pub(crate) mod conversation_workspace;
pub(crate) mod core_effect_runner;
pub(crate) mod core_effect_worker;
pub(crate) mod core_turn_submission;
pub(crate) mod desktop_restore;
// Only the in-memory Gateway protocol regression harness remains.
#[cfg(test)]
pub(crate) mod gateway_kernel_client_runtime;
pub(crate) mod issue_collection;
pub(crate) mod issue_confirmation;
pub(crate) mod issue_observer;
pub(crate) mod issue_work_execution;
mod jira_draft;
pub(crate) mod kernel_command_execution;
pub(crate) mod kernel_event_recorder;
pub(crate) mod kernel_extensions;
pub(crate) mod kernel_host;
pub(crate) mod kernel_routed_planning_admin;
pub(crate) mod native_client_runtime;
pub(crate) mod operation_inspection;
pub(crate) mod planning_task_list;
mod pr_review;
pub(crate) mod production;
pub(crate) mod provider_credentials;
pub(crate) mod repository_extensions;
pub(crate) mod repository_kernel;
pub(crate) mod repository_observer;
pub(crate) mod task_result;

pub(crate) mod storage_extension;
mod stored_command_recording;
pub(crate) mod task_delivery_evidence;
pub(crate) mod task_evidence;
mod task_evidence_outbox;
pub(crate) mod task_verification;
pub(crate) mod telegram_issue;

pub(crate) mod task_usage;
