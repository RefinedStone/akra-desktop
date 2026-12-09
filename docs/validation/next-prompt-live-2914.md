# #2914 실제 Codex 보조 추론 인수

2026-12-08, Windows, stock Codex 0.171.0, 기존 사용자 승인 범위에서 synthetic 입력 한 건을 Gateway와 동일한 ConversationAuxiliary/native worker로 검증했다. 실제 프로필을 읽는 명시적인 ignored 시험이며 일반 CI에는 포함되지 않는다. 사용자 원본 대화, credential 원문, global instructions 원문 및 계정 식별자는 출력하거나 저장하지 않는다.

## 실제 결과 및 blocker

| 항목 | 관측 |
| --- | --- |
| 기존 로그인 | ChatGPT account type 확인 |
| 0.171.0 handshake / effective config / MCP | no-turn 진단 성공 |
| 최초 서비스 요청 | 1건, unavailable, 후보 없음, 1,402ms |
| 실제 보고 토큰 | 없음 (null/미확인) |
| thread/start 검사 | instructionSources 비어 있지 않음, 다른 관측 격리 조건 통과 |
| model turn | 사전 조건 거절, 성공한 실모델 추론 없음 |

별도 no-turn 진단에서 project_doc_max_bytes=0 / project_doc_fallback_filenames=[]를 적용해도 instructionSources가 남았다. upstream [agents_md_manager.rs](https://github.com/openai/codex/blob/rust-v0.171.0/codex-rs/core/src/agents_md_manager.rs#L104-L146)는 전역/스레드 instructions와 project 파일 제한을 구분한다. 기존 프로필의 전역 지시문을 읽거나 수정하지 않았고, 안전 검사를 약화하거나 자격 증명을 복사하지 않는다. 현재 0.171.0에서 인증을 재사용하면서 전역 지시문만 차단하는 검증된 공개 프로토콜이 확보되기 전까지 live 검증은 차단 상태이다. 별도로 인증된 깨끗한 CODEX_HOME이 이미 준비되어 있는 경우 명시적으로 그 프로필을 선택해 재실행할 수 있다. 계정/프로필 변경 및 별도 API 과금은 자동으로 수행하지 않는다.

## 재현

Windows Git Bash, Rust 1.95.0 (환경은 해당 명령에만 적용):

```sh
AKRA_LIVE_NEXT_PROMPT_SMOKE=1 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1 AKRA_CONVERSATION_CODEX_TITLE=0 cargo test --locked --lib native_auxiliary_live_profile_preflight --target x86_64-pc-windows-msvc -- --ignored --nocapture
AKRA_LIVE_NEXT_PROMPT_SMOKE=1 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1 AKRA_CONVERSATION_CODEX_TITLE=0 cargo test --locked --lib native_auxiliary_live_next_prompt_smoke --target x86_64-pc-windows-msvc -- --ignored --nocapture
```

첫 명령은 model-free readiness만 출력하며, 두 번째는 사전 조건과 ordinary subscription quota가 확인될 때 synthetic 보조 요청 최대 1건만 실행한다. Gateway의 기존 12초 제한 및 엄격한 후보 parser를 사용하며 실패 시 다른 경로 재시도는 하지 않는다. `unavailable` 또는 사전 조건 실패는 실제 모델 합격으로 세지 않는다. #2914는 열어 둔다.

리뷰 대응: 무추론 readiness는 `classification=ready/blocked/error`를 출력한다. 인프라·프로토콜·cleanup 오류는 테스트 실패이며, 차단은 실제 추론 성공이 아니다. 기존 NativeWorker가 전용 프로세스와 정리 소유권을 유지한다. 실제 smoke worker는 동일 RPC에서 account/read → account/rateLimits/read → account/read를 turn/start 직전에 수행하며 최초 진단의 계정 binding과 fresh ordinary admission이 일치할 때만 실행한다. 계정 ID 또는 email/plan이 미확인이면 fail-closed한다. upstream의 원자적 quota 예약 보장은 없다.


### 보조 전용 프로필 선택

이미 동일한 구독 계정으로 별도 인증하고 전역 지시문이 없는 보조용 프로필을 준비한 경우, Gateway를 시작할 때 `AKRA_CONVERSATION_CODEX_HOME`에 기존 절대 디렉터리를 명시한다. 원래 본 대화의 CODEX_HOME 설정은 그대로 둔다. 이 선택은 로그인/인증 파일 복제/설정 수정이 아니며, 사용자가 직접 선택한 프로필에 대해서만 기존 사전 검사를 수행한다. 프로필이 준비되지 않았다면 위 차단 상태를 유지한다. 실제 모델 성공 또는 품질 합격을 의미하지 않는다.

## 2026-12-09 macOS 실제 결과 (차단 해소)

macOS arm64, 공식 npm 패키지 `@openai/codex@0.171.0` (별도 설치 경로를 PATH 앞에 둠; 사용자의 기본 codex 와 설정은 변경하지 않음). 전역 `AGENTS.md` 가 빈 파일인 기존 프로필을 사용했다. 이 프로필에서 `instructionSources` 는 비어 있었다.

실제 턴 전에 두 결함을 찾아 고쳤다.

| 결함 | 관측 | 수정 |
| --- | --- | --- |
| 기동 시 `account/updated` 거절 | 0.171.0 은 `account/read` 처리 중 `reason: "workspaceRoutingReady"` 알림을 보낸다. 스키마상 "같은 인증 소유자의 초기 routing 발견 완료"이다. admission 이 이를 계정 변경으로 보고 `protocol_error` 로 끝냈다. | 이 reason 만 허용한다. 다른 reason, `null`, `account/login/completed` 는 거절한다. 이 거절은 turn 전의 모든 RPC (initialize, config/read, account/read, thread/start, MCP inventory, quota) 에 적용한다. 그래서 quota binding 이 없는 일반 제품 worker 도 계정 변경 알림 뒤에는 `turn/start` 를 보내지 않는다. turn 직전 `account/read` 의 동일 계정 재비교는 binding 이 있는 검증 경로에만 있다. |
| 격리 프로세스의 `openai_base_url` 고정 | 격리 app-server 에 `-c openai_base_url="https://api.openai.com/v1"` 를 넘겼다. 명시 값은 ChatGPT backend 를 대체한다. ChatGPT 로그인 turn 이 `wss://api.openai.com/v1/responses` 로 가서 `401 Missing scopes: api.responses.write` 로 5회 재연결 후 12초 timeout 이 되었다. 같은 override 를 넣은 독립 app-server 재현에서도 같은 401 이 났고, 빼면 성공했다. | override 를 제거한다. effective config 의 `openai_base_url` 은 미설정(`null`)일 때만 통과한다. 사용자 설정이 값을 지정하면 fail-closed 한다. 위임(`codex_thread`) 경로도 같은 격리 프로세스를 쓰므로 함께 고친다. |

수정 후 결과 (synthetic 입력, 실제 원본 대화 미사용):

| 시험 | 결과 | 시간 | 보고 토큰 (input / cached / output) |
| --- | --- | --- | --- |
| `native_auxiliary_live_profile_preflight` | ready, 모델 턴 0 | - | - |
| `native_auxiliary_live_next_prompt_smoke` | completed, 후보 있음 | 5,061ms | 4,630 / 0 / 53 |
| `native_auxiliary_live_title_smoke` (#2913, 신규) | completed, 후보 30 grapheme | 4,232ms | 4,507 / 0 / 27 |

입력 토큰의 대부분은 고정 base/developer instructions 와 도구 없는 turn 의 기본 문맥이다. 화폐 비용은 측정하지 않는다.

재현 (macOS):

```sh
PATH=<0.171.0 설치 경로>/node_modules/.bin:$PATH AKRA_LIVE_NEXT_PROMPT_SMOKE=1 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1 AKRA_CONVERSATION_CODEX_TITLE=0 cargo test --locked --lib native_auxiliary_live_next_prompt_smoke -- --ignored --nocapture
PATH=<0.171.0 설치 경로>/node_modules/.bin:$PATH AKRA_LIVE_TITLE_SMOKE=1 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=0 AKRA_CONVERSATION_CODEX_TITLE=1 cargo test --locked --lib native_auxiliary_live_title_smoke -- --ignored --nocapture
```

Windows 프로필의 비어 있지 않은 전역 지시문 차단은 이 수정과 별개이며 그대로 fail-closed 한다.
