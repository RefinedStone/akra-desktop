# AI 대화 UX 통합 인수 (#2913, #2914)

기준: 2026-12-08 KST, `dev@e58bb9fe72e9ecc33b9e0f7ba91d4659a611589d` (#3291/#3292 병합 후). 이번 PR은 **별도 opt-in Responses API 경로의 모델 없는 통합 인수 및 관측 보강**이다. 실제 유료 모델을 호출하거나 사용자의 OS keyring/설정/계정을 변경하지 않는다.

## 구현과 확인 범위

| 범위 | 제품 계약과 근거 |
| --- | --- |
| #2913 제목 | 첫 의미 있는 직접 접수 입력의 표시용 임시 제목, Gateway에서 검증한 AI 후보, 수동/외부 이름 우선, 이름 재개 경합을 보호한다. 예약 발화에서는 외부 제목 생성을 호출하지 않는다. 공식 이름 저장은 사용자 검토·저장 시에만 수행한다. |
| #2914 다음 입력 | 직접 접수한 live 성공 턴 및 실제 관측한 단일 user item과 최종 응답 digest가 필요하다. Gateway는 Desktop과 동일한 최초 item 순서/ID별 교체 규칙으로 현재 final_answer를 결정하며 item/started도 반영한다. 같은 item의 phase 변경, 오래된 item 중복, 복수 사용자 item을 검증한다. 최대 256개 item을 넘어가거나 출처를 확정할 수 없으면 fail-closed한다. ack 이전의 일치하는 알림은 제한된 digest로 보존하지만 ack 이전 완료 및 ack 응답에만 존재하는 items로는 제안을 허용하지 않는다. Desktop에서 source item ID와 내용·60초 TTL·초안 revision·설정/첨부/예약 가드를 검사한다. Tab/명시 버튼은 초안 삽입만 한다. Enter/Shift+Tab은 수락하지 않는다. |
| 독립 보조 API | 고정 TLS 호스트, tool_choice=none, tools=[], store=false, 엄격한 bounded 결과, 별도 키, 전역 단일 슬롯·시간당 60회 provider 진입·프로세스 수명 dedup. 원격/미접수/변조/배치/oversize RPC는 호출하지 않는다. 보조 RPC는 녹화 제외. |
| 사용량 | 읽기 전용 `akra/auxiliary/usage` (local, params={})를 추가한다. Gateway 프로세스에서 kind별 요청, provider 진입, 종료, 상태별 개수, 보고된 토큰 합계와 그 표본 수, 종료된 provider 진입의 p50/p95 ms를 집계한다. prompt/응답/thread ID/키/개별 토큰 기록은 저장하지 않는다. |
| 실패 경계 | null 후보, invalidOutput, unavailable, timeout, incomplete, refused, providerError, rateLimited, cancelled를 구분한다. bounded 응답의 보고된 토큰은 후보가 거절되어도 집계한다. timeout·취소는 외부 요청/과금의 취소를 입증하지 않는다. 사용량을 보고하지 않은 경우 null, 보고된 0은 0을 유지한다. cached 입력 토큰은 total 입력에 포함되며 더하지 않는다. |
| 설정 UI | 지원 capability가 있을 때 사용자 명시 조회로만 집계를 읽는다. 이전 Gateway/오류/미지원은 0원으로 표시하지 않는다. 조회에 5초 제한을 적용하고 창 닫기·검색/재연결 취소 시 JSON-RPC pending 등록도 제거한다. 늦은 응답을 버리고 재조회할 수 있다. 생성 후보 수는 표시·수락·전송 수가 아니다. 생략/진입 전 대기/추론 중/실패 사유/종료 표본을 구분한다. |

## 재현 가능한 검증

- Rust: `cargo test --locked --lib auxiliary --target x86_64-pc-windows-msvc` (Windows 1.95.0). fake model 및 실제 Gateway WebSocket/녹화 경계를 사용한다.
- Desktop: `npx --no-install vitest run test/auxiliaryUsage.test.ts test/sessionInput.test.ts test/threadTitles.test.ts test/nextPrompt.test.ts`, `npm run check`, `npm run build`.
- 숨김 Electron: `node --experimental-strip-types --disable-warning=ExperimentalWarning --disable-warning=MODULE_TYPELESS_PACKAGE_JSON test/e2e/next-prompt.mjs` 및 `test/e2e/settings.mjs`. fake Gateway의 실제 초안 수락·Enter/Shift+Tab·입력 후 삭제·사용량 표시 및 미지원 설정의 회귀를 확인한다.
- 이전 #3291/#3292 필수 Dev Gate 성공: [#3291](https://github.com/RefinedStone/akra-desktop/actions/runs/47974905338), [#3292](https://github.com/RefinedStone/akra-desktop/actions/runs/47975826791). 이 기록은 해당 머지 전 HEAD의 증거이며 이번 새 변경의 CI 결과로 대체하지 않는다.

## 이번 실행 결과

- 최초 통합 검증: Rust auxiliary 14/14, Desktop 집중 시험 124/124 통과. 심층 리뷰 대응 최종 집중 시험: Rust auxiliary 21/21, Desktop 134/134 (jsonRpcClient 포함), TypeScript 검사·빌드 통과.
- Electron next-prompt/settings E2E 통과 (합성 Gateway, 숨김 창). 조회 timeout/late reply/unmount 후 재조회 및 생략·실패·진행 중 표시, 공유 서비스의 실제 두 WebSocket 세션 중복·busy·연결 종료 취소를 추가 검증했다. 전체 Electron E2E는 이번 PR 범위에서 미실행.
- `cargo fmt --all`, staged `git diff --check` 통과. 전체 로컬 planner `--run`은 기존 Windows GNU tar가 드라이브 문자를 원격 호스트로 처리하는 `ci-quality-cargo-deny.test.mjs`의 archive install 시험 실패에서 종료(변경하지 않은 시험). 전체 로컬 gate 통과로 기록하지 않는다. 새 PR의 Dev Gate는 별도 확인 대상이다.

## 인수 판정과 남은 범위

현재 보조 후보 및 초안 삽입은 opt-in 경로에서 검증 가능하다. 이번 범위는 **전체 제품 이슈 종료가 아니다.**

- #2913: 안정 protocol의 `thread/name/set`은 revision/CAS를 제공하지 않는다. 자동으로 공식 이름을 저장하지 않는다. 재시작·다중 창에서 공식 이름 출처와 영속 revision을 저장하는 강한 계약, 사용자가 요청한 명시적 재생성, native provider와의 중복 방지 검증은 아직 미완료다. 단순 창별 fallback/candidate를 영속 메타데이터로 간주하지 않는다.
- #2914: 아직 최신 직접 접수 턴의 user/final만 사용한다. 이전 목표·정정·근거 revision, native Codex sample/Claude adapter, 개인화 및 후보 평가가 후속이다. 실제 user item 또는 최종 답변 관측을 잃으면 fail-closed로 제안을 생략한다. 빠른 턴에서 제목과 제안이 경합하면 제안이 busy로 생략될 수 있다.
- 실제 모델 지원·요청 지연·한국어 품질·사용률·청구액, OS keyring 실제 운영, 다중 창/재시작 전체 인수, 물리 한글 IME는 이번 검증으로 입증하지 않는다. 실계정/유료 API 실행과 모델/예산 선택은 별도 운영 승인 사항이다.
- 집계는 Gateway 프로세스 수명 한정이며 재시작 시 초기화된다. 보고되지 않은 토큰과 취소·timeout의 실제 비용은 미확인이다. 청구 비용 또는 모든 provider 호출을 관측했다고 표시하지 않는다.
- #2913 및 #2914는 상기 완료 기준이 충족되기 전까지 열어 둔다.


## Codex 인증 경로의 후속 검증 (2026-12-08)

- Windows에서 `codex --version`은 **codex-cli 0.171.0**이었다. 실제 `codex app-server generate-ts --experimental`로 생성한 ThreadStartParams, TurnStartParams, ThreadStartResponse 및 ThreadSampleParams를 대조했다. 0.171.0 sample 요청에는 model override가 없다. 생성물을 임의 수정하거나 stable renderer protocol 전체를 experimental로 바꾸지 않는다.
- 실제 바이너리의 새 빈 CODEX_HOME에서 별도 전용 app-server를 실행했다. 모델 없는 initialize/config/read/account/read/thread/start/MCP inventory/thread/unsubscribe만 수행했다. 실험 협상, 버전/home 일치, 설정상 도구·hook·MCP 비활성화, :read-only/never/no network, 빈 runtime roots/environment/instruction sources, ephemeral/no history path를 확인했다.
- Rust 집중 시험: 26/26 통과, 별도로 실행한 ignored no-turn 실제 바이너리 시험 1/1 통과. 합성 JSONL provider로 제목/다음 입력 한 번의 독립 structured turn, 잘못된 버전·API-key 계정·위험 설정·환경·MCP 거절, 잘못된 턴/도구/승인 요청 거절 및 관측 토큰 보존을 검증했다.
- Desktop 집중 시험 134/134, TypeScript 검사·빌드, Electron next-prompt/settings E2E 통과. Codex 설정 표시와 별도 API 표시를 구분한다.
- 실행 예시 (Windows toolchain): `cargo test --locked --lib auxiliary --target x86_64-pc-windows-msvc`, `cargo test --locked --lib native_auxiliary_real_no_turn_empty_profile --target x86_64-pc-windows-msvc -- --ignored --nocapture`.

**범위:** 선택적 Codex 인증 기반 bounded adapter를 추가했다. 실제 로그인된 프로필로 모델을 호출하지 않았으며 사용자의 환경 변수/키/계정 설정은 변경하지 않았다. tool/hook의 실제 모델 턴에서의 완전한 실행 격리, 구독 사용량·모델 품질/지연, thread/sample의 원본 문맥 격리 및 공식 이름의 자동 영속 저장은 미검증/미구현 상태다. 두 이슈의 종료 조건은 그대로 유지한다.
