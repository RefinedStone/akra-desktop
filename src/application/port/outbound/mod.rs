/*
 * outbound port들은 application service가 필요로 하는 외부 능력의 목록이다.
 * 이 파일은 service 관점의 의존성 지도를 보여 주며, adapter/outbound가 각 port를 실제 I/O로 구현한다.
 */
// app-server prompt log port는 main/worker Codex session 입출력 trace를 admin surface에 제공한다.
pub(crate) mod agent_backend_port;
pub mod app_server_prompt_log_port;
pub(crate) mod auxiliary_model_port;
// chat page driver port 는 local 연결의 Desktop 위임 ChatGPT 페이지에 보내고 관찰한다 (plan 37 §5.2).
pub(crate) mod chat_page_driver_port;
pub mod goal_orchestration_port;
// conversation thread turn options keep user-selected model/effort scoped to an app-server thread.
pub mod conversation_thread_turn_options_port;
// kernel event log port 는 커널의 판단 사건을 저장소별 추가 전용 기록에 쓰고 읽는다 (plan 19 Q3).
pub mod kernel_event_log_port;
pub mod kernel_gateway_port;
pub mod observed_turn_port;
pub mod task_delivery_evidence_repository_port;
pub(crate) mod task_evidence_artifact_availability_port;
pub(crate) mod task_evidence_artifact_removal_port;
pub(crate) mod task_evidence_maintenance_repository_port;
pub mod task_evidence_repository_port;
pub mod task_verification_repository_port;
// planning reset route port 는 입구의 planning 초기화를 저장소 커널의 명령으로 보낸다 (plan 18 K4-9a).
pub mod planning_reset_route_port;
pub mod repository_state_port;
// gateway upstream port는 akra-gateway 세션마다 codex app-server 와 이어진 바이트 스트림을 연다.
pub mod dots_port;
// chats port 는 사용자의 ChatGPT 개인 대화를 읽는 경계이다 (D-19, plan 25). dots 와 같은 토큰, 다른 경로이다.
pub mod chats_port;
pub mod gateway_upstream_port;
// git history port 는 저장소의 ref 와 커밋 이력을 읽는 경계다 (plan 27).
pub mod git_history_port;
// git operation journal port 는 저장소마다 하나인 git 작업 일지의 경계다 (plan 27 G3).
pub mod git_operation_journal_port;
// git workspace port 는 작업 트리의 상태를 읽고 저장소를 고치는 경계다 (plan 27 G3).
pub mod git_workspace_port;
// issue code validator runner port 는 승인한 코드 검증기를 격리해 실행하는 경계이다 (#2431).
pub mod issue_code_validator_runner_port;
// issue core port 는 이슈 공유본의 조회와 게시 계약이다 (#2415).
pub mod issue_core_port;
// evidence vault port 는 사용자 확인이 필요한 복원 진입점이다. 일반 계약과 분리한다 (#2415).
pub mod evidence_vault_port;
// issue snapshot port 는 원격 게시본의 원시 값을 읽는다. 신뢰된 처리 경로만 쓴다 (#2420).
pub mod issue_snapshot_port;
// issue field requirement port 는 공급자가 이슈 유형마다 요구하는 필수 필드를 읽는다 (#2433).
pub mod issue_field_requirement_port;
// issue board field port 는 보드 항목의 필드를 읽고 고친다. 본문 쓰기와 승인이 다르다 (#2435).
pub mod issue_board_field_port;
// issue update port 는 기존 이슈의 제목과 본문을 고친다. 승인한 게시 경로만 쓴다 (#2423).
pub mod issue_update_port;
// issue publish intent journal port 는 게시 의도 일지의 경계이다 (#2424).
pub mod issue_comment_command_port;
pub mod issue_feedback_port;
pub mod issue_feedback_store_port;
pub mod issue_publish_intent_journal_port;
pub mod jira_issue_feedback_api_port;
// issue policy source port 는 사용자와 프로젝트의 이슈 정책 파일을 읽는 경계이다 (#2416).
pub mod issue_policy_source_port;
// 자동화 정책의 독립된 사용자/프로젝트 파일 읽기 경계다 (#2540).
pub mod issue_automation_policy_source_port;
// vault key store port 는 Vault 키를 두는 OS 키 저장소의 계약이다 (#2422).
pub mod vault_key_store_port;
// issue review model port 는 이슈 초안 품질 검토에 쓰는 모델의 경계이다 (#2430).
pub mod issue_review_model_port;
// deadline assessment has a bounded read-only model and immutable repository evidence.
pub mod issue_account_quota_port;
pub mod issue_assessment_evidence_port;
pub mod issue_assessment_model_port;
// evidence vault backup port 는 복구 키로 여는 Vault 백업의 내보내기와 가져오기 계약이다 (#2432).
pub mod evidence_vault_backup_port;
// issue template source port 는 대상 저장소의 이슈 템플릿 파일을 읽는 경계이다 (#2417).
pub mod issue_template_source_port;
// GitHub automation port는 PR 생성, merge, comment 같은 쓰기 작업을 추상화한다.
pub mod github_automation_port;
// GitHub PR validation port는 review/CI/merge 관찰 snapshot의 read-only 계약을 정의한다.
pub mod github_pr_validation_port;
// GitHub review poller port는 review thread 조회와 상태 수집 계약을 정의한다.
pub mod github_review_poller_port;
pub(crate) mod pr_creation_offer_port;
pub(crate) mod pr_review_port;
// review center repository port는 approval/review inbox와 history truth를 읽고 쓰는 저장소 경계다.
pub mod review_center_repository_port;
// clipboard image probe port는 OS 클립보드 이미지를 스테이징 파일로 읽는 경계다.
pub mod clipboard_image_probe_port;
// interactive turn runtime port는 app-server와 대화 turn을 실행하는 능력을 분리한다.
pub mod interactive_turn_runtime_port;
// thread transcript port 는 스레드 기록에서 글만 읽는 조회 경계다.
pub mod context_path_evidence_port;
pub mod external_resource_version_port;
pub mod thread_transcript_port;
// repository identity port 는 폴더가 속한 저장소의 안정 식별자를 찾는 경계다.
pub mod repository_identity_port;
// work context store port 는 외부 문서와 범위의 관계를 저장하는 장부 경계다.
pub mod work_context_store_port;
// MCP hub backend port 는 MCP 서버 등록부와 필요할 때만 여는 연결을 추상화한다.
pub mod mcp_hub_backend_port;
pub mod mcp_write_approval_port;
// parallel agent worker port는 병렬 lane에서 실제 agent 작업을 시작하는 경계다.
pub mod parallel_agent_worker_port;
// parallel agent profile repository port는 workspace별 agent profile JSON 저장 경계를 분리한다.
pub mod parallel_agent_profile_repository_port;
// parallel mode runtime event log port는 authority store의 변경 이벤트 feed를 읽는 경계다.
pub mod parallel_mode_runtime_event_log_port;
// parallel mode runtime port는 worktree와 branch 준비 같은 로컬 런타임 조작을 추상화한다.
pub mod parallel_mode_runtime_port;
// planning authority port는 현재 planning 상태를 읽고 reset하는 권한 있는 저장소 경계다.
pub mod planning_authority_port;
pub mod planning_legacy_namespace_port;
// planning task repository port는 task queue의 영속 조회와 변경 계약을 제공한다.
pub mod planning_task_repository_port;
// 작업 지시의 영구 등록과 task 계보를 planning authority에서 원자적으로 저장한다.
pub mod planning_work_order_repository_port;
// planning worker port는 hidden planning session 실행 경계를 정의한다.
pub mod planning_worker_port;
// planning workspace port는 directions와 supporting files가 놓인 작업공간 접근을 추상화한다.
pub mod planning_workspace_port;
// PR validation remediation port는 finding별 idempotent 작업 요청 경계를 정의한다.
pub mod pr_validation_remediation_port;
// PR validation rollout evidence port는 repository-local evidence bytes를 application 판정과 분리한다.
pub mod pr_validation_rollout_evidence_port;
// PR validation rollout evidence store port persists validated snapshots and collection ownership.
pub mod pr_validation_rollout_evidence_store_port;
// session catalog port는 app-server 세션 목록과 상세 조회를 service에서 사용할 계약으로 둔다.
pub mod session_catalog_port;
// startup probe port는 실행 전 환경 점검을 외부 명령이나 파일 접근에서 분리한다.
pub mod startup_probe_port;
// telegram bot port는 Telegram HTTP 호출을 bot runner의 테스트 가능한 경계로 만든다.
pub mod telegram_bot_port;
// Telegram global runner lease는 bot id별 update stream을 머신 전체에서 한 workspace에 묶는다.
pub mod telegram_global_runner_lease_port;
// telegram issue notification port 는 이슈 알림의 cursor, intent 장부, 결정 조회이다 (IA8-3).
pub mod telegram_issue_notification_port;
// telegram update ledger port는 workspace별 polling cursor와 명령 idempotency를 영속화한다.
pub mod telegram_update_ledger_port;

