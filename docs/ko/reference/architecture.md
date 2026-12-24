# 런타임 아키텍처

[English](../../reference/architecture.md)

이 문서는 현재 런타임의 권한과 경계를 설명합니다. 아래의 세부 설계에 남아 있는 전체 화면 TUI
설명은 R6 이전의 이력입니다. 현재 실행할 수 있는 화면은 Desktop입니다.

아래 화살표는 **컴파일 시점의 소스 의존성**입니다. `A -> B`는 A가 B 소유 계약을 import한다는
뜻이며 command의 실행 순서를 뜻하지 않습니다.

```text
adapter/inbound/{cli,gateway,admin_api,telegram_bot} -> kernel_protocol, application inbound port + domain/core 계약
kernel_protocol -> core + application port + domain
application services -> inbound ports + outbound ports + domain
adapter/outbound -> application ports + domain
kernel -> core + application + kernel_protocol + domain
adapter/inbound/gateway -> kernel (`src/kernel/mod.rs` 가 다시 내보내는 이름만)
composition -> kernel + kernel_protocol + core + application + adapter/outbound
```

클라이언트의 **런타임 실행 흐름**은 다음과 같습니다.

```text
Desktop / CLI 요청 -> Gateway 또는 로컬 command port
  -> 저장소 커널 -> core reducer / application control plane
  -> 필요한 effect와 outbound adapter -> 내부 완료 메일박스
  -> 권한을 가진 reducer -> 상태 스냅샷, 이벤트 기록 또는 명령 결과
```

구체 서비스는 composition에서만 조립합니다. 저장 명령은 기존 로컬 실행 경로에서도 같은 저장소
잠금을 사용합니다. 조회와 도움말은 Gateway를 띄우지 않습니다. 화면의 포커스와 렌더링은
클라이언트 책임입니다. [이전 후 유지하는 경계](../../validation/tui-r7-retired-paths.md)를 참고하세요.

구조 변경 전 호출부·기록 주체·회귀 시험과 crate 승격 기준은
[A0 실행 책임 결정 기록](../../validation/execution-ownership-a0.md)에서 비교합니다.

## 계층 소유권

| 계층 | 소유 | 소유하면 안 되는 것 |
| --- | --- | --- |
| `adapter/inbound` | 입력 mapping, rendering, local focus/editor/selection state | domain 정책, durable task truth, dispatch 정책 |
| `core` | framework와 독립된 client runtime: command/event/effect/completion 흐름, process-local client state, projection, snapshot | business/domain 권한, TUI/HTTP/Telegram type, application service, 구체 DB/Git/filesystem adapter |
| `kernel_protocol` | `akra/kernel/*` wire type과 core type 변환. Inbound adapter와 composition이 같이 사용 | transport, application service, composition, adapter |
| `application/service` (package `akra-services`) | inbound use case 구현, orchestration, ordering gate, transaction, control-plane handle | widget, terminal event, transport DTO |
| `application/port/inbound` | adapter-facing use-case interface와 request/response 계약 | service 구현, transport별 mapping |
| `application/port/outbound` | application service가 요구하는 integration capability | service 구현, 구체 integration 상세 |
| `domain` | 순수 invariant, validation, decision, state transition | async runtime, IO, logging, UI, DB, filesystem, Git 호출 |
| `adapter/outbound` (package `akra-outbound`) | app-server, DB, filesystem, Git, GitHub, Telegram integration | business policy |
| `kernel` | 실행 중인 저장소 커널: 호스트 스레드, 런타임, effect 실행, 사건 기록, 관찰자, 호스트 주기에 붙은 기능 | 객체 조립, adapter, transport, composition |
| `composition` | dependency 생성과 concrete wiring | domain decision |

Mapping은 adapter와 `kernel_protocol`에 둡니다. Composition에서 inbound adapter를 부르는 파일은 Gateway
process를 조립하는 둘(`production.rs`, `production/gateway_startup.rs`)뿐이며 architecture test가 세 번째 파일을
거절합니다. Policy는 domain 또는 application service에 둡니다. Inbound adapter는 inbound
port capability만 보유하고 composition이 그 trait 뒤에 service/use-case 구현을 주입합니다. 여러
adapter가 공유하는 stream 계약은 service 구현 안이 아니라 application 경계에 두고, concrete
integration capability는 outbound port로 유지합니다. CLI와 Telegram은 전체 service graph 대신
좁은 `PlanningControlPort`, `PlanningWorkspaceMaintenancePort`, `PlanningTaskToolPort`,
`ParallelModeControlPort`, `ReviewCenterQueryPort` 계약을 사용합니다. Admin은
`PlanningAdminPort`, `ParallelModeAdminPort`, `AdminDebugPort`, `ParallelAgentProfilePort`,
`AppServerPromptLogQueryPort`만 보유하며 Axum state에는 concrete application service나 outbound
repository capability가 없습니다. Review center, parallel agent profile, app-server prompt-log
값은 domain 계약이며 repository port는 이를 저장하지만 소유하지 않습니다. 화면 없는 런타임은 타입이 정해진 core 입력을 사용합니다. 공용 planning 조회 계약은
`PlanningProjectionPort`가 소유하며 구현은 application 계층에 남습니다.

Driving adapter가 application use case에 진입하는 지점에는 inbound port가 필요합니다. 반대로 내부
단일 목적 helper는 이름이 service라는 이유만으로 구현과 같은 모양의 interface를 추가하지 않습니다.
Application facade 하나가 adapter-facing의 좁은 inbound port 여러 개를 구현할 수 있습니다. Host
effect는 service 안에 숨기지 않습니다. `ParallelModeRuntimePort`는 pool lock, environment와 process
identity, 보호된 Git 실행, path identity, 안전한 normalization staging과 atomic move, pool-local
runtime mirror를 담당하는 outbound 경계입니다. Application service에는 실행 순서와 recovery 정책을
남기고 Git outbound adapter가 command, syscall, filesystem object 검증을 소유합니다.

Architecture suite는 production application source 전체에서 이 분리를 강제합니다. Filesystem,
process, environment, trusted executable, Git helper 직접 참조뿐 아니라 `Path::exists()`와
`Path::symlink_metadata()` 직접 호출도 boundary guard를 실패시킵니다. Guard 대상 root는 Rust source의
90% 이상이어야 하므로, 검사되지 않는 새 계층을 추가해도 suite가 실패합니다.

프로세스 수명의 parallel control-plane handle과 completion channel은 `ParallelModeAdminPort`
구현이 소유합니다. Browser request는 transport action을 typed admin command로 mapping하고,
enable/dispatch/refresh/disable 정책과 effect completion drain은 application service가 담당합니다.

설정은 두 번째 TUI/domain 권한이 아니라 composition 시점의 secret-free snapshot입니다.
`configuration::ConfigurationService`가 built-in, 전역 TOML, 호환 repository Git 값, worktree TOML,
환경변수, process-only command override를 leaf별로 검증·병합합니다. Composition은 runtime을 만들기 전에
이 resolved snapshot을 설치하고 TUI, GitHub, parallel, diagnostics, Admin, app-server, subprocess
adapter에 주입합니다. 파일 읽기와 변경은 configuration 경계에 두며, adapter가 환경변수 또는 repository
config를 따로 읽어 resolved setting을 다시 정의하지 않습니다. 명시적으로 지정한 workspace는 project TOML과
legacy Git 계층만 대상에 맞춰 다시 결합하고, 전역·환경변수·명령행 snapshot은 원래 값을 보존합니다. Thread별 conversation option은 durable
outbound capability이며 app-server adapter가 제출 option을 기록하고 다른 thread 상태를 바꾸지 않으며
복원합니다. Interactive preference 저장은 Core의 command/effect/completion을 지나며 single-writer
coordinator가 빠른 model/effort 선택도 요청 순서대로 보존하고 전역·thread store 실패를 따로 알립니다.

## Core runtime

