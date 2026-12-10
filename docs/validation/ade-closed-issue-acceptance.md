# ADE 하위 이슈 완료 기준 대조

2026-12-10에 [#2481](https://github.com/RefinedStone/akra-desktop/issues/2481)의 닫힌 하위 14건과 완료 기준 62개를 대조했다. 구현은 `dev@ac6cd9385fb41d21ed52b5bb4af305167558d14d`에서 확인했다. 아래 판정은 병합 기록과 관련 코드, 시험 범위, 기존 실행 결과에 근거한다. 이번 대조에서 새 빌드와 모델 턴은 0회였다.

| 이슈 | 병합 PR과 커밋 | 기준별 검증 근거 |
| --- | --- | --- |
| [#2681](https://github.com/RefinedStone/akra-desktop/issues/2681) | [#2682](https://github.com/RefinedStone/akra-desktop/pull/2682) `8820f7ffba549d301c50ef0ab19e95067f147ab1` | [커널 패널](../../desktop/test/e2e/kernel-panel.mjs), [연결 회귀](../../desktop/test/kernelConnection.test.ts), [검사 기록](https://github.com/RefinedStone/akra-desktop/actions/runs/45182780271) |
| [#2717](https://github.com/RefinedStone/akra-desktop/issues/2717) | [#2727](https://github.com/RefinedStone/akra-desktop/pull/2727) `f2f58aad510fcfc2390abfabd5dd6b71b4706e79` | [작성 회귀](../../desktop/test/taskAuthoring.test.ts), [작성 화면](../../desktop/test/e2e/task-authoring.mjs) |
| [#2718](https://github.com/RefinedStone/akra-desktop/issues/2718) | [#2726](https://github.com/RefinedStone/akra-desktop/pull/2726) `5762d2948064c1f82045230ced259cf0d441f48d` | [호스트 검증 기록](ade-task-host-verification.md), [검증 요청 회귀](../../desktop/test/taskVerificationActions.test.ts), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45671611343) |
| [#2719](https://github.com/RefinedStone/akra-desktop/issues/2719) | [#2736](https://github.com/RefinedStone/akra-desktop/pull/2736) `ab94bb94daaf9cc056ebb16155c9ab64a4f6aa88` | PR의 실제 SQLite·영수증 회귀, [이슈 조정 화면](../../desktop/test/e2e/issue-interventions.mjs) |
| [#2720](https://github.com/RefinedStone/akra-desktop/issues/2720) | [#2738](https://github.com/RefinedStone/akra-desktop/pull/2738) `9c9d17d2370209e42d1b62a09c6a376e9ad0ea41` | [결과 투영 회귀](../../src/composition/task_result/tests.rs), [결과 화면](../../desktop/test/e2e/task-results.mjs), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45659875707) |
| [#2721](https://github.com/RefinedStone/akra-desktop/issues/2721) | [#2728](https://github.com/RefinedStone/akra-desktop/pull/2728) `5f78ea014a5bd4199f2fb3e1ba44de00274d9262` | [면제 검증 기록](ade-task-criterion-waiver.md), [면제 화면](../../desktop/test/e2e/task-criterion-waiver.mjs), [확인 서비스 회귀](../../desktop/test/issueConfirmationService.test.ts) |
| [#2769](https://github.com/RefinedStone/akra-desktop/issues/2769) | [#2780](https://github.com/RefinedStone/akra-desktop/pull/2780) `255bb5c073aeb56119b58c1a124f9492494ce5dd` | [진단 회귀](../../desktop/test/diagnostics.test.ts), [진단 화면](../../desktop/test/e2e/diagnostics.mjs), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45787759000) |
| [#2770](https://github.com/RefinedStone/akra-desktop/issues/2770) | [#2778](https://github.com/RefinedStone/akra-desktop/pull/2778) `8722bf4a21b294b029619c655fe8968bf88e6a2c` | [재생 절차](kernel-scenario-replay.md), [고정 시나리오 회귀](../../src/composition/kernel_host/simulation/replay/tests.rs), [Rust Tests](https://github.com/RefinedStone/akra-desktop/actions/runs/45793907045) |
| [#2771](https://github.com/RefinedStone/akra-desktop/issues/2771) | [#2781](https://github.com/RefinedStone/akra-desktop/pull/2781) `21991b7d6a3f61eeb2a36649bedf7fb04d3b69b2` | [사용량 계약](../reference/task-usage.md), [영속 사용량 조회 회귀](../../src/composition/kernel_command_execution/tests/task_usage.rs), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45810180070) |
| [#2772](https://github.com/RefinedStone/akra-desktop/issues/2772) | [#2779](https://github.com/RefinedStone/akra-desktop/pull/2779) `bda3c2943df9a3c4e5cc298ec776bd5526a9d300` | [지원 기능 계약](../reference/runtime-capabilities.md), [Codex·fake 회귀](../../src/adapter/outbound/app_server/capabilities/tests.rs), [Rust Tests](https://github.com/RefinedStone/akra-desktop/actions/runs/45786883727/job/139795892146) |
| [#2774](https://github.com/RefinedStone/akra-desktop/issues/2774) | [#2788](https://github.com/RefinedStone/akra-desktop/pull/2788) `4c68b63e7edf015849cd8649c3fa512e202e771a` | [예약 회귀](../../desktop/test/nextTurnQueue.test.ts), [예약 화면](../../desktop/test/e2e/next-turn-queue.mjs), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45789841343) |
| [#2775](https://github.com/RefinedStone/akra-desktop/issues/2775) | [#2790](https://github.com/RefinedStone/akra-desktop/pull/2790) `51c0da3734d8f29e37a819dd079598c4b25b915c` | [worktree 준비·조회 계약](../reference/conversation-workspace.md), PR의 실제 Git·SQLite 회귀 13건, [현재 prerelease의 Rust Tests](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103903) |
| [#2776](https://github.com/RefinedStone/akra-desktop/issues/2776) | [#2791](https://github.com/RefinedStone/akra-desktop/pull/2791) `eacee7f4325b34339b2b268b19ea79b3a2fbd8e3` | [문맥 압축 계약](../plan/17-akra-desktop/roadmap/R6-context-compaction.md), [압축 회귀](../../desktop/test/threadCompaction.test.ts), [압축 화면](../../desktop/test/e2e/thread-compaction.mjs), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45792705054) |
| [#2777](https://github.com/RefinedStone/akra-desktop/issues/2777) | [#2792](https://github.com/RefinedStone/akra-desktop/pull/2792) `ea18110a9bd9719881ed7527cc5f103b8930608a` | [다음 턴 설정 회귀](../../desktop/test/nextTurnSettings.test.ts), [설정 화면](../../desktop/test/e2e/next-turn-settings.mjs), [Hosted CI](https://github.com/RefinedStone/akra-desktop/actions/runs/45808085140) |

## 완료 기준 62개

| 기준 | 판정 | 확인한 동작 또는 결과 |
| --- | --- | --- |
| #2681-1 활성 작업의 기준·보고·면제 | 충족 | 커널 패널에서 조회하고 상세를 펼친다. |
| #2681-2 작업자 Pass·오래된 결과·조회 불가·이전 조회 | 충족 | 작업자 보고의 출처를 표시한다. 재조회 중 이전 Pass 강조를 없앤다. |
| #2681-3 기준 없음과 범위 밖 | 충족 | 빈 기준, 페이지 밖, 자료 미제공을 구분한다. |
| #2681-4 재조회 병합·창/연결/저장소·늦은 응답 | 충족 | 연결 회귀와 화면 시험에서 조회 세대와 패널 닫기 경계를 확인했다. |
| #2681-5 기존 Gateway·planning 호환 | 충족 | 기존 읽기 응답과 planning 알림을 사용한다. 병렬 UI는 별도 조회를 유지한다. |
| #2681-6 타입·전체 단위·fake Gateway 화면 | 충족 | Windows Admin과 Desktop 단위 1,206건이 통과했다. 화면 명령은 30개 선정을 완료했다. |
| #2717-1 선택한 대화에서 초안·확정·같은 작업 조회 | 충족 | 작성 화면에서 명시적 확정 뒤 반환한 task ID로 연다. |
| #2717-2 미수정 필드와 revision 유지 | 충족 | 같은 snapshot의 필드와 revision을 사용한다. |
| #2717-3 진행 중·stale·중복·응답 유실·저장소 전환 | 충족 | 진행 중과 stale을 차단한다. 같은 멱등 키로 영수증을 찾고 저장소 전환 뒤에는 이전 응답을 무시한다. |
| #2717-4 criterion의 사용자 소유권과 revision | 충족 | 사용자 작성 경로에서 같은 criterion ID와 호스트 revision을 유지한다. |
| #2718-1 작업자 보고와 호스트 결과 | 충족 | 미실행, 실행 중, 실패, 오래된 결과, 조회 불가를 별도 상태로 표시한다. |
| #2718-2 완료 사건 뒤 authoritative 재조회 | 충족 | 연결 회귀가 늦은 응답과 재연결·저장소 변경에서 이전 성공의 재표시를 차단한다. |
| #2718-3 지원하는 recipe와 scope에서 실행 요청 | 충족 | 현재 lease·criterion·scope·revision으로 요청한다. 접수와 완료를 따로 표시한다. |
| #2718-4 `GitDiffCheckV1`의 검사 범위 | 충족 | 공백과 충돌 표식 검사로 표시한다. 빌드·기능 시험 결과는 별도다. |
| #2719-1 이슈 문자열 초안과 사용자 확정 | 충족 | 사용자가 채널·필수 여부·recipe를 고른다. |
| #2719-2 field hash·판·WorkOrder 결속 | 충족 | 값이 달라지면 이전 초안과 영수증의 재사용을 거절한다. |
| #2719-3 검증된 채택과 소유권 | 충족 | 현재 Human 시작 결정과 불변 좌표를 검증한다. Task와 채택 영수증을 같은 SQLite transaction에 쓴다. |
| #2719-4 응답 유실·재접수 | 충족 | 같은 영수증은 원래 task를 반환하고 사용자의 후속 수정을 보존한다. |
| #2719-5 기준 미확정과 실행 승인 구분 | 충족 | 기준 없는 시작에 별도 안내를 표시한다. native 확인은 확정 payload를 사용한다. |
| #2720-1 완료·취소 작업 재조회 | 충족 | 종료된 task도 ID로 다시 연다. |
| #2720-2 기존 authority에서 결과 투영 | 충족 | 완료 기준·증거·전달·PR 기록에 `task_result`를 사용한다. |
| #2720-3 제목·branch·보완 작업·복수 PR 경계 | 충족 | 명시된 task/WorkOrder 계보만 연결한다. 기록 부재·미확인·보완 PR을 구분한다. |
| #2720-4 완료·검증·머지·외부 이슈 | 충족 | 각 상태에 독립된 필드와 화면 표시가 있다. |
| #2721-1 면제 대상과 사유 결속 | 충족 | 현재 task·criterion·scope·revision·사유를 private 확인 요청에 넣는다. |
| #2721-2 정식 확인 경로 재사용 | 충족 | main·utility·Gateway 경계를 사용하고 proof의 renderer 전달을 차단한다. |
| #2721-3 취소·창/저장소·기준 변경·응답 유실 | 충족 | 취소와 scope 변경을 화면 시험에서 확인했다. 연결 및 서비스 회귀가 만료와 같은 요청 재확인을 다룬다. |
| #2721-4 면제 재조회와 승인 구분 | 충족 | 접수 뒤 커널을 다시 읽고 현재 기준의 면제만 투영한다. |
| #2769-1 정제·미리보기·저장 | 충족 | Electron 화면에서 검토한 바이트와 실제 파일이 일치했다. 대화상자 응답은 대역이었다. |
| #2769-2 민감값·비정상 입력 | 충족 | 허용 metadata만 남기고 입력량과 결과 개수를 제한한다. |
| #2769-3 오프라인·로그 없음·실패·취소 | 충족 | 진단 단위 회귀와 화면 시험에서 별도 결과를 확인했다. |
| #2769-4 planner·화면 결과 기록 | 충족 | PR은 Windows Git 시험 timeout과 Hosted CI·화면 성공 결과를 각각 적었다. |
| #2770-1 저장·읽기 뒤 같은 결과 | 충족 | 고정 파일 round-trip이 같은 기대 결과를 재현한다. |
| #2770-2 고정 입력과 실제 host | 충족 | replay는 seed/RNG 순서와 독립적이다. 기존 커널 루프와 불변식 검사를 쓴다. |
| #2770-3 잘못된 시나리오 거절 | 충족 | 버전, 상관 ID, 부족한 효과와 순서 오류를 거절한다. |
| #2770-4 명령과 결과 기록 | 충족 | PR의 `cargo test --locked --lib kernel_simulation`은 44건 통과를 기록했다. |
| #2771-1 작업 사용량과 실행별 근거 | 충족 | `task_usage`가 관측 하한, 좌표, 미관측 사유를 반환한다. |
| #2771-2 중복·역순·리셋·재시작·작업 격리 | 충족 | 누적값 중복을 제거한다. SQLite 집계와 기존 저장 연결을 사용한다. |
| #2771-3 기존 연결 부재 | 충족 | 연결 없는 위임은 저장소 범위의 누락으로 표시한다. 작업 합계에 넣지 않는다. |
| #2771-4 planner·계약 회귀 기록 | 충족 | 관측 9건과 계약 회귀를 기록했다. 이벤트 테스트 표본 수정 뒤 최종 Hosted CI가 성공했다. |
| #2772-1 여섯 기능과 적용 범위 | 충족 | 처음 도입한 여섯 기능의 상태·범위·사유를 manifest로 조회한다. |
| #2772-2 구현 계약과 실계정 지원 | 충족 | manifest는 어댑터의 선언을 반환한다. 서버나 계정 상태 확인은 별도다. |
| #2772-3 Codex·non-Codex 계약 회귀 | 충족 | Codex schema와 선언하지 않은 fake의 결과를 함께 확인했다. |
| #2772-4 실행 유지와 planner 기록 | 충족 | 조회는 실행기에 요청을 보내지 않는다. PR에 Windows Rust gate 통과를 기록했다. |
| #2774-1 예약 순서·steer 분리 | 충족 | 현재 턴 종료 뒤 예약을 순서대로 `turn/start`한다. |
| #2774-2 전환·중단·실패·재연결·창 종료 | 충족 | 이어서 보내려면 사용자가 재개한다. 창을 닫거나 새로 고치면 예약을 버린다. |
| #2774-3 중복·늦은 응답·결과 불명 | 충족 | 접수된 턴과 연결 세대를 대조하고 자동 재전송을 차단한다. |
| #2774-4 fake Gateway·UI·planner | 충족 | 대상 Windows 회귀와 화면 검증이 통과했다. Hosted CI Gate도 성공했다. |
| #2775-1 동시 재시도와 재시작 | 충족 | 같은 요청의 durable 예약과 SQLite 잠금으로 worktree 중복 생성을 막는다. |
| #2775-2 같은 requestId 재조회·보존 | 충족 | 마지막 준비 기록을 조회한다. 재시도는 실제 공간의 신원을 다시 확인한다. |
| #2775-3 dirty·활성·미확인·사용자 작업 보존 | 충족 | 실제 Git fixture가 변경과 후속 커밋의 보존을 확인했다. 준비 API의 범위는 생성·조회다. |
| #2775-4 기준 ref·경로·요청·외부 경로 | 충족 | 실제 Git이 동명 브랜치와 미소유 경로를 검사한다. Windows 시험은 junction 교체를 다룬다. |
| #2775-5 실제 Git·planner 결과 기록 | 충족 | PR에 Windows 대상 13건과 planner Rust gate 결과를 남겼다. 당시 Hosted 실패는 아래에 기록했다. |
| #2776-1 활성 턴·예약 전송과 충돌 차단 | 충족 | 세션 공통 입력 관문과 압축 controller가 동시 실행을 막는다. |
| #2776-2 접수·진행·결과 구분 | 충족 | 접수 뒤 완료 사건을 기다린다. 실패, 미지원, 결과 불명은 각각 표시한다. |
| #2776-3 연결 세대·스레드·늦은 응답·재전송 | 충족 | timeout이나 단절 뒤 다시 읽어서 확인한다. 같은 요청을 자동으로 보내지 않는다. |
| #2776-4 사용량 관측 시점과 원본 보존 한계 | 충족 | R6 계약에 사용량 알림 시점과 원본 기록의 엔진 소유 범위를 명시했다. |
| #2776-5 fake protocol·Electron·planner | 충족 | 대상 72건과 화면 spec이 통과했다. Hosted CI 성공과 로컬 Git timeout을 따로 기록했다. |
| #2777-1 모델 목록·지원 추론·미지원 | 충족 | 페이지를 다 읽고 서버가 선언한 수준을 표시한다. 미지원·오류를 구분한다. |
| #2777-2 다음 start와 steer 분리 | 충족 | 선택은 해당 host/thread의 다음 `turn/start`에 적용한다. |
| #2777-3 전환·재연결·늦은 목록 | 충족 | 세대와 대상이 다른 응답을 무시한다. |
| #2777-4 현재 적용값 미확인 | 충족 | 모델을 선택해도 서버 관측 전에는 현재 적용값을 바꾸지 않는다. |
| #2777-5 화면·planner 결과 기록 | 충족 | PR에 대상 검증과 전체 화면 실행의 timeout 및 재검증을 기록했다. 최종 Hosted CI가 통과했다. |

## 통합 인수와 남은 범위

- 위 62개는 각 하위 이슈의 구현과 그 이슈가 요구한 검증 범위에서 충족했다. 로컬 Windows의 Git fixture 제한 시간 초과 이력은 PR에 남겼다. 예전 #2790 Hosted CI는 extension state store 시험 1건에서 실패했다. `prerelease@bd998c869d0200224469e01901acf870408b0b66`의 Linux 로그에서 같은 시험과 Gateway 대화 작업공간 시험이 통과했다. [당시 실패](https://github.com/RefinedStone/akra-desktop/actions/runs/45794142839) · [현재 기준 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103903)
- A01의 기준·검증·면제·결과 투영은 같은 task ID를 사용한다. 기존 결합 시험은 실제 Git·SQLite에서 보류와 복구를 확인했고 같은 prerelease 로그에서도 통과했다. PR 공급자는 대역이었다. 실제 이슈에서 시작해 생긴 PR과 상태 댓글은 #2555가 추적한다. 같은 작업의 주의함·컨텍스트 연결은 #3412가 추적한다. [A01 결합 기록](a01-task-evidence-train.md) · [#2555](https://github.com/RefinedStone/akra-desktop/issues/2555) · [#3412](https://github.com/RefinedStone/akra-desktop/issues/3412)
- A06 입력 예약·모델 설정과 A08 압축은 공통 입력 관문을 사용한다. #2792의 결합 회귀가 압축 중 대기 설정을 보존하고 완료 뒤 다음 start에서 한 번 사용하는 것을 확인했다. 실제 계정의 모델·압축과 OS 대화상자 동작은 수동 검증표에서 추적한다. [합성 Gateway 검증](https://github.com/RefinedStone/akra-desktop/pull/2792) · [#2846](https://github.com/RefinedStone/akra-desktop/issues/2846)
