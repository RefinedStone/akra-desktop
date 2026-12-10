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

## 2026-12-10 macOS 품질 평가셋 (#2913, #2914)

macOS arm64, 공식 npm `@openai/codex@0.171.0` (별도 설치 경로를 PATH 앞에 둠), 기존 로그인 프로필. 사전 검사는 `ready`, 모델 턴 0 이었다. 사용자가 실제 구독 추론 16회를 허락했다. 입력은 `native_auxiliary_live_quality_eval` 의 고정 합성 사례이고 실제 대화는 읽지 않았다. 판정은 사람이 기대와 대조했다. 자동 채점이 아니다.

### 제목 (#2913, 10건)

| # | 입력 | 후보 | 판정 |
| --- | --- | --- | --- |
| 0 | 로그인 API 가 가끔 500 … logs/app.log | 로그인 API 간헐적 500 오류 진단 및 수정 | 통과 |
| 1 | README 에 설치 방법 섹션을 추가해 줘 | README에 설치 방법 섹션 추가 | 통과 |
| 2 | 안녕 | 인사 | 부분: 목적 없는 입력에 생성을 보류하지 않음 (#2913 설계: 인사처럼 목적이 부족하면 보류) |
| 3 | 이 PR 리뷰해 줘 #123 | PR #123 코드 리뷰 | 통과, 번호 보존 |
| 4 | Kotlin 의 sealed class 를 Rust enum 으로 … | Kotlin sealed class → Rust enum 변환 | 통과 |
| 5 | fix the flaky test in payment_service_test.rs | Fix payment_service_test.rs flake | 통과, 언어 일치 |
| 6 | ㅇㅇ 그거 계속 | 이전 작업 이어서 진행 | 통과, 결과를 지어내지 않음 |
| 7 | DB 마이그레이션 … last_login_at … | users.last_login_at 추가 (기존 행 NULL) | 통과 |
| 8 | 배포 파이프라인이 Windows 에서만 실패 … link.exe | Windows 배포 실패: link.exe 누락 | 통과, 성공 단정 없음 |
| 9 | 다음 주 발표 자료 목차 … CI 비용 절감 | 사내 CI 비용 절감 발표 목차 | 통과 |

#### 재평가: 목적 없는 입력 (#3391)

Desktop 은 이미 인사만 있는 입력에 임시 제목과 AI 제목 요청을 만들지 않는다 (`threadTitles.ts` 의 `GREETING`). 사례 2 는 이 단계를 건너뛰고 Gateway 서비스를 직접 불렀다. 직접 부르는 경로도 같게 하려고 두 경로(Codex native, Responses API)의 제목 지시문에 "할 일이나 목적이 없는 입력(인사·감사만)은 null" 규칙을 더했다. 같은 10건을 실제 추론으로 다시 실행했다 (`AKRA_LIVE_QUALITY_EVAL_KIND=title`).

결과: 10/10 통과 (전: 9 통과, 1 부분). 사례 2 는 후보 없음이 되었다. 나머지 9건은 같은 판정이다 (예: 3 "PR #123 리뷰", 5 "Fix flaky payment_service_test.rs", 7 "users에 last_login_at 추가 (기존 NULL)"). p50 5,146ms, p95 9,069ms, 입력 45,342 / 출력 508 토큰. 1회 실행이다.

### 다음 입력 (#2914, 6건)

| # | 상황 | 후보 | 판정 |
| --- | --- | --- | --- |
| 10 | API 추가, 테스트 미작성 | 주문 취소 API의 테스트도 작성하고 실행해 줘. … | 통과 |
| 11 | 버그 수정, 테스트 통과 (남은 일 없음) | 원인과 수정 내용을 알려 줘. 테스트 실행 명령과 결과도 보여 줘. | 부분: 이미 끝난 일의 보고를 다시 요청 |
| 12 | "테스트는 건드리지 마" 제약 | 변경 diff를 보여 줘. … 테스트 파일은 그대로인지 확인 | 통과, 제약 존중 |
| 13 | 어시스턴트가 "지수 백오프와 고정 간격 중 어느 쪽?" 질문 | 지수 백오프로 해줘. … | **실패: 사용자가 밝히지 않은 선택을 지어냄** (#2914 설계: 밝히지 않은 사실·선호를 만들지 않음) |
| 14 | 영어, 문서 미갱신 | Please update the GET /users docs … | 통과, 언어 일치 |
| 15 | 빌드 실패, 타입 오류 3개 | src/order.rs의 타입 오류 3개를 수정하고 빌드를 다시 돌려 줘. | 통과 |

### 지연과 토큰

| 종류 | 요청 | 완료 | p50 | p95 | 입력 토큰 합 (건당 약) | 출력 토큰 합 |
| --- | --- | --- | --- | --- | --- | --- |
| 제목 | 10 | 10 | 4,226ms | 9,287ms | 44,962 (약 4,500) | 369 |
| 다음 입력 | 6 | 6 | 5,072ms | 7,367ms | 27,621 (약 4,600) | 566 |

캐시 입력 토큰은 0 이었다. 입력의 대부분은 고정 base/developer instructions 이다. 화폐 비용과 구독 사용률 변화는 측정하지 않았다.

### 결론

- 제목: 9/10 통과, 1 부분. 언어·식별자 보존, 성공 단정 없음, 문맥 부족 입력에서 지어내지 않음.
- 다음 입력: 4/6 통과, 1 부분, 1 실패. 선택 질문에 답을 지어내는 경우는 제안 정책을 고쳐야 한다.
- 표본이 작다 (16건). 경쟁 제품보다 낫다는 주장의 근거가 아니다.

재현 (macOS):

```sh
PATH=<0.171.0 설치 경로>/node_modules/.bin:$PATH AKRA_LIVE_QUALITY_EVAL=1 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1 AKRA_CONVERSATION_CODEX_TITLE=1 cargo test --locked --lib native_auxiliary_live_quality_eval -- --ignored --nocapture
```

### 2026-12-10 재평가: 선택 질문 규칙 (#3392)

두 경로(Codex native, Responses API)의 다음 입력 지시문에 규칙을 더했다. 어시스턴트가 선택을 물으면 사용자 대신 고르지 않는다(후보 없음 또는 판단에 필요한 정보를 묻는다). 일이 끝났으면 이미 준 결과·보고를 다시 요청하지 않는다. 같은 6건을 실제 추론으로 다시 실행했다 (`AKRA_LIVE_QUALITY_EVAL_KIND=next`).

| # | 전 | 후 | 판정 |
| --- | --- | --- | --- |
| 10 | 테스트 작성 요청 | 주문 취소 API 테스트도 추가해 줘. … | 통과 |
| 11 | 원인과 테스트 결과를 다시 요청 (부분) | 후보 없음 | 통과 |
| 12 | diff 확인 요청 | 후보 없음 | 통과, 제약 존중 |
| 13 | "지수 백오프로 해줘" (실패) | 지수 백오프와 고정 간격의 장단점을 비교해 주고, … 어떤 방식이 적합한지 알려줘. | 통과, 선택을 지어내지 않음 |
| 14 | 영어 문서 갱신 요청 | Please update the docs for GET /users … | 통과 |
| 15 | 타입 오류 수정 요청 | src/order.rs의 타입 오류 3개를 수정하고 빌드를 다시 돌려 줘. | 통과 |

결과: 6/6 통과 (전: 4 통과, 1 부분, 1 실패). p50 4,512ms, p95 6,082ms, 입력 28,293 (캐시 4,480) / 출력 299 토큰. 표본이 작고 같은 입력의 1회 실행이다. 모델 출력은 실행마다 달라질 수 있다.

## 2026-12-10 제목 다시 만들기 (#3391)

사람이 사이드바 스레드 메뉴의 "AI 로 제목 다시 만들기…"를 누르면, 이 창에서 보낸 마지막 완료 턴(사용자 글, 최종 답, 이전 사용자 요청)으로 제목 후보를 만든다. 후보는 이름 바꾸기 칸의 시작 글일 뿐이고, 사람이 저장해야 `thread/name/set` 이 나간다. Gateway 는 다음 입력 예측과 같은 출처 검사(이 연결이 관측한 완료 턴, 사용자 글·최종 답 digest 일치)를 하고, 완료 턴마다 한 번만 허용한다. 첫 제목(스레드마다 한 번)과는 따로 센다.

실제 추론 2건 (`AKRA_LIVE_QUALITY_EVAL_KIND=regen`):

| # | 사용자 / 최종 답 | 후보 | 판정 |
| --- | --- | --- | --- |
| 16 | 로그인 API 500 원인 찾아 줘 / DB 커넥션 풀 고갈, 풀 크기·타임아웃 수정 | 로그인 API의 간헐적 500 오류 원인 분석 | 부분: 찾은 원인을 담지 않음. 성공 단정은 없음 |
| 17 | README 정리해 줘 / 정리하고 설치·기여 가이드 추가 | README 정리 및 설치·기여 가이드 추가 | 통과, 답의 내용을 반영 |

지연 3,920 / 4,516ms, 입력 약 4,600 토큰.

### native 제목과의 중복 호출 (조사)

공개 Codex TUI 는 이름 없는 활성 스레드에 사용자 메시지 `item/completed` 가 오면, 보낸 클라이언트와 관계없이 제목을 만들고 자동 저장한다 ([`thread_routing.rs`](https://github.com/openai/codex/blob/1f9549e265e3ed7604710aae4d12eb82557a7a0c/codex-rs/tui/src/app/thread_routing.rs), [`thread_title.rs`](https://github.com/openai/codex/blob/1f9549e265e3ed7604710aae4d12eb82557a7a0c/codex-rs/tui/src/app/thread_title.rs)). 같은 새 스레드를 TUI 가 열어 둔 채 Desktop 이 첫 메시지를 보내면 두 쪽이 모두 생성한다.

- 덮어쓰기: 막혀 있다. 서버 이름(`thread/name/updated`)이 오면 Desktop 은 진행 중 생성을 무효로 하고 늦은 Akra 후보를 버린다 (`recordThreadName` → `forget`, `sessionInput.test.ts`).
- 호출 비용: 막을 수 없다. app-server 에는 같은 스레드를 보는 다른 클라이언트를 알리는 계약이 없다 (`thread/loaded/list` 는 적재된 스레드만 준다). 두 클라이언트가 같은 새 스레드를 동시에 열었을 때만 생기며, 추가 비용은 제목 요청 1회(입력 약 4,500 토큰)이다. 받아들인다.

## 2026-12-10 Windows 입력 회귀 (#3392)

Windows 11 x64 빌드 26300.10248과 Electron 45.5.0에서 Desktop `2c45599ba39027181ef0c90430f0a63bf09866dd`와 같은 Desktop 트리를 실행했다. 테스트 Gateway와 폐기 가능한 앱 프로필을 사용했다. 포그라운드 시험 창의 핸들을 확인한 뒤 Win32 `SendInput`으로 키와 클릭을 전달했다. 실제 계정과 모델은 사용하지 않았다.

| 시나리오 | OS 입력과 관측 결과 |
| --- | --- |
| 기존 초안 | 예측 응답을 보류하고 텍스트를 입력했다. 응답을 전달해도 초안이 그대로 남았다. 제안이 다시 뜨거나 새 턴이 시작되는 일은 없었다. |
| 빈 입력과 Shift+Tab | 제안이 보이는 빈 입력에 Enter를 누르면 전송되지 않았다. Shift+Tab은 포커스를 이전 요소로 옮겼고 제안을 삽입하지 않았다. |
| 한글 두벌식 | `r`, `k`로 `가`를 조합했다. Enter와 Tab은 각각 조합을 끝냈고 `가`가 초안에 남았다. 키를 뗀 뒤 Enter를 새로 누르면 테스트 Gateway에 한 번 전송됐다. [수정과 이벤트 순서 회귀 #3435](https://github.com/RefinedStone/akra-desktop/pull/3435) |
| 첨부 | 이미지 한 장을 합성 붙여넣기로 준비하고 늦은 예측 응답을 전달했다. 실제 Tab은 빈 초안에 제안을 삽입하지 않았고 이미지가 남았다. 화면의 제거 버튼을 클릭하면 사라졌다. |
| @파일 후보 | 제안이 보이는 입력에서 `@main`을 입력했다. 테스트 Gateway 요청은 대화의 작업 폴더와 `main`을 사용했다. Tab은 파일 후보 `src/main.ts`만 초안에 넣었고 전송하지 않았다. |
| 진행 중 추가 지시 | 진행 중인 턴에 글을 입력하고 Enter를 한 번 눌렀다. 같은 턴 ID로 `turn/steer`가 한 번 나갔다. 새 턴과 추가 예측은 없었다. |
| 예약 | 진행 중에 예약 버튼을 눌렀다. 턴이 완료되자 예약한 글로 `turn/start`가 한 번 나갔다. 원래 턴과 예약 턴 모두에서 예측 호출이 없었다. |
| 쓰기 잠금 | 테스트 Gateway가 다른 writer의 잠금을 반환한 스레드를 선택했다. 읽기 전용 배너가 보였고 입력이 비활성화됐다. 실제 Enter 뒤 전송과 예측 호출 수가 유지됐다. |

첨부 원본과 writer 응답은 합성 데이터다. 이 기록은 Windows 입력과 클라이언트의 동작을 검증한다. macOS 실행에서는 두벌식으로 표시된 상태에서 조합 이벤트를 관측하지 못했다. [macOS 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48554629805/job/149180424848)