`src/core`는 business hexagon 바깥의 inbound client 경계에 놓인 framework 독립 **Client Runtime**입니다.
Native client의 장기 수명 상태 coordinator이며 별도의 business layer도 아니고 application/domain
layer를 대체하지도 않습니다. CLI, Admin, Telegram은 inbound port를 통해 같은 application use
case에 진입하면서도 저장소 런타임을 직접 운영하지 않습니다.

- `AppCommand` 또는 `CoreInput`: 사용자·lifecycle·tick·completion intent
- `Effect`: core 바깥에서 실행할 작업
- `Completion`: 같은 input queue로 돌아오는 effect 결과
- `AppEvent`: 외부에 유용한 전이
- `AppSnapshot`/projection: adapter가 읽는 view model

Composition에서만 화면 없는 `NativeClientRuntime`, bounded mailbox, `CoreEffectRunner`, `CoreRuntime`
driver와 application 소유 parallel control-plane handle을 조립합니다. 저장소 호스트는 타입이 정해진
`NativeClientEvent`를 보내고 상태 스냅샷을 읽습니다. Core와 parallel worker의 성공·실패·panic은
내부 메일박스로 해당 reducer에 돌아오며, 외부 클라이언트는 driver나 handle을 직접 호출하지 않습니다.

`NativeClientRuntime::run_host_cycle(now, wait, max_inputs)`가 runtime host입니다. 한 cycle은
blocking mailbox에서 Core input을 최대 `wait`만큼 기다리고, 대기 중인 input을 처리한 뒤
`CoreInput::Tick`과 parallel tick을 넣습니다. Kernel host는 다음 시계 마감
(`NativeClientRuntime::next_deadline`: GitHub review poll과 parallel control-plane tick 일)까지 기다리고,
기다린 뒤에 시계를 읽습니다. 마감이 없으면 input이 올 때까지 잡니다 (30초 안전망이 그 잠의 상한입니다). 시계, post-turn
평가 시작(`EvaluateCompletedTurn`), route 결정, auto-follow 제출(`SubmitAutoFollowTurn`)은 inbound
adapter가 아니라 host가 소유합니다. Architecture test가 이 host 전용 input을 `src/adapter/inbound`에서
막고, headless test가 host cycle만으로 turn 종료, 평가, follow-up turn을 실행합니다.

Core는 conversation turn 상태를 thread별로 둡니다. Conversation이나 새 draft를 열면 보는 thread만
바뀝니다. 실행 중 turn, auto-follow, post-turn 평가, stop, steer가 남은 session은 background 목록으로
가고, 보는 자리에는 auto-follow 설정과 turn option만 이어받은 새 session이 들어갑니다. Input은
correlation으로 주인 session을 찾습니다. Background session은 turn, 평가, follow-up turn을 끝까지
처리하고, 그 thread를 다시 열면 보는 자리로 돌아옵니다. Conversation turn은 모든 thread를 통틀어
한 번에 하나만 실행합니다. Auto-follow 정책 변경은 모든 session에 적용되고, stop 요청은 모든
provider session을 멈춥니다. 보지 않는 thread의 stream projection, 평가 시작·완료, auto-follow 결과,
steer 결과, approval decision 결과, worker panel 기록은 client에 보내지 않습니다. 공유
planning-runtime projection은 계속 갱신합니다. Approval review persistence는 하나의 공유 직렬 queue로
남습니다. Session rename 때문에 미뤄진 load도 떠난 session을 유지하며, stop settlement를 기다리는
session만 보는 자리에 남아 이전처럼 취소됩니다. TUI는 turn 실행 중에도 다른 session이나 새 draft를
열 수 있습니다. Core는 보는 thread를 포함해 일이 남은 모든 thread의 요약(실행 중, 진행 중 turn id,
기다리는 approval 요청, auto-follow)을 `ThreadActivityChanged`로 알리고, session 목록은 그 thread에
표시를 붙입니다. Approval 결정은 approval id로, steer는 thread id로 그 thread를 찾으므로 client는 보지
않는 thread에도 명령할 수 있습니다. 결정하지 않은 approval은 이전처럼 기한이 지나 거절됩니다.
`SubmitThreadPrompt`는 thread id로 prompt를 보냅니다. Core가 `PrepareManualPrompt`처럼 준비한 뒤 그
thread의 session에 turn을 제출하며, 보지 않는 thread이면 background에서 실행합니다. 준비가 planning
task를 쓰므로 Core는 모르는 thread와 일하는 중인 thread를 준비 전에 거절합니다. 병렬 모드가 켜져 있거나
host가 병렬 모드 값을 아직 알리지 않았어도 거절합니다. Runtime host는 core 입력을 넣기 전마다 병렬
제어부 값을 확인하고, 바뀌었으면 host 전용 `SetParallelModeEnabled`로 Core에 알립니다. 준비가 끝나면 Core는
병렬 모드를 다시 봅니다. 그 사이 병렬 모드가 켜졌거나 다른 turn이 자리를 잡았으면 turn을 시작하지 않고,
client가 prompt를 다시 보내지 않도록 큐에 남은 planning task id를 알립니다. 다른 turn이나 끝나지 않은 정지
때문에 제출이 거절되면 Core는 준비된 prompt를 메모리에 둡니다. 모든 session이 쉬고 준비가 없으면 host의
턴 뒤 reconcile이 `ResubmitQueuedThreadPrompt`를 고릅니다. 그래서 자동 후속이 먼저 이어 갑니다. Core는
prompt를 한 번 다시 내고 `submitted`를 알립니다 (다시 거절되면 `queued`). 병렬 모드가 켜졌으면 slot이
작업을 맡으므로 내지 않습니다. planning 투영이 작업을 완료나 취소로 보여도 내지 않습니다. 남긴 prompt는
남은 일로 셉니다. Core는 판단 사건(`KernelEvent`)을 client 이벤트와 따로 buffer에 쌓습니다. 남김과 그 끝남,
받아들인 모든 turn 제출(`SubmitTurn` 효과에서 얻고 자동 후속 포함), turn 시작과 끝(thread 요약 두 개의 차이라서
보지 않는 thread도 셉니다), 턴 뒤 경로, 준비 전에 거절한 thread 지정 prompt의 이유입니다. `NativeClientRuntime`이
dispatch마다 buffer를 비웁니다. `build_kernel_for_workspace`가 만든 저장소 커널은 그 사건을 기록 thread로 자기
작업 공간의 planning SQLite `kernel_events` 표에 씁니다. 저장소 잠금을 잡은 뒤 그 기록을 읽고, 끝나지
않은 남김을 host 전용 `RestoreQueuedThreadPrompts`로 되돌립니다. 그래서 다시 시작한 커널도 쉴 때 한 번 다시
냅니다. 복구는 남김 종류만 읽습니다. 쓸 때마다 남김 종류가 아닌 사건은 최근 10,000개만 남기고, 남김 종류는
복구를 위해 남깁니다. 커널 조회 `history`는 커널 host thread에서 cursor로 기록을 나누어 읽습니다. 저장소 커널은
자기 기록을 쓰는 유일한 쪽이므로 저장된 최대값 다음부터 sequence를 직접 정하고, 같은 sequence로 각 기록을 커널
이벤트 `recorded`로 바로 보냅니다. `resync`를 받은 client는 마지막으로 본 sequence 뒤를 `history`로 읽습니다.
`turn_ended` 기록은 그 dispatch 입력이 알린 끝 결과를 담습니다. 표는 처음 쓸 때 만들고 schema version은 바꾸지 않으므로 이전 binary도 저장소를 엽니다. TUI 런타임은
판단 사건을 버립니다. Thread를 다시 열면 live
runtime 상태가 보이고 transcript는 provider에서 다시 읽습니다.

