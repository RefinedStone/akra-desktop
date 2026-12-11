/*
 * inbound adapter들은 사용자가 시스템에 들어오는 표면이다. 각 모듈은 입력 형식과
 * 화면/프로토콜별 상태를 application service 호출로 바꾸며, domain 규칙을 직접 복제하지 않는다.
 */
pub mod admin_api;
// CLI는 스크립트와 운영자가 직접 실행하는 명령줄 진입점이다.
pub mod cli;
mod desktop_agent_bridge;
pub(crate) mod desktop_browser_bridge;
mod desktop_confirmation_bridge;
mod desktop_runtime_bridge;
// gateway는 데스크톱 앱 같은 로컬 클라이언트를 codex app-server 에 중계하는 akra-gateway 데몬이다.
pub mod gateway;
// kernel_protocol은 akra/kernel/* 응용 프로토콜의 직렬화 타입과 core 변환이다 (plan 18 K3).
pub mod kernel_protocol;
// Telegram bot은 채팅 업데이트를 planning control 명령과 응답 텍스트로 변환한다.
pub mod telegram_bot;
// TUI는 native-first 사용자 흐름의 주 표면이며 app-server 스트림과 planning 상태를 한 화면에 엮는다.
mod desktop_backup_preview;
mod desktop_restore_bridge;
pub mod tui;

pub(crate) mod provider_credential_prompt;

pub(crate) mod provider_credential_migration;

#[cfg(windows)]
pub mod vault_native_confirmation;
