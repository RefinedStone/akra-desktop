pub(crate) mod akra_issue_work_steering;
/*
 * outbound adapter들은 application port를 실제 I/O로 옮기는 위치다.
 * service는 이 파일 아래 구현체 대신 port trait만 바라보므로, app-server나 GitHub 같은
 * 외부 계약 변경은 이 계층에서 흡수하는 것이 기본 방향이다.
 */
pub mod app_server;
// chatgpt_shim 은 ChatGPT PoC 의 app-server 대역 host 이다 (plan 37). 임시 기능이고 composition 만 쓴다.
pub(crate) mod chatgpt_shim;
// claude_cli 는 작업자의 턴과 Desktop 대화를 `claude -p` 로 실행한다 (plan 17 R7).
pub(crate) mod claude_cli;
// db는 sqlite 같은 영속 저장소 접근을 담당한다.
pub mod db;
// filesystem은 planning workspace와 로컬 파일 배치를 port 계약에 맞게 읽고 쓴다.
pub mod filesystem;
pub(crate) mod gateway_kernel_client;
// git은 worktree, branch, merge 같은 로컬 Git 런타임 조작을 캡슐화한다.
pub mod git;
// issue_code_validator 는 승인한 코드 검증기를 격리된 임시 작업 공간에서 실행한다 (#2431).
pub mod issue_code_validator;
// issue_work_fake 는 Issue Core 와 Evidence Vault 계약의 메모리 가짜 구현이다 (#2415).
pub mod issue_work_fake;
// issue_review_model_fake 는 이슈 초안 검토 모델의 메모리 가짜 구현이다 (#2430).
pub(crate) mod issue_assessment_model;
pub mod issue_review_model_fake;
pub(crate) mod openai_auxiliary;
// parallel_worker_engine 은 작업자 엔진(Codex, Claude)마다 맞는 adapter 를 고른다.
pub(crate) mod openai_review;
pub(crate) mod parallel_worker_engine;
// vault_key_store 는 Vault 키를 OS 키 저장소에 두는 구현과 메모리 가짜 구현이다 (#2422).
pub mod vault_key_store;
// MCP hub backend 는 hub 전용 codex app-server 로 MCP 서버에 필요할 때만 연결한다.
pub mod mcp_hub;
// github은 PR, review, issue 상태를 원격 GitHub API 호출로 연결한다.
pub mod github;
// jira 는 Jira Cloud 이슈의 안정 ID, 본문, 필수 필드를 읽고 (#2433), 승인한 공유본으로 제목과 본문을 고친다 (#2434).
pub mod jira;
pub mod linear;
// telegram은 inbound bot runner가 사용할 Telegram HTTP API 경계를 구현한다.
pub(crate) mod extension_gateway_client;
pub(crate) mod native_vault_confirmation;
pub(crate) mod tech_blog_worker;
pub mod telegram;

pub mod storage_analysis;

pub(crate) mod native_credential_prompt;

pub mod provider_key_store;

pub(crate) mod provider_http;

fn ring_provider() -> rustls::crypto::CryptoProvider {
    #[expect(
        deprecated,
        reason = "rustls 0.23.48 deprecates ring for lack of post-quantum support. Keep the pinned backend until a cross-platform migration."
    )]
    rustls::crypto::ring::default_provider()
}