`CoreRuntime`, effect executor, input mailbox는 library SDK가 아닌 crate-private 구현 세부사항입니다.
Composition만 이들을 조립할 수 있습니다. Production `NativeClientRuntime` callable surface는 event
dispatch, host cycle, owned read-only snapshot/projection으로 닫혀 있습니다. Raw runtime,
runner, sender, service, mutable state reference, borrowed projection은 노출하지 않습니다. Rust-aware
architecture test는 visibility와 정확한 facade method 목록을 함께 고정하며, raw type을 다시
공개하거나 mutable facade capability를 추가한 mutation fixture가 `cargo test`에서 실패함을
검증합니다.

모든 `CoreEffect` variant는 exhaustive dispatch arm 하나와 구조적으로 대응합니다. Typed local
invalidation 두 개를 제외한 arm은 audited completion worker 하나, 즉시 `EffectCompleted`, 또는
별도 검증된 turn-terminal worker 중 하나를 반드시 사용합니다. Architecture test는 enum, match arm,
launcher, runtime trait 위임을 Rust AST로 검사하므로 completion 없는 새 arm, wildcard, 조건부
launcher, TUI 직접 worker 추가는 `cargo test`에서 실패합니다.

Application 소유 parallel control plane의 7개 effect에도 같은 totality 규칙을 적용합니다. 모든
effect는 shared panic-total completion sink 또는 검증된 동기 settlement 경로 중 하나로 exhaustive
dispatch되어야 합니다. Wildcard·guarded arm, 분리된 worker, completion sink 우회는 architecture
test에서 실패합니다.

Mutable client-runtime state는 `CoreRuntime`만 구동합니다. Adapter는 `CoreController`, `AppState`,
`TurnStreamState`를 직접 생성하거나 변경하면 안 됩니다. Effect executor는 작업을 수행하고
completion을 반환할 수 있지만 runtime state의 소유자도 writer도 아닙니다.

`CoreController`는 feature lease를 직접 쌓아두는 구조가 아니라 exhaustive root router입니다.
Private state는 `AppState`, startup, session, conversation/turn, read-model load, planning, GitHub
review, 순서 보존 conversation-preference persistence의 8개 typed slice로 고정됩니다. Generation, active correlation, cancellation flag,
exact-completion 검증은 각 feature reducer가 private하게 소유하고, root는 cross-feature 순서와
승인된 결과의 `AppState` projection만 조정합니다. Rust-aware guard는 controller raw field,
외부로 노출된 reducer authority, 금지 의존성, conversation stream authority의 silent wildcard를
거부합니다.
`AppState`는 controller의 private child module 안에 물리적으로 중첩됩니다. 따라서 projection
writer를 이름으로 참조할 수 있는 곳은 root controller뿐이며, feature reducer는 typed local
reduction을 반환하고 snapshot store를 import할 수 없습니다. AST guard는 sibling state module,
더 넓은 state/writer visibility, 노출된 snapshot storage field를 거부합니다.

이는 ClientEvent 흐름에 하나의 직렬화된 reducer 진입점을 둡니다. 내부
`AppCommand` / `CoreInput` 이름과 동기 UI 입력을 유지하는 것은 별도의 semantic writer를 만들지
않습니다. Adapter의 bounded `BackgroundMessage` lane은 production에서 presentation 전용이며
operator alert만 전달합니다. Startup, session, conversation, turn, planning, parallel semantic
결과를 이 lane에 추가하면 Rust-aware architecture guard가 실패합니다. 같은 guard는 모든
`NativeClientEvent` variant를 guard 없는 exhaustive dispatch arm 하나와 대조하므로 새 event가
routing되지 않거나 wildcard 경로로 조용히 빠질 수 없습니다.

시작, session load, conversation 선택, turn 제출, stream reduction, 완료, post-turn 평가가 이 흐름을
사용합니다. Parallel mutation은 application 소유이지만 같은 client-runtime facade로 진입하며
`ParallelModeControlPlaneHandle`은 composition만 보관합니다. Core는 projection을 복사할 수 있지만
두 번째 parallel runtime을 소유하면 안 됩니다.

`AppState`는 전체 read model을 하나의 `Arc<AppSnapshot>` copy-on-write 권위로 보관합니다.
`CoreDispatchOutcome`과 generic `SnapshotChanged` event는 해당 전이의 정확히 같은 snapshot
allocation을 공유합니다. 따라서 unchanged, stale, admission-only, turn-stream input은 load된 전체
conversation/session catalog가 아니라 `Arc`만 복제합니다. 상태 변경이 허용되면
`Arc::make_mut`로 새 revision을 만들기 때문에 이전 outcome을 보관한 caller는 그 시점의 상태를
그대로 관찰합니다. 전체 owned read가 필요한 흐름에는 명시적 `snapshot()` pull을 유지합니다.
Snapshot pointer identity와 `AppState` revision은 dispatch identity가 아닙니다. Controller 내부
상태나 turn stream만 바뀐 전이는 같은 `AppSnapshot`을 공유하면서도 순서가 있는 event를 낼 수
있으므로 adapter는 모든 outcome event를 계속 순서대로 적용해야 합니다.

Post-turn 평가는 planning-worker panel을 바꾸기 전에 Core로 진입합니다. Command는 explicit
완료·확정된 최신 terminal이고 active turn, 이미 적용된 평가, 같은 in-flight 평가가 없을 때만
허용됩니다. 오래되거나 잘못되거나 중복된 start는 event/effect를 내지 않으며 completion은 주인
thread session의 정확한 in-flight thread/turn lease와 일치해야 합니다. Conversation을 떠나도 lease는
background session에 남고, 같은 session의 새 turn만 이전 lease를 정리합니다. Core는 마지막 exact accepted
`PlanningWorkerPanelState`를 history seed로 보관하고 conversation lifecycle이 무효화되거나
교체되면 기본값으로 초기화합니다. Adapter request의 동명 field는 contract 호환을 위한 중립
placeholder일 뿐 history authority가 아닙니다. Core는 admission 뒤 자체 seed를 복제해 settlement
pause면 전체 상태를 보존하고, 아니면 protected planning file 변경 시 `RepairRunning`, 빈 queue와
stop policy면 전체 상태 보존, 나머지는 `RefreshRunning`을 선택합니다. Core는 effect request를
이 accepted 상태로 덮어쓰고 비동기 effect보다 먼저 같은 상태를
`PostTurnEvaluationStarted`로 내보냅니다. Active correlation, nested execution identity, turn
authority 검증을 모두 통과한 completion만 다음 history seed를 교체할 수 있으며 stale,
duplicate, identity-mismatched, lifecycle-pruned completion은 seed를 바꾸지 못합니다. TUI는
started/completed projection을 단순 대입할 뿐 display copy를 다음 평가의 seed로 쓰거나 raw
application/planning handle을 보관하거나 planning workspace/runtime use case를 직접 호출하지
않습니다.

Native TUI의 prompt-log privacy maintenance도 이 effect 경로가 소유합니다. Production composition은
typed maintenance port를 `StartupService`에 주입하지만 app을 build하는 동안 SQLite purge/clear를
실행하지 않습니다. 같은 startup outbound 계약이 현재 directory, 고정된 Codex executable, 선택적
trust warning, Git workspace projection을 제공하며, `StartupService`는
process/filesystem/environment/Git 실행 helper를 import하지 않고 정규화된 값만 조합합니다.
Startup command는 단조 증가 generation과 요청된 정확한 workspace를 캡처하고, 기존 Core startup
worker가 같은 workspace에서 maintenance를 먼저 실행한 뒤 startup check를 순서대로 실행합니다.
Capture가 켜져 있으면 retention purge, 꺼져 있으면 전체 clear를 선택합니다.
Maintenance error 또는 panic은 원문을 포함하지 않는 고정된 non-fatal startup warning이 됩니다.
Startup provider panic은 같은 correlation을 가진 redacted failure completion 하나로 돌아옵니다.
민감한 Core worker 범위는 process 전체에 한 번 설치되는 delegating panic hook을 공유합니다.
표시된 worker panic은 고정된 redacted 관측만 남기고, 일반 panic은 기존 hook으로 계속 전달합니다.
Core는 활성 generation/workspace 쌍만 받아들이므로 stale A→B→A 결과와 duplicate completion이 최신
요청을 완료할 수 없습니다. Maintenance나 startup probe가 막혀 있어도 app construction,
`prepare_runtime`, 첫 draw는 계속 가능합니다. CLI, Admin, Telegram 등 TUI 밖 composition의 기존
동기 maintenance semantics는 그대로 유지합니다.