pub mod issue_create_port;

pub mod issue_creation_journal_port;

// 이슈 자동화의 독립 장부 계약이다 (#2536).
pub mod issue_automation_restart_registry_port;
pub mod issue_automation_store_port;
pub use issue_automation_restart_registry_port::{
    IssueAutomationRestartEntry, IssueAutomationRestartRegistryPort,
};
pub mod issue_collection_origin_port;
// 이슈 출처의 발견과 안정 ID 재동기화 계약이다 (#2537).
pub mod issue_source_claim_port;
pub mod issue_source_port;
pub mod issue_work_execution_port;
pub mod task_evidence_artifact_port;
pub mod task_verification_runner_port;

pub(crate) mod delegation_store_port;
pub mod issue_creation_provenance_port;
pub mod issue_form_repository_port;

pub(crate) mod extension_state_store_port;
pub mod issue_work_steering_port;
pub(crate) mod vault_native_confirmation_port;
pub(crate) mod vault_restore_workspace_port;

pub mod storage_analysis_port;

pub mod jira_issue_source_api_port;
pub mod linear_issue_api_port;
pub mod provider_credential_mutation_port;
pub mod provider_credentials_port;

pub mod provider_work_port;

pub mod conversation_workspace_store_port;

pub mod git_operator_repository_port;
pub(crate) mod goal_port;
