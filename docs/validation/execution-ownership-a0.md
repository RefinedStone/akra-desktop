# A0 결정 기록: 실행 책임은 모듈부터 분리한다

[#3798](https://github.com/RefinedStone/akra-desktop/issues/3798) · [상위 #3796](https://github.com/RefinedStone/akra-desktop/issues/3796) ·
기준 [dev 7a59d284b](https://github.com/RefinedStone/akra-desktop/tree/7a59d284b48f87be39944847a8d57748e3e8e5bc).
아래는 변경 전 단면이다. 이후 리팩터링으로 함수가 이동하면 기준 커밋에서 비교한다.
[Plan 18](../plan/18-akra-kernel-architecture.md)의 저장소별 Kernel을 유지한다. 프로젝트가 여러
저장소의 진행을 모아 보더라도 실행권을 복제하지 않는다. [계층 소유권](../ko/reference/architecture.md)과
실제 호출 순서는 구분한다.

## 변경 한 건이 지나가는 경계

**호출부/파일**은 표시한 계약의 인자나 결과를 바꾸면 점검할 직접 호출식 수와 해당 호출을 담은
제품 파일 수다. 분기별 호출은 따로 세고, 정의·시험·간접 소비자는 제외했다. 실행 횟수나 예상
수정 파일 전체가 아니다. 시험 열은 각 경계를 확인할 대상이며 이번 PR의 실행 결과와 구분한다.

| 변경 예시 · 호출부/파일 | 진입점 → 판단 주체 | 기록 주체와 효과 순서 | 투영과 현재 예외의 이유 | 대표 회귀 시험 |
| --- | --- | --- | --- | --- |
| 저장 명령 결과 변경 · **2/2** | [실행 중](../../src/composition/native_client_runtime.rs) `dispatch_client_command` → `dispatch_stored_command` 또는 [명령 전용](../../src/composition/kernel_command_execution.rs) `CommandOnlyKernel::command` → `run`. 저장소 잠금 소유자만 멱등 키·fingerprint를 확인하고 실행한다. | 기록 대상은 `CommandReceived` → 저장 포트 `execute_with_context` 한 번. live는 recorder에 모드·결정 등 후속 사건을 먼저 넘기고 op ID가 있으면 종료를 기록한다. offline은 log에 종료와 후속 사건을 이 순서로 함께 append한다. 거절은 `CommandRejected`, 실패는 failed 완료다. | live는 즉시 투영·관찰자 갱신, offline은 기록과 응답으로 복원한다. 지속 관찰이 필요한 명령은 offline에서 거부한다. 사람이 확인한 증명도 임의로 합성하지 않는다. 기록 순서를 맞춘다고 두 경로의 의미까지 바꾸지 않는다. | `a_stored_command_runs_on_the_kernel_that_holds_the_lock_and_records_its_end`, `command_only_execution_flushes_logs_replays_and_preserves_open_work` |
| PR 위임 만료·진행 API 변경 · **2/1** | [watcher](../../src/composition/pr_review.rs) `RoutedPrReview::review` → `drive_review` → [Gateway](../../src/adapter/inbound/gateway/delegation.rs) 만료/진행 → [production](../../src/composition/production.rs)에서 조율기 재생성. | [DelegationStorePort 구현](../../crates/outbound/src/adapter/outbound/db/sqlite_delegation_store.rs)이 위임 원장·시도·결과를 소유한다. 격리된 텍스트 리뷰의 만료/정지부터 처리하고 소문자 repo·PR 번호·head의 해시로 제출한다. 지정된 활성 작업만 모델 호출 대상으로 전진시킨다. | store 재조회 → `ReviewProgress`. Gateway 세션 없이도 이전 claim을 회수해야 한다. 취소 확인용 ReviewJournal은 위임 결과의 두 번째 작성자가 아니다. HTTP 조립에 되돌아가는 의존은 제거 후보이지 격리·예산을 뺄 근거가 아니다. | [review/tests](../../src/composition/pr_review/tests.rs)의 `pr_review_model_only_round_trip_uses_durable_route_and_budget`, `delegation_passed_deadline_expires_without_backend_io` |
| Goal 전송 상태 변경 · **3/1** | 호스트의 [GoalService::tick](../../crates/services/src/application/service/goals.rs) → [observe](../../crates/services/src/application/service/goals/advance.rs)·[assess](../../crates/domain/src/domain/goal/recovery.rs). 정지·계정·방·최근 요청을 대조한다. | GoalService가 [GoalStorePort](../../crates/outbound/src/adapter/outbound/db/goal_store.rs)를 통해 홈별 Book을 generation 조건부로 저장한다. 조율·계획·실행 각각 저장 후 전송한다. 조율 전송 실패는 열린 요청을 유지하고, 계획/실행 전송 오류는 `Uncertain`으로 저장한다. 모두 같은 요청부터 재조회한다. | `snapshot`은 일부 내부 필드를 제외한 로컬 UI용 `goals`와 선택적 `projects`를 보낸다. 목표문·체크포인트·일부 보고 원문이 포함될 수 있으며, 외부 공유본의 마스킹과는 별개다. [Desktop](../../desktop/src/renderer/session/desktopSession.ts)의 `goalControl`은 현재 배열만 반환한다. 조회는 실행이 아니다. [verify](../../crates/services/src/application/service/goals/verify.rs)의 `after_verification`은 실제로 S0 `next_action`을 호출하지만 재확인·종료 확인 분기는 따로 판단한다. | [Goal 시험](../../crates/services/src/application/service/goals/tests.rs)의 `plan40_three_steps_lost_submit_resume_repair_and_verify`, `plan40_late_completion_cannot_clear_stop_or_reauthorize_uncertain_work`, [가짜 Gateway E2E](../../desktop/test/e2e/chatgpt-goals.mjs) |
| Desktop 재접속 계약 변경 · **2/1** | [Electron main](../../desktop/src/main/index.ts) `ready` / `remoteOpen` → `attachGatewayConnection`. main이 창별 로컬 및 (창, host)별 원격 연결을 소유한다. | 영속 원장 없음. ready는 기존 창 자원·권한과 로컬/원격 연결을 정리하고, 원격 열기는 같은 키만 교체한다. [GatewayConnection](../../desktop/src/main/gatewayConnection.ts)이 소켓·재시도 타이머를 관리한다. | IPC로 상태·문자열만 전달한다. 의도적 close나 미등록 호스트는 재시도하지 않는다. 원격 또는 명시 endpoint는 이 창에서 데몬을 띄우지 않는다. 별도 Web Host의 명시적 localControl과 구별한다. | [gatewaySession](../../desktop/test/gatewaySession.test.ts): Gateway 재시작 뒤 재초기화, named host 격리, handshake 중 close 시 데몬 미기동 |

호출부 재현(저장소 루트, Git Bash):

```bash
git grep -nE '(\.execute_with_context\(|gateway::(advance_pr_review|expire_pr_reviews)\(|executor\.submit(_execution)?\(|attachGatewayConnection\(event\.sender)' \
  7a59d284b48f87be39944847a8d57748e3e8e5bc -- src/composition/{kernel_command_execution,native_client_runtime,pr_review}.rs \
  crates/services/src/application/service/goals.rs desktop/src/main/index.ts
```

이 검색은 고정 표본용이다. 이후에는 새 이름과 이동한 경로로 전체 제품 호출부도 역검색한다.
특히 [병렬 모드 복사](../../src/composition/native_client_runtime.rs)와
[대기 직후 dispatch](../../src/core/runtime/driver.rs) 사이의 변경은 위 표의 전송 횟수로 알 수 없다.
A2는 대기 중 값 변경 직후 첫 입력과 [호스트](../../src/composition/kernel_host.rs)의 깨움·공정성을
같은 시계·입력으로 비교한다.

## 경계를 올릴 조건

| 선택 | 얻는 것 | 치르는 비용과 결정 |
| --- | --- | --- |
| 같은 crate의 모듈 **(기본)** | 비공개 함수와 타입, 실제 I/O에만 Port를 두고 가짜 시계·포트로 단독 시험 | 루트 재빌드가 남고 import 방향은 가드가 보완한다. 정책을 공유하되 효과는 기존 한 경로에서만 실행한다. |
| workspace crate | 컴파일러가 의존 방향과 공개 API를 강제한다. [verification-native](../../crates/verification-native/Cargo.toml)는 native·verification을 소비하고 [issue-core](../../crates/issue-core/src/lib.rs)의 compile-fail은 외부에서 통과 증명을 만들거나 역직렬화하지 못하게 한다. | [루트](../../Cargo.toml)는 네 멤버를 모두 소비한다. manifest·공개 타입·전이 빌드·시험 소유권 비용이 든다. 실제 동작과 소비자, 단방향 의존, 변경 범위 축소 또는 측정된 비용 개선을 모두 증명해야 한다. DTO 이동만으로 승격하지 않는다. |
| 별도 프로세스 | 실패·권한·수명 격리가 필요한 경우 독립 운영 가능 | IPC 버전, 재연결, 중복 방지, 종료·배포 책임이 생긴다. 새 서비스·저장소·SDK는 이 결정의 범위 밖이다. |

## 바꾸기 전 정한 판정 방법

1. 같은 시나리오에서 전후의 호출부·파일·판단 소유자·실제 쓰기/전송 횟수와 사건 순서를 남긴다.
   경계마다 결정 주체 하나, 같은 시도에 중복 효과 0건, 확인되지 않은 요청 재전송 0건이 기준이다.
   먼저 부작용 없이 결과만 비교한다. 차이는 의도와 회귀를 구분하고 공개 DTO·CLI 종료 코드·저널·DB·
   승인과 멱등 계약이 달라지면 전환하지 않는다. 전환 시 기존 경로와 함께 쓰지 않고, 문제 시 해당
   경로만 원복한다. 구 호출자가 0임을 확인한 뒤에만 구 구현을 지운다.
2. [architecture_boundaries](../../tests/architecture_boundaries.rs)는 실제 Goal 서비스와 S0
   계약에 같은 경계를 적용한다. 그룹·별칭·상대 import 금지 사례와 허용 사례를 함께 실행한다.
   이는 Rust 전체 이름 해석이나 실행 순서 증명이 아니다. [저장소 시작](../../src/composition/repository_kernel.rs)의
   기존 순서 검사는 유지한다. 잠금 실패 시 복구·생성 0회, 복구 실패 시 생성 0회와 잠금 해제,
   성공 시 잠금 → 복구 → 런타임 생성 각 1회를 가짜 포트로 입증한 뒤에만 그만큼 줄인다.
3. A1에서 이전·현재 Cargo 대상과 모든 시험(이동·삭제·ignored·doctest·OS 계약 포함)을 대조한다.
   설명 없는 누락 0건, 불명확하면 full이다. 이관 전후 전이 소비자와 선택/제외 근거를 남긴다.
   local planner, PR Dev Gate, 최신 dev Post-Merge Gate, prerelease 전체 CI Gate 결과를 구분한다.
4. [#2911 표본](https://github.com/RefinedStone/akra-desktop/issues/2911#issuecomment-7628710060)은
   Linux root check 92초, lib 시험 빌드 171초, 선택 40건 실행 0.60초, Rust job 429초다.
   동일 편집·runner·OS·toolchain·lock·features·profile별 cold/warm과 증분을 비교하고
   빌드·링크·시험·캐시·대기·gate 시간을 분리한다. SHA·명령·run·표본 수·중앙값·범위를 기록한다.
   단일 표본으로 속도 개선을 주장하지 않는다. 줄 수·crate 개수·시험 생략은 성공 기준이 아니다.