Turn submission admission은 core가 소유하는 single-flight 권한입니다. TUI는 prompt intent 단계에서
editor를 지우거나 transcript history를 추가하지 않고, core가 accepted admission을 반환한 뒤에만
로컬 projection을 확정합니다. 활성 submission이 있으면 core는 명시적 rejection event를 내보내고
worker effect를 만들지 않으므로 adapter와 core가 가짜 `starting turn` 상태로 갈라지지 않습니다.

Runtime stop admission도 core가 소유합니다. `:stop`은 TUI에서 auto-follow와 parallel automation을
즉시 중지한 뒤 correlation 없는 command를 보냅니다. Core가 단조 증가 stop generation을 발급하고,
활성 turn submission이 있으면 그 identity에 귀속하며, 요청 하나만 승인하고 stale 또는 중복
completion을 버립니다. Composition은 기존 `request_stop_all_sessions` 신호를 직렬로 broadcast합니다.
`TurnStarted` 전에 성공한 요청은 정확히 correlation된 첫 start 뒤 한 번만 재동기화합니다. Provider
호출 오류는 admission을 다시 열지만 fail-closed interrupt stream notice는 정확한 retry, terminal,
conversation 전이 전까지 gate를 열지 않습니다. Outbound 신호는 의도적으로 global이므로 Core
correlation은 admission과 lifecycle을 제어하지만 `:stop`을 받는 runtime session 범위를 좁히지는
않습니다.
Provider 실행은 command dispatch 밖에서 수행합니다. 진행 중인 attempt를 turn 또는 conversation
전이가 무효화하면 Core는 worker permit을 무효화하되 정확한 completion까지 stop lease를 유지합니다.
그 settlement 전에는 새 turn admission을 거부하고 새 conversation load를 지연하여, 늦은 global
broadcast가 stop 요청 뒤 승인된 새 작업을 중단하지 못하게 합니다. Provider panic도 같은 correlation의
실패 completion으로 환원되어 lease를 영구 점유하지 않습니다.

Manual prompt preparation도 같은 admission 규칙을 사용합니다. TUI는 correlation 없는 intent를
보내고 core가 승인한 뒤에만 editor, delivery, parallel-mode 문맥을 결합합니다. Core가 correlation을
발급하고 preparation 하나만 허용하며 stale 또는 중복 completion을 버립니다. TUI는 승인된
workspace와 변경되지 않은 draft를 확인한 뒤 prepared result를 적용합니다.
취소는 background worker permit을 무효화하지만 physical single-flight lease는 정확한 settlement까지
유지합니다. Preparation은 blocking read 뒤와 bootstrap stage, promote, task-intake commit 직전에
permit을 다시 확인하므로 무효화된 A→B→A 요청이 새 mutation과 겹치지 않습니다. Worker panic은
정확히 correlation된 rejected completion으로 환원됩니다.

활성 turn steer도 같은 권한 경계를 사용합니다. Core는 정확히 일치하는 활성
submission/thread/turn identity만 승인하고, 해당 submission에 귀속된 correlation을 발급해 provider
worker 하나만 시작하며 stale completion을 버립니다. TUI에는 confirmation modal과 성공 시 변경되지
않은 draft만 지우기 위한 editor revision만 남습니다. 이미 승인된 steer는 turn terminal event만으로
무효화하지 않지만 conversation identity가 바뀌면 무효화합니다.

Approval decision도 core 소유 single-flight 권한입니다. Core는 활성 turn의 현재 pending approval과
일치하는 decision만 승인하고 submitting/submitted 상태를 소유하며 중복 provider 제출을 막습니다.
Composition은 provider 호출을 실행하고 correlation이 유지된 completion을 반환합니다. TUI는 approval
modal projection과 재시도 상태 문구만 소유합니다.

Approval review stream update는 Core 소유 직렬 effect queue를 통해 영속화합니다. 각 write는 정확한
turn, workspace, thread, review와 correlation되며, composition이 기존 idempotent Review Center write를
TUI thread 밖에서 실행합니다. 지연된 실패는 해당 conversation identity가 여전히 현재일 때만
표시되므로 이전 write의 오류가 새 conversation에 추가되지 않습니다.

GitHub review setup과 polling도 core-correlated 작업입니다. TUI bootstrap은 환경 값과 process
설정을 `Pending`으로 파싱하고, 그 결과인 `GithubReviewPollingSettings`를 composition에 넘깁니다.
TUI는 Git, credential, process, network discovery를 실행하지 않고 setup도 시작하지 않습니다.
Runtime host(`NativeClientRuntime`)가 startup check 성공 뒤 workspace마다 한 번
`SetupGithubReviewPolling`을 보냅니다. Workspace는 client가 마지막으로 알린 planning workspace이고,
알린 값이 없으면 startup workspace입니다. Core는 단조 증가 setup generation, 정확한
workspace correlation, 동일 요청 coalescing, target 승인, 성공한 poll cursor, stale/duplicate
completion 규칙을 소유합니다. 새 workspace setup은 A→B→A race를 포함해 이전 service, target,
cursor, 진행 중 poll을 모두 무효화합니다. Composition은 TUI thread 밖에서 branch discovery와
service 구성을 실행하고 정확히 승인된 setup correlation 하나의 service만 보관하므로 다른
generation의 service로 poll할 수 없습니다. Poll 시각은 Core가 host `CoreInput::Tick`으로
정합니다. TUI에는 `Pending` / `Discovering` / `Active` / `Disabled` / `SetupError` 표현만
남습니다.

Parallel peek load는 core-correlated read입니다. Core가 요청 thread에 단조 증가 generation을
부여하고 최신 요청으로 이전 요청을 대체하며, 일치하지 않거나 중복된 completion은 TUI에 도달하기
전에 버립니다. TUI는 agent 선택과 loading/status/scroll 표현을 소유하고 다른 shell overlay가
대체하면 preview를 지웁니다. Peek 결과는 interactive conversation을 절대 교체하지 않습니다.

Review Center read도 같은 latest-wins 경계를 따릅니다. Core가 workspace와 선택적 active thread를
correlation으로 묶고 effect runner에서 authority read를 시작하며 stale 또는 중복 completion을
버립니다. Section별 실패는 core 소유 snapshot의 data로 남으므로 한 source의 실패가 다른 section을
숨기지 않습니다. TUI는 overlay lifecycle과 표시용 thread 문맥만 소유하고 현재 workspace 또는
thread identity가 바뀌면 새 load를 요청합니다.

Session rename도 core-correlated single-flight 작업입니다. TUI는 Core가 exact correlation과 함께
accepted admission을 반환한 뒤에만 pending 상태로 진입합니다. Active rename, catalog load,
conversation load 충돌은 typed rejection으로 반환되어 provider effect를 시작하지 않고 editor draft를
보존합니다. Provider의 성공 응답을 core가 수락하면 일치하는 catalog row, 불러온 conversation title,
stream identity를 함께 갱신합니다. 충돌하는 catalog load와 같은 thread의 conversation load는 버리지
않고 rename 완료 뒤로 지연하므로 예전 read가 이전 title을 복원할 수 없습니다. Core는 자신의 active
full correlation과 일치하지 않는 provider completion을 버립니다. TUI는 Core가 이미 수락한
completion의 semantic projection을 항상 적용하고, exact local admission correlation은 editor draft,
pending feedback, status, selected row의 표시 정산만 제어합니다.

## 상태 권한

| 상태 | 권한 소유자 |
| --- | --- |
| cursor, modal, overlay, editor buffer, selected row | inbound adapter |
| session/conversation lifecycle, in-flight effect, stream reduction | core |
| parallel wake/effect ordering, stale-completion guard | application control-plane |
| task/direction/queue authority, lease, session record, delivery claim | SQLite-backed store |
| eligibility, capacity, retry, validation, stale-event decision | domain |
| 전달된 frame, transcript viewport 신뢰, frame receipt, terminal 복구 | terminal transaction/adapter |

Invariant에 영향을 주거나 재시작 후에도 남아야 하는 상태는 TUI에만 둘 수 없습니다. Rendering이나
focus만을 위한 상태는 domain authority로 올리지 않습니다. Adapter-local presentation state는 Core가
이미 소유한 semantic lifecycle 또는 in-flight operation 권한을 중복해서는 안 됩니다. Terminal
delivery state는 host terminal이 실제로 수락한 결과이므로 client state transition 성공만으로
추론하면 안 됩니다.

`NativeTuiApp`은 shell-local presentation, conversation projection/composer, planning
presentation, runtime capability의 정확히 네 private typed slice만 가진 host aggregate입니다.
Flat semantic field가 없고 `Deref`, `AsRef`, mutable aggregate escape를 제공하지 않습니다. TUI가
받는 startup/conversation snapshot은 이미 Core correlation 검증을 통과했으므로 adapter는 이를
직접 projection하며 startup/conversation pending gate를 중복 보관하지 않습니다.

Shell-local startup, session catalog, selection, overlay, exit-confirmation field의 writer는
`reduce_shell_chrome` 하나뿐입니다. Core snapshot과 domain에서 계산한 browser selection은 typed
projection event로 들어오며 controller가 field를 직접 대입할 수 없습니다. Shell reducer module은
crate-private이고, Rust AST guard는 dispatch seam 밖의 field assignment, mutable borrow,
whole-state replacement와 non-exhaustive event routing을 거부합니다.

Production terminal/frontend code는 `ShellRuntime`에서 `NativeTuiApp`을 빌릴 수 없습니다. Runtime은
sampled projection 하나와 owned `FullscreenShellFrameModel`만 반환하고, typed
`FullscreenFrameRenderReceipt` 및 실패 cleanup에는 이름이 명확한 좁은 API만 제공합니다.
`app()`과 `app_mut()`은 test fixture로만 남습니다. Architecture test가 네 slice field ledger,
aggregate reference/trait escape, 제거된 duplicate correlation gate의 재도입을 차단합니다.

## Planning 경계

```text
inbound adapter
  -> application/service/planning
  -> application/port
  -> adapter/outbound/{db,filesystem,app_server}
```

Private SQLite store가 권한을 가집니다. Planning workspace file은 운영자가 편집하는 상세 문서,
prompt, staged draft, export, 복구 근거입니다. 승인 mutation은 revision-aware validation을 통과하고,
hidden worker output은 SQL이나 보호된 planning file을 직접 쓰지 않습니다.

Planning setup, Planning Doctor, reset 실패 복구는 기존 Core planning-runtime refresh effect 하나를
공유합니다. Application inspection use case 하나가 workspace 존재·부재 모두에서 aggregate workspace
record를 정확히 한 번 읽고 runtime projection과 Core 소유 doctor snapshot을 함께 반환하므로 TUI는
workspace를 두 번째로 검사하지 않습니다. Core는 planning-runtime coordinator 하나에서 generation과
active correlation을 소유합니다. 정확한 correlated effect completion만 coordinator를 완료할 수 있고,
post-turn이나 generic projection writer는 init, doctor, reset-recovery 결과를 대신할 수 없습니다.
같은 workspace의 더 최신 writer는 진행 중 read를 명시적으로 supersede하고 replacement inspection을
예약하므로, 이전 성공 read가 writer projection을 덮거나 operation을 완료할 수 없습니다.
TUI는 정확한 operation, operation 시작 시점의 presentation revision,
`Idle | Loading | Ready | Failed` 상태만 보관합니다. Replacement inspection 재바인드는
correlation만 바꾸고 최초 revision을 보존합니다. Stale, duplicate, ABA, 닫힌 overlay, workspace
drift, 더 최신 UI intent completion은 setup 분기나 status를 바꿀 수 없습니다. Inspection 실패는
workspace 부재와 구분되고, reset 복구는 reset error와 inspection error를 모두 보존합니다.

TUI reset, simple draft stage/load/promotion, planning/directions editor stage/save/promotion은
Core 소유 planning-workspace operation coordinator 하나를 공유합니다. Core는 정확한 workspace와
operation kind, 해당되는 reset target, simple draft/session identity, editor-stage target 또는
editor-mutation identity를 포함한 단조 증가 correlation을 발급합니다. Editor mutation identity는
action, planning/directions target, draft, 전체 source editor session, session-local buffer
revision을 포함합니다. Editor-stage target은 planning manual, 정확한 direction id를 가진 direction
detail, queue-idle prompt를 구분합니다. 완전히 같은 operation을 반복하면 worker를 추가로 시작하지
않고 coalesce하며 다른 operation은 busy로 응답합니다. Composition은 TUI input thread
밖에서 provider 작업을 실행하고 panic도 정확히 같은
correlated error completion으로 변환합니다. 이 worker들은 공용 panic-redaction 경계를 사용하므로
provider panic payload를 stderr에 노출하지 않습니다. Coordinator는 정확한 completion만 완료합니다. Core는
correlation과 다른 reset target, editor-stage target/session 또는 빈 draft, editor load session,
promotion draft를 거절합니다. Runner는 provider I/O 전에 operation, workspace, action, target,
draft, source session 또는 buffer revision이 request와 다른 editor mutation을 거절한 뒤 기존 save
또는 promote use case 중 정확히 하나만 호출합니다. Stale, duplicate, workspace drift, target
drift, wrong-kind, ABA completion은 결과를 표시할 수 없습니다.

수락된 simple stage는 stage generation에서 session identity를 만들고, 수락된 editor load는
load-generation identity로 교체합니다. TUI는 review/editor state와 이 identity를 함께 보관하므로
늦은 load가 더 최신 editor를 바꾸거나 늦은 promotion이 더 최신 overlay를 닫을 수 없습니다. Editor
file body는 typed request/completion payload로만 전달되고 debug output에서는 가려지며 correlation에는
들어가지 않습니다. Planning manual staging은 기존 planning `Loading` step을 사용하고, directions
staging은 summary, selection, pending direction을 보존하는 별도 `EditorLoading` step을 사용합니다.
현재 presentation과 정확히 일치하는 completion만 editor를 엽니다. 실패하면 planning manual은
detail selection, direction detail은 confirmation, queue-idle은 directions overview로 돌아갑니다.
Coalesced retry는 현재 presentation revision에 다시 연결됩니다. Overlay close, workspace drift,
approval 전환은 background operation을 완료하되 더 최신 UI 뒤에서 editor를 열지 않습니다. Exact reset 또는 promotion completion의 workspace가 현재 workspace라면 A→B→A
회귀 뒤에도 TUI는 항상 post-turn continuation을 멈추고 Core runtime projection을 다시 읽습니다.
별도 presentation revision은 status와 overlay 변경만 제한하므로 더 최신 UI intent의 문구는
유지하면서 authority/runtime reconciliation은 계속 수행합니다. Overlay를 닫거나 바꿔도 파괴 작업을
취소하지 않습니다. Editor buffer revision은 session마다 0에서 시작하고 실제 body mutation 뒤에만
증가합니다. Save 중에도 편집할 수 있으며 continuation pause나 runtime authority refresh를 실행하지
않습니다. 정확한 completion은 validation을 갱신하고 dirty를 해제하지만, 이전 revision completion은
validation을 갱신할 수 있어도 최신 body와 dirty를 보존합니다. Promote 중에도 편집할 수 있습니다.
현재 workspace의 정확한 promote completion은 presentation이 바뀌었더라도 항상 continuation을
멈추고 runtime authority를 다시 읽습니다. 양수 성공이며 현재 target, session, buffer revision과
정확히 일치할 때만 planning을 닫거나 directions maintenance를 overview로 돌립니다. 0건 성공은
저장된 draft를 reconcile한 뒤 editor를 열어 두고, 오류나 stale presentation/session/revision
completion은 editor state를 닫거나 교체하지 않습니다. Planning/directions save/promote 진입점
4개는 모두 typed Core mutation command를 dispatch합니다. Production TUI는 planning workspace
use-case handle을 직접 노출하지 않으며 Rust-aware architecture guard는 direct method, UFCS, path,
function pointer, macro 호출 형태를 모두 거절합니다. 이는 coordinator와 worker path 하나이며
deferred queue, actor, cancellation abstraction이 아닙니다.

TUI Queue overlay를 열면 먼저 shell chrome을 반영한 뒤 core load command를 dispatch합니다. Core는
workspace와 active thread identity에 단조 증가 generation을 부여하고 최신 요청으로 이전 요청을
대체하며 stale 또는 중복 completion을 버립니다. Composition은 coherent application read를 실행하고
runtime projection, planning revision, task, typed failure를 core 소유 snapshot으로 매핑합니다.
Presentation은 이 immutable screen model만 읽습니다. Loading과 failed 상태에서는 remove/undo를
비활성화하고, ready 상태는 visible row, selection, revision, destructive-action token을 한 snapshot에
묶습니다. Workspace, thread, visible revision이 바뀌면 새 correlated load를 시작하며 redraw와
resize에서는 authority I/O를 수행하지 않습니다.

TUI queue remove와 undo intent는 core command로 진입합니다. Core는 workspace, active thread identity,
base planning revision, 정확한 task status/update token에 단조 증가 generation을 부여하고 mutation
하나만 승인하며 stale, duplicate, ABA completion을 버립니다. Composition은 이 core 소유 intent를
`PlanningQueueUseCases`로 매핑합니다. Application cancellation transaction은 request 제출과 성공/실패
뒤 coherent runtime 및 queue-authority readback을 함께 수행합니다. TUI controller는 remove/undo
presentation만 소유하고 승인된 correlation의 mutation kind와 captured receipt로 settlement를
projection하며, worker를 예약하거나 operation ID를 만들지 않습니다. 같은 workspace/thread context의
정확히 승인된 correlation만 반환된 authority를 projection에 반영할 수 있습니다. Queue overlay를
닫아도 승인된 mutation은 유지되고 Core가 completion을 소비할 때까지 중복 destructive intent를
차단합니다.

`AKRA_HOME`은 신뢰할 수 있는 절대 경로여야 합니다. SQLite DB와 sidecar는 private regular
single-link file이어야 합니다. Repository incarnation marker는 재사용된 checkout 경로가 예전
저장소의 권한을 자동으로 채택하지 못하게 합니다.

## Parallel 경계

```text
TUI intent
  -> NativeClientEvent
  -> composition-private application control-plane handle
  -> domain decision
  -> durable store / effect runner
  -> private completion mailbox
  -> exact control-plane reduction / projection
  -> core snapshot / TUI rendering
```

현재 control-plane은 mutex로 직렬화한 synchronous facade입니다. Application writer 하나, effect
accounting, stale completion drop, wake coalescing, durable backpressure, 단일 projection source를
제공합니다. 이 결정을 다시 검토하지 않고 mailbox actor, TUI/core의 raw parallel service owner,
두 번째 dispatch queue를 추가하지 않습니다.

모든 비동기 control-plane launcher는 panic을 redaction하는 completion worker 하나를 사용합니다.
성공, 일반 실패, inactive epoch 거절, panic은 원래 workspace/epoch/effect identity를 가진 terminal
completion 정확히 하나를 반환합니다. 그 exact identity만 in-flight ledger를 해제하며 stale,
duplicate, ABA completion은 presentation을 바꾸지 않습니다. Outer parallel agent worker도 같은
규칙으로 예기치 않은 panic을 redacted `StreamFailed` worker event 하나로 바꿉니다. Wake 또는
tick 실패는 부분 변경됐을 수 있는 projection을 무효화하고 정확한 supervisor refresh가 끝나기
전까지 dispatch를 재개하지 않습니다. 최초 entry 실패는 epoch를 닫고 부분 durable dispatch를
취소하며, 재진입 실패는 이미 켜진 mode를 보존하되 새 projection을 요구합니다.

주기적인 pending dispatch poll은 이 facade가 승인하지만 durable authority 읽기는 effect runner에서만
실행합니다. Runtime은 정확한 workspace와 epoch에 묶인 단조 증가 operation을 할당하고 poll 하나만
진행하며 이후 tick을 합칩니다. 정확히 일치하는 completion만 wake 또는 후속 tick을 시작할 수 있고,
disable, workspace 전환, duplicate, ABA completion은 폐기합니다. 읽기 실패는 현재 projection을
보존하고 다음 주기 tick이 재시도가 됩니다.

Post-turn continuation은 승인된 완료 평가와 같은 runtime projection의 queue-head 값을 그대로
사용하며 facade lock 안에서 planning authority를 다시 읽지 않습니다. Durable dispatch enqueue와
cancel도 effect-runner worker에서만 실행합니다. Runtime은 이를 단조 증가
operation/workspace/epoch correlation으로 직렬화하고 supervisor refresh, queued wake, pending poll
순서를 보존합니다. 첫 worker가 실행 중이어도 workspace/epoch/canonical durable trigger가 같은
enqueue 의도는 하나로 합칩니다. 따라서 slot-capacity와 task-intake 요청은 동일한 durable
task-intake mutation을 공유합니다. Cancel은 대기 enqueue보다 먼저 정확히 닫힌 epoch에 대해
끝까지 실행합니다. 현재 workspace의 cancel 실패는 상태에 표시합니다. 모든 cleanup 실패는
원래 operation/workspace/epoch/command identity와 함께 bounded unsettled-cleanup ledger에
남습니다. 대응하는 전역 runtime notice는 conversation의 Loading/Failed 상태와 독립적으로
보존되므로, 나중에 Ready conversation이 생기면 대체 workspace projection을 바꾸지 않고
표시됩니다. 정확한 correlation 재시도는 control-plane effect runner를 통해 원래 cancellation을
다시 실행합니다. Production TUI control-plane pulse는 conversation의 Loading/Failed 상태와
무관하게 기존 bounded 주기마다 가장 오래된 미정산 exact correlation을 재시도합니다. 활성
replacement epoch 작업은 refresh, queued wake, pending poll 우선순위를 유지하고, cleanup은 한 번
bounded defer한 뒤 다음 idle pulse를 받아 어느 lane도 굶지 않습니다. Cleanup cadence는 pending
poll cadence와 분리하며 mutation coalescing이 재시도를 single-flight로 유지합니다. 성공하면
ledger를 정산하고 notice를 지웁니다. 그 밖의 늦거나 ABA인 completion은 진단에만 남습니다.

Pool mutation은 repository-scoped OS lock도 획득합니다. 각 allocation은 추측할 수 없는 정확한
generation을 받고 lease, session, event, delivery, cleanup까지 전달됩니다. 지연 event는 mutation
전에 같은 generation인지 비교합니다. 모든 지원 플랫폼에서 SQLite가 권한을 가집니다.

Post-merge 검증도 같은 소유 방향을 따릅니다. `PrValidationRecord`, attestation, check contract,
finding, schedule, lease identity는 domain fact입니다. Application scheduler만 polling과 remediation
admission을 소유하며 planning authority에서 due record를 claim한 뒤 slot lease 없이 GitHub outbound
port를 호출하고 actionable finding 하나를 일반 Planning Queue task 하나와 correlation합니다.
SQLite는 record와 exact poll lease를 저장하고 CLI/TUI/Admin은 narrow application projection만
소비합니다. Admin request handler/widget은 scheduler cadence를 소유하거나 GitHub/SQLite adapter를
직접 호출하지 않습니다. 저장소 로컬 mode는 typed `off | observe | remediate`이고 안전한 기본값은
`observe`입니다.

Rollout evidence는 application이 소유하는 별도 read model을 사용합니다. Filesystem
`PrValidationRolloutEvidencePort`가 bounded collector document를 공급하고,
`PrValidationRolloutEvidenceQueryService`가 schema, repository/base, generated time, content identity,
freshness를 검증한 뒤 inbound surface에 `PrValidationRolloutEvidenceQueryPort`를 제공합니다. Historical
Fast Gate와 독립 actual Fast Gate를 서로 다른 typed snapshot으로 보존하며 누락 표본을 0으로
취급하지 않습니다. 선택적인 `PrValidationRolloutEvidenceStorePort`는 검증·redaction된 DTO JSON과
최소 identity/collection metadata만 저장합니다. SQLite는 snapshot 최대 64개를 보존하고 exact
collection lease/CAS를 사용하며 generated time과 artifact SHA로 bounded page를 안정 정렬합니다.
Raw GitHub payload, provider error string, credential, local artifact path는 이 port를 통과하지 않습니다.

Admin bootstrap은 최신 compact evidence summary만 받습니다. 인증된 evidence API가 history를 요청
시점에 최대 20개까지 읽고, SSE는 monotonic evidence revision과 cursor-reset invalidation만
전달합니다. Reconnect, duplicate, regression revision은 browser-owned state를 재생하지 않고
authoritative snapshot을 유지하거나 다시 읽게 합니다. Durable read는 process마다 48시간 freshness를
다시 계산하고, 성공 recollection은 failure observation을 지우지 않으면서 transient failure보다
앞선 최신 evidence가 됩니다. Store/source 장애는 parallel control plane을 중단하지 않고 마지막
유효 read-only projection으로 fallback합니다.

Post-turn mutation은 continuation permit과 parallel epoch permit을 캡처합니다. 긴 작업은 제한된
commit section 밖에서 실행합니다. 무효화된 permit 결과는 진단에 남을 수 있지만 task authority를
변경하거나 delivery를 enqueue할 수 없습니다.

## 전달과 process 경계

Parallel acquisition은 push remote, credential 없는 canonical GitHub URL, repository/visibility,
integration branch, fetched base, source SHA, ordered reviewed range를 고정합니다. Remote 또는 review
drift는 해당 mutation 전에 차단합니다.

Host 소유 Git 작업은 다음을 지킵니다.

- native executable의 absolute path를 고정하고 Git helper에는 trust를 요구하며, strict opt-in이
  없으면 Codex trust 실패를 startup warning으로 남긴 뒤 상속된 Git 실행/route 제어를 제거합니다.
- hook, fsmonitor, signing, replacement object, lazy fetch, prompt, external diff를 끕니다.
- mutation 전에 effective repository/worktree config key 이름을 검사합니다.
- 실행 가능한 filter/driver, unsafe worktree redirect, alternate ref, external tool, 특수 경로,
  과도한 변경, unmerged entry, 숨겨진 dirty submodule state를 거부합니다.
- 격리된 credential-free network config와 별도로 검증한 API identity를 사용합니다.

저장소 하나의 결정 고리는 프로세스 하나만 돌립니다. composition 이 사용자 전용 planning runtime 디렉터리를
준비해서 `RepositoryKernelLockAdapter`(`crates/outbound/src/adapter/outbound/filesystem/kernel_lock.rs`)에 넘기고, adapter 는 그
안의 `kernel.lock`에 OS 파일 잠금을 겁니다. linked worktree도 같은 디렉터리로 갑니다.
`build_kernel_for_workspace`는 런타임 조립 전에 잠그고 호스트 종료 뒤 풉니다. 구형 버전이 잠금을
쥐고 있어도 새 프로세스는 두 번째 쓰기 소유자가 될 수 없습니다.

`akra-gateway` 는 `RepositoryKernelRegistry`(저장소당 커널 하나)를 가집니다. 목록 잠금은 자리를 찾을 때만
잡고, 저장소마다 자리 잠금이 따로 있습니다. 그래서 커널 만들기가 오래 걸려도 같은 저장소의 붙기만 기다립니다.
커널의 작업 공간은 어느 worktree 에서 먼저 붙어도 저장소의 대표 checkout 입니다. 병렬 pool(slot worktree)
안에서 붙거나, 대표 checkout 이 없는 저장소(bare 저장소, `.git` 이 없는 대표 checkout)에 붙으면 거절합니다.
그런 저장소는 붙는 worktree 에 따라 병렬 pool 위치가 바뀌기 때문입니다. Gateway 세션은 `akra/kernel/*` 를 `src/adapter/inbound/gateway/kernel.rs` 로
보냅니다. 접속마다 작업 하나가 커널 요청을 차례대로 처리하고 답을 접속의 보내기 함으로 보냅니다. 그래서 커널
호출을 기다리는 동안에도 읽기 고리는 app-server 메시지를 계속 전달합니다. 커널 호출은 `spawn_blocking` 으로
부르고 시간 상한이 있습니다(붙기 60초, 명령과 조회 10초, 오류 `-32013`). 붙은 접속마다 이벤트 스레드 하나를
둡니다. 떼어 내기와 다시 붙기는 호스트에서 클라이언트를 떼고 그 스레드가 끝난 뒤 답합니다. 호스트 스레드는
병렬 제어부 이벤트로 병렬 상태(`ParallelHostView`: 모드, 마지막 감독 스냅샷, 상태 문구)를 갖고, 바뀌면 통째로
보냅니다. planning 투영은 core 스냅샷에서 바뀌면 보냅니다. 클라이언트가 붙어 있는 동안 감독 상태를 갱신하고, 첫 붙기 때 pool을 바꾸지 않는
`InspectSupervisor`를 한 번 합니다. 최근 60초 안에
점검했으면 하지 않습니다. 병렬 모드가 꺼지면 마지막 감독 스냅샷을 버리고, 클라이언트가 있으면 다시 점검합니다.
다른 작업 공간의 병렬 이벤트는 버립니다.

Gateway 는 끝날 때 upstream app-server 를 멈추기 전에 `RepositoryKernelRegistry::shutdown` 을 부릅니다. 접속이
목록을 아직 쥐고 있어도 커널마다 병렬 자동화 epoch 를 닫고, 호스트 스레드를 기다리고, 잠금을 풉니다. Gateway 는
30초마다, 붙은 클라이언트도 남은 일도 없이 10분이 지난 커널을 같은 순서로 내립니다.
저장소 잠금이 반환되고, 다음 붙기가 커널을 다시 만듭니다. 남은 일은 `NativeClientRuntime::has_remaining_work` 가
정합니다. core 의 바쁜 thread session 이나 진행 중인 planning 작업, 또는 병렬 제어부의 켜진 병렬 모드, 열린
epoch, 진행 중인 제어 효과, 도는 배분 작업 스레드입니다.

Gateway 가 만든 커널은 app-server adapter 를 Gateway upstream 에 붙입니다. `AppServerTransport::GatewayProxy` 가
`codex app-server proxy --sock …` 을 띄우고, `crates/outbound/src/adapter/outbound/app_server/proxy_transport.rs` 가 그 stdio
위에서 WebSocket 으로 말합니다. text 메시지 하나를 JSON 한 줄로 바꾸므로 줄 단위 연결 코드는 그대로입니다. proxy
핸드셰이크는 10초 상한이 있고, stderr 읽기는 핸드셰이크 전에 시작합니다.

네이티브 CLI의 빈 대화 생성·목록·조회는 `__gateway-app-server-relay`로 stdio와 Gateway 사이를
중계합니다. 모델 턴을 시작하지 않습니다. 별도 실행 파일이 없을 때 Gateway를 시작하는
`__gateway-daemon`과는 다른 내부 진입점이며 둘 다 일반 운영 명령이 아닙니다.

`NativeClientRuntime` 을 버리면 먼저 병렬 자동화 epoch 를 모두 닫습니다. 커널은 호스트 스레드에서 런타임을
버리므로 epoch 가 잠금보다 먼저 닫힙니다. 이전 런타임의 작업 스레드는 다음 epoch 확인에서 멈춥니다.

- 배분된 작업 스레드는 slot 턴을 시작하지 않고 자기 lease 세대의 slot 만 돌려줍니다.
- distributor 큐 넣기는 열린 epoch 안에서만 commit 합니다.
- slot 턴 뒤의 planning 갱신은 epoch 에 묶인 continuation permit 으로, epoch 가 열려 있을 때만 결과를
  적용합니다.

이미 시작한 slot 턴은 끝까지 돌고, 그 뒤 큐를 바꾸지 않습니다. 저장한 병렬 모드 설정은 바뀌지 않습니다.

Subprocess는 `crates/platform/src/subprocess.rs`를 사용합니다. Linux는 process-group과 제한된 `/proc` descendant
containment, Windows는 kill-on-close Job, 그 밖의 Unix는 process-group containment를 보장합니다.
같은 OS 사용자 프로세스의 악의적인 race는 filesystem-only threat boundary 밖입니다.

## TUI 소유권

> 과거 설계: 전체 화면 어댑터는 #3553에서 제거했습니다. 아래는 이전 작업의 이력이며 현재 개발 지침이 아닙니다.

TUI 변경은 state/reducer, controller/effect, projection/copy, theme/chrome, rendering/layout,
terminal-adapter 책임을 분리합니다. 시각 token은 `AkraTheme` 뒤에 두며 대화와 운영 stream은
앱이 소유하는 fullscreen viewport 하나에 유지합니다.

실제 shell overlay identity 변경은 reducer가 `from`, `to`, exit mode를 담은 typed
`ShellOverlayTransition` 하나로 발행합니다. Root TUI coordinator는 reduced state를 먼저 적용한 뒤
그 transition을 유일한 overlay cleanup owner에 전달합니다. Cleanup owner는 wildcard 없이 모든
`ShellOverlay` variant와 `Suspend`/`Exit` mode를 명시합니다. `Approval`로 진입하는 전환은
suspension으로 departed overlay의 local state를 보존합니다. 이 중 `DirectionsMaintenance`와
read-only `WorkCenter`만 approval close 뒤 원래 overlay로 복귀하고, 다른 approval
interruption은 in-flight local state를 지우지 않은 채 hidden chrome으로 돌아갑니다. 명시적
close는 `OverlayClosed`만 dispatch하고, exit cleanup은 반환된 transition에서 정확히 한 번
파생합니다.

같은 terminal transaction은 parallel mode, 진행 중 effect, supervisor inspection, withheld
reason, event-stream fact도 각각 한 번만 캡처합니다. `ConversationViewModel.messages`는 유일한
canonical transcript입니다. Assistant streaming은 `item_id` row를 제자리 갱신하고 tool row는
즉시 추가합니다. Supersession row plan, app-owned stream geometry, prompt lock, animation, draw는 control-plane mutex나 별도 clock을
다시 읽지 않고 이 immutable projection을 사용합니다. 자주 실행되는 prompt, pulse, scheduler
검사는 panel 전용 경량 projection을 공유하며 transcript나 event-stream row를 복제하지 않습니다.

`Terminal::draw` 전에 terminal transaction은 conversation projection과 활성 overlay 하나를
owned `FullscreenShellFrameModel`로 합칩니다. 그 안의 `FullscreenInspectionFrameModel` variant가 view,
widget-local state, geometry에 따른 scroll 결정, feedback 비교 기준을 소유합니다.
`ShellRuntime`은 Client Runtime을 `ConversationProjectionFrameInput`으로 한 번만 sample하고,
UI capture 경계는 네 private app slice를 conversation, startup, session, selection, planning,
directions 전용 frame input으로 낮춥니다. Production `shell_presentation/**` builder는
`NativeTuiApp`을 받을 수 없으며 test-only app wrapper는 architecture guard가 production
contract에서 제외합니다. Capture boundary는 UI-local state만 읽을 수 있고 Core,
application service, parallel control plane,
outbound I/O를 다시 조회할 수 없습니다. Production `shell_rendering.rs`와
`shell_rendering/**`는 이 owned frame model만 소비하고 Ratatui `Frame`만 변경한 뒤
`FullscreenFrameRenderReceipt`를 반환합니다. `NativeTuiApp`, command dispatch, clock, retained
adapter state는 renderer 경계를 넘지 않습니다.

Terminal transaction은 draw와 draw 이후 terminal size 및 resize epoch 검증이 성공한 뒤에만
receipt를 commit합니다.
Receipt 적용은 capture 당시 baseline과 현재 값을 비교하므로 activity, editor, help, approval,
session list, queue hit area에 관한 오래된 frame feedback이 더 최신 UI edit를 덮을 수 없습니다.

Session frame capture는 presentation 전에 owned `SessionOverlayScreenModel` 하나를 만듭니다. 이
model은 Core가 발행한 catalog projection, workspace, committed/edited query, project filter,
page projection, stable selected thread identity, page-local selected index, rename editor state,
warning, key availability를 합칩니다. Page projection과 selection repair는 한 번만 수행하며
list/detail/warning/key builder와 renderer는 `NativeTuiApp`이나 service를 다시 읽지 않습니다.
Capture가 owned overlay view와 frame-local Ratatui `ListState`를 완성하고, 안정적으로 전달된
receipt만 그 state를 compare-and-apply합니다. 반복 redraw와 resize는 catalog 작업이나 service
호출을 일으키지 않습니다.

Core는 session catalog의 유일한 admission/correlation authority입니다. Adapter는 startup 또는
overlay open에서 ensure-loaded intent, 명시적 reload에서 refresh intent만 보내며 display
`SessionState`를 보고 요청을 억제하거나 `Loading`을 미리 쓰지 않습니다. Core가 settled-state
정책과 동일 workspace/limit in-flight coalescing을 적용하고 generation/workspace/limit 전체
correlation과 함께 accepted `Loading`을 발행합니다. Adapter의 `SessionState`는 이 Core event의
presentation projection일 뿐입니다. Core가 수락한 rename의 catalog/active-stream semantic
projection은 항상 적용되고, exact local pending receipt는 editor draft, feedback, selection,
status settlement만 제어합니다.

Planning worker 진단은 Core가 시작한 post-turn event부터 비동기 completion과 screen model까지
domain `PlanningWorkerPanelState`를 sealed read-only Core projection 안에 보관합니다. 승인된 Core
start/completion 또는 conversation `Idle | Loading` lifecycle event만 이 projection을
교체하거나 reset할 수 있고, draft/session UI intent는 이를 optimistic하게 지울 수 없습니다.
TUI presentation은 adapter 소유 status DTO나 왕복 mapper 없이 label과 content visibility만
파생합니다.

상세한 test-guarded 계약은 [TUI 계층 아키텍처](tui-contract.md)를 참고하세요.

## 금지 방향과 gate

- `domain`은 application, core, adapter, runtime, IO framework를 import하지 않습니다.
- `application`은 core, TUI, HTTP, Telegram, concrete outbound adapter를 import하지 않습니다.
- `core`는 inbound UI/transport type이나 concrete outbound adapter를 import하지 않습니다.
- Production inbound adapter는 `application/service`를 import하지 않고 inbound port, core 계약,
  domain value를 통해 진입합니다.
- 클라이언트는 planning/parallel 변경의 core/application 명령 경계를 우회하지 않습니다.
- Outbound adapter는 domain policy를 구현하지 않습니다.

```bash
. "$HOME/.cargo/env"
cargo test --test architecture_boundaries
cargo fmt --all -- --check
cargo test --locked
```

범위가 넓은 네이티브 변경은 `bash scripts/check_native_pr.sh`를 실행합니다.
