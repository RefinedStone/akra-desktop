# 사람·AI 양방향 제어의 공통 계약

이 문서는 #3725 (양방향 제어) 의 하위 작업이 확정한 계약을 모은다. 각 절은 담당 하위 이슈를 적는다. 제안 단계의
항목은 "(제안)" 으로 표시한다. 제안은 구현을 뜻하지 않는다.

## 1. 식별과 실행 위치 (C01 #3732)

### 1.1 식별자

| 이름 | 실제 값 | 바뀌는 조건 | 쓰는 곳 |
| --- | --- | --- | --- |
| Project ID | 아직 없다. 저장소 여러 개를 묶는 독립 관리 단위다 (D1a). (제안) C04 에서 Goal 저널에 저장한다 | 사용자가 만들 때만 | 프로젝트 목표 |
| Repository ID | `repository_identity`. Git common-dir 의 비공개 incarnation marker 이다 | 같은 경로라도 `.git` 을 다시 만들면 새 값이 된다 | 커널 잠금의 `repository_key`, planning authority |
| 저장 namespace | `project_namespace`. Repository incarnation 의 저장 폴더 이름이다 | Repository ID 와 같다 | authority DB 경로. **제품 Project 가 아니다** |
| 커널 작업 공간 | `RepositoryKernelTarget.workspace_root`. 저장소의 대표 checkout 이다 | 대표 checkout 이 바뀔 때 | 커널 하나의 자리, 작업(task) 범위 |
| 실행 위치 | `RepositoryKernelTarget.execution_root`. 요청한 worktree 의 루트다 | 요청마다 다를 수 있다 | thread 의 `cwd`, 도구 실행, 검증 |
| 도구 호스트 | `ExecutionTarget.tool_host_id` 와 위치 (`local`/`remote`) | thread 를 시작할 때 고정한다 | 원격 실행에는 로컬 `cwd` 가 없다 |

규칙:

- 같은 저장소의 연결 worktree 는 커널 하나를 공유한다. 실행 위치는 요청한 worktree 로 남는다. 2026-12-15 이전에는
  웹 작업 제출이 실행 위치를 대표 checkout 으로 바꿨다. 이제 `cwd` 는 요청한 worktree 다. 작업 범위
  (`taskScope.workspace`) 는 커널 작업 공간이다.
- 같은 원격을 따로 clone 한 사본은 common-dir 이 다르다. 그래서 Repository ID 가 다르고 기존 커널을 채택하지 않는다.
- 같은 경로에서 `.git` 을 다시 만든 저장소는 새 incarnation 이다. 기존 실행 대상으로 채택하지 않는다.
- 병렬 pool 의 slot worktree 는 커널 입구로 받지 않는다 (`repository_kernel_target` 이 거부한다).
- 폴더 이름이나 Project 표시 이름은 식별자가 아니다. 프로젝트 연결은 저장소 권한을 더하지 않는다.

### 1.2 연결 키와 상태를 쓰는 주체

상태마다 마지막 값을 쓰는 주체는 하나다. 다른 화면과 조회는 그 값을 근거와 버전으로 참조한다.

| 개념 | 연결 키 | 영속 위치 | 마지막 값을 쓰는 주체 | 충돌·지연 결과 |
| --- | --- | --- | --- | --- |
| 목표 Goal | `goal.id`, `revision`, `plan_version` | Akra home 의 `goals.db` (`goal_book`, 한 행) | 목표 호스트 (`goal_host.rs`) 가 `GoalService` 로 쓴다 | `generation` CAS. 오래된 쓰기는 `StaleGoalBook` 로 거부한다 |
| 작업 Task | `GoalTaskKey` (`workspace_id`, `goal_id`, `plan_version`, `task_id`) | Goal 저널, 저장소 planning authority | 목표 조율기 (`goals/advance.rs`) | 다른 `plan_version` 의 결과는 반영하지 않는다 |
| 시도 Attempt | `ExecutionBinding` (`attempt_id`, `request_id`) | Goal 저널의 `execution` | 목표 조율기 | 요청 하나는 턴 하나에만 묶인다 |
| 대화 Thread · 턴 Turn | `thread_id`, `turn_id`, `requestKey` | 실행기 저장소 (ChatGPT shim store, app-server) | 실행기 | 같은 `requestKey` 의 다른 입력은 거부한다 |
| 명령 Command · 연산 Operation · 영수증 Receipt | `idempotency_key`, `fingerprint`, `op_id` | 저장소 커널의 `kernel_events` | 저장소 커널 | 같은 키의 다른 지문은 거부한다. 강제 종료 범위는 [kernel-crash-recovery](kernel-crash-recovery.md) |
| 관측 Observation | 실행기 신호, 관측 시각 | 메모리, 진단 기록 | 실행기 어댑터 | 관측 만료는 실행 실패가 아니다 |
| 검증 Verification | `GoalVerificationRecord` (`plan_version`, `task_id`, `attempt`) | Goal 저널 | 목표 검증 (`goals/verify.rs`) | 현재 작업·시도와 다르면 반영하지 않는다 |
| 승인 Approval | approval id, 권한 세대 | `kernel_events`, Issue Decision 원장 | 저장소 커널 | [issue-human-confirmation](../validation/issue-human-confirmation.md) 의 근거만 사람 승인이다 |

목표 호스트와 실행기의 역할은 다르다 (#3927).

- 목표 호스트는 실행 시점, `goal/*` 요청, 전송 순서를 맡는다. 변경은 한 번에 하나만 한다. Gateway 가 `goal/*` 요청을 목표
  호스트로 보낸다. ChatGPT 실행기로는 보내지 않는다.
- 실행기는 `GoalExecutionPort` 로 턴을 보내고 관찰한다. 목표를 바꾸지 않는다. 사람이 턴을 보낼 때만 `GoalTurnGuardPort` 로
  목표 저널을 읽는다.
- 목표 호스트는 변경이 있을 때 목표를 본다 (#3928). 목표 요청, 턴의 끝, 새 접속이 호스트를 깨운다. 한 단계가 끝나면 바로
  다음 단계를 본다. 전송한 요청은 2초마다 관찰한다. 도구 기록과 호스트 용량은 알림이 없기 때문이다. 재확인 마감
  시각(`probeAfter`) 전의 관찰은 요청이 끝났을 때만 저장한다. 그래서 끝난 답은 마감 시각을 기다리지 않고, 재확인 예산은
  마감 시각에만 준다. 진행할 목표가 없으면 30초마다 한 번만 본다. 놓친 알림도 이 주기에 찾는다. 한 단계의 재확인
  예산(조회 256회, 재연결 12회)을 다 쓰면 마감 간격만 10분으로 늘린다 (#3735). 끝난 요청은 그 전에도 30초 주기의
  관찰에서 찾는다. 재전송은 하지 않는다.
- 위임 호스트(`delegation_host.rs`)도 같은 주기를 쓴다 (#3930). 위임 요청과 callback 이 호스트를 깨운다. 열린 작업은
  2초마다 관찰한다. 마감 시각에만 움직이는 작업과 빈 장부는 30초마다 본다. Gateway 는 요청을 전달하고 Desktop 접속만
  관리한다. 작업을 직접 진행하지 않는다.
- 목표가 바뀌면 목표를 실행하는 host 의 모든 접속에 `goal/changed` 를 보낸다 (#3929). 알림에는 내용이 없다. 클라이언트가
  `goal/control list` 로 다시 읽는다. 여러 변경이 알림 하나로 합쳐질 수 있다. `goal/capabilities` 의
  `announcesChanges: true` 가 지원 표시이다. Desktop 은 이때 15초 안전 주기만 둔다. 실행 자리(`capacity`)는 저널에 없어서
  알림 없이 바뀔 수 있기 때문이다. 표시가 없는 이전 Gateway 에서는 4초(화면에 보일 때) 또는 15초마다 읽는다.
- 실행기는 호출마다 자기 잠금을 짧게 잡는다. 그래서 느린 검증이 도는 동안에도 대화 요청에 답한다.
- 사람과 목표가 동시에 보내면 하나만 전송된다. 목표 호스트는 예약을 저장한 뒤 보낸다. 실행기는 턴을 저장하기 직전에 다른
  턴이 시작됐는지, 방이 바뀌었는지 다시 본다. 그러면 `RoomChanged` 로 거부하고, 목표 호스트는 예약을 되돌린다.

### 1.3 호출 주체와 권한

- `caller` 와 `client_name` 은 접속이 스스로 밝힌 진단 이름이다. 인증이 아니다. 권한 판단에 쓰지 않는다.
- 요청의 `confirmed` 는 지우는 명령을 확인했다는 표시다. 사람 확인 증거가 아니다.
- 사람 승인은 신뢰하는 호출 문맥과 사람 확인 증거가 있을 때만 생긴다. AI 답변의 저장 규칙은 C06 이 정한다.

### 1.4 유지하는 것과 지원하지 않는 것

- Goal 저널은 Akra home 하나에 한 개다. 실행 슬롯은 home 하나에 최대 한 개다 (`holds_slot`). 이 결정은 바꾸지 않는다.
  프로젝트를 추가해도 동시 실행 범위는 넓어지지 않는다.
- 같은 Goal 저널을 여러 호스트가 동시에 쓰는 형태는 지원하지 않는다. 한 home 의 Gateway 가 유일한 쓰기 주체다.
- C01 은 저장 형식, 명령 명세 (`schema/akra-kernel-spec.json`) 와 설정 키를 바꾸지 않는다.

### 1.5 기존 이름의 대조

| 현재 이름 | 실제 책임 | 목표 이름 | 전환·제거 조건 |
| --- | --- | --- | --- |
| `src/core` | 오래 사는 클라이언트의 명령·상태·효과 흐름 (클라이언트 런타임) | 클라이언트 런타임 | 이름만 바꾸지 않는다. C10 에서 커널로 옮긴 판단을 뺀 뒤 정한다 |
| `NativeClientRuntime` | 화면 상태 (`snapshot`, `parallel_view_*`), 실행 구동 (`dispatch_client_command`, `run_host_cycle`), 정책 조회 (`issue_automation_policy`, `issue_collection_*`) 를 함께 가진다 | 화면 상태는 클라이언트, 실행 구동과 정책은 커널·응용 서비스 | 메서드 묶음마다 대체 경로와 호출자 전환을 C10 에서 검증한 뒤 옮긴다 |
| `project_namespace` | Repository incarnation 의 저장 namespace | 저장 namespace | 저장 경로라서 이름을 유지한다. 문서에서 Project 라고 부르지 않는다 |
| Goal `scope` | 목표를 만든 대화의 `cwd`. 다음 대화방은 같은 `cwd` 여야 한다 | 실행 위치 | 형식 변경 없음. 연결 worktree 에서 만든 목표는 그 worktree 에 머문다 |

## 2. 영속 접수와 멱등 결과 (C02 #3737)

### 2.1 경로별 보장

| 경로 | 키 | 접수가 디스크에 닿는 시점 | 같은 키·같은 입력 | 같은 키·다른 입력 | 강제 종료 뒤 |
| --- | --- | --- | --- | --- | --- |
| 목표 생성 `goal/control plan` | `requestId` (목표 ID) | 목표를 저널에 쓴 때 | 기존 목표를 돌려준다 | 거부 | 다시 실행하지 않는다 |
| 목표 제어 `goal/control` (`list`, `plan` 제외) | `requestKey` (16~128자, `[A-Za-z0-9-_:.]`) | 변경과 같은 저널 쓰기 (`generation` CAS 한 번) | 변경 없이 현재 상태와 `replayed: true` 를 돌려준다 | 거부 | 다시 실행하지 않는다 |
| 웹 thread 시작 `thread/start` | `requestKey` | shim 저장소에 thread 를 쓴 때 | 기존 thread 를 돌려준다 | 거부 | 다시 만들지 않는다 |
| 커널 명령 `command` | `idempotency_key` | 비동기 기록 (`command_received`) | 처음 영수증 (`replayed`) | `ERROR_IDEMPOTENCY_KEY_REUSED` | [C1](kernel-crash-recovery.md) 범위에서 다시 실행될 수 있다 |

- 목표 제어의 영수증은 변경과 한 번의 저널 쓰기로 함께 저장된다. 쓰기가 실패하면 변경도 영수증도 없다. 그래서 영속
  접수에 실패한 요청은 외부 효과를 만들지 않는다. 외부 전송은 다음 tick 이 저장된 의도로만 낸다.
- 영수증은 최근 256개만 남는다 (`CONTROL_RECEIPTS`). 잊은 키의 재전송은 새 요청으로 판단되지만, 모든 제어는 요청의
  `revision` 이 현재 목표와 같을 때만 적용된다. 그래서 이미 적용된 오래된 요청은 `revision` 충돌로 거부된다.
- 거절된 제어는 기억하지 않는다. 같은 키의 재전송은 다시 판단되고, 같은 `revision` 검사를 받는다.
- 성공한 제어는 목표를 바꾸지 않았어도 기억한다 (예: 변화가 없는 `check`).
- `capacity` 는 목표 저널이 아니라 호스트 저장소를 바꾼다. 그래서 `requestKey` 를 받지 않는다. 그 재전송은 기존
  `hostRevision` 검사가 막는다.
- 재조회는 현재 권한으로 다시 실행하지 않는다. 현재 상태만 돌려준다.
- 보장 한계: 관측할 수 없는 외부 효과에 "한 번만" 을 선언하지 않는다. 전송 결과가 불명이면 같은 요청을 먼저 조회한다
  (Goal 의 `Uncertain`, 커널의 `lost`).

## 3. 같은 시점의 조회와 재접속 (C03 #3738)

- `history` 의 쪽 (`KernelEventPage`) 은 `stream { id, base }` 를 담는다. `id` 는 커널을 조립할 때마다 새로 정한다.
  `base` 는 그 커널이 시작할 때 디스크에 있던 마지막 sequence 다.
- cursor 는 `stream.id` 와 함께만 뜻이 있다. 다른 저장소의 커널, 재시작한 커널의 같은 숫자는 다른 기록이다.
- 순서: ① `attach` ② `history(after = 내 cursor)` 와 상태 조회 ③ 이벤트 적용. 붙은 뒤의 이벤트와 조회 결과는 겹칠 수
  있다. `sequence` 로 겹침을 지운다. 붙기 전에 조회하면 그 사이의 변경을 놓칠 수 있다.
- 재시작 판정: 받은 `stream.id` 가 내가 가진 값과 다르면 재시작이다. 내 cursor 가 `base` 이하이면 그대로 이어 읽는다.
  `base` 보다 크면 `(base, 내 cursor]` 구간은 이전 실행의 기록이라서 지금 기록과 다를 수 있다. `base` 부터 다시 읽고 그
  구간의 판단을 잃은 것으로 표시한다.
- 기록기가 밀려 저장된 기록과 메모리에 남은 최근 2,048건 사이에 아직 쓰지 못한 사건이 있으면 `history` 는 그 앞에서
  멈춘다. 빈 쪽에서 `next_after` 가 그대로이고 `recorder.pending_bytes` 가 남아 있으면 같은 cursor 로 나중에 다시 읽는다.
- `resync` 이벤트, `recorder.degraded`, 커서 만료는 각각 다르다. `resync` 는 이 클라이언트의 이벤트가 넘친 것이다.
  `degraded` 는 기록 자체에 빈자리가 있다는 뜻이다 ([kernel-crash-recovery](kernel-crash-recovery.md) "하지 않은 것").
- 조회, 구독, `attach` 는 모델 호출과 새 작업 배정을 시작하지 않는다.
- 프로젝트 조회는 저장소마다 자기 `stream` 과 cursor 를 따로 가진다. 저장소 사이에 전역 순서를 만들지 않는다.

## 4. 프로젝트 목표 (C04 #3739)

- 목표는 `project: {id, after}` 로 프로젝트에 속한다. 목표 하나는 저장소 하나(그 대화의 `cwd`)에서 실행한다.
  `after` 는 같은 프로젝트의 선행 목표다. 목표를 만들 때 선행 목표가 같은 프로젝트에 있어야 한다.
- 승인된 목표는 선행 목표가 모두 `Done` 일 때만 배정된다. 계획 작성은 선행 목표를 기다리지 않는다.
- 선행 목표가 취소되었거나 없으면 그 목표는 혼자 실행하지 않는다. `Blocked` ("선행 목표가 취소되었거나 없습니다") 로
  바뀐다. 이미 끝난 선행 목표의 결과(머지 등)는 되돌리지 않는다.
- 선행 목표가 `Stopped`·`Paused`·`Blocked` 면 기다린다. 이 상태들은 재개·인계·취소로 다시 움직일 수 있어 끝난
  상태가 아니다. 사용자가 선행 목표를 취소하면 그때 위 규칙으로 `Blocked` 가 된다.
- `goal/control list` 는 `projects: [{id, goals, done, cancelled, complete}]` 를 돌려준다. `complete` 는 모든 목표가
  `Done` 일 때만 참이다. 한 저장소의 성공만으로 프로젝트를 완료로 보지 않는다.
- 실행 슬롯은 home 하나에 한 개 그대로다. 프로젝트의 여러 목표는 그 슬롯을 차례로 쓴다.
- 구독자가 없어도 Gateway tick 이 다음 목표를 배정한다. 저장소 오프라인의 마지막 확인 시각은 각 목표의 관측
  (`recovery`) 을 그대로 쓴다.
- (제안) 프로젝트 단위의 취소, 여러 호스트의 목표 저널 합치기는 하지 않았다.

## 5. 일반 지시와 긴급 제어 (C05 #3742)

| 요청 | 기존 경로 | 효과 | 확인 기준 |
| --- | --- | --- | --- |
| 현재 턴 조향 | 커널 `steer_turn` (`expected_turn_id`) | 같은 턴에만 닿는다. 턴이 바뀌었으면 거부한다 | 실행기 capability. ChatGPT 웹 실행기는 지원하지 않는다 |
| 다음 턴 예약 | Desktop 다음 턴 큐, 목표 `answer` 의 guidance | 같은 대화·목표의 다음 턴에만 붙는다 | 목표 취소 뒤에는 그 목표의 guidance 를 쓰지 않는다 |
| 일시정지 `pause` | `goal/control` | 새 배정을 막는다. 진행 중 요청은 유지한다 | `Paused` |
| 중지 `stop` | `goal/control` | 실행 중 요청에 중지를 보낸다 | `Stopping` 은 요청이다. 실행기가 끝을 보고해야 `Stopped` |
| 취소 `cancel` | `goal/control` | 목표를 끝낸다. 진행 중 요청이 있으면 먼저 중지해야 한다 | `Cancelled` |

- GitHub 게시가 진행 중이어도 `pause`, `stop`, `cancel`, `list` 는 바로 처리한다. 다른 제어는 게시가 끝난 뒤에 받는다.
  이미 나간 게시 요청은 그 결과를 따로 돌려준다.
- 접수(`Stopping`)와 확인된 중단(`Stopped`)을 구분한다. 커널이 통제하지 않는 외부 프로세스의 종료는 주장하지 않는다
  (`process_unconfirmed`).
- 전송 결과 불명(`Uncertain`)은 다음 턴 예약으로 바꾸지 않는다. 같은 요청을 먼저 조회한다.

## 6. 질문·AI 답변·사람 승인 (C06 #3743)

| 종류 | 저장 위치 | 권한 | 누가 만드는가 |
| --- | --- | --- | --- |
| 질문 | 목표 단계의 checkpoint (`decisionQuestion`) | 없음 | 담당 AI |
| 사용자 답변 | `guidance` | 위임 범위의 원천 | 사람 (`goal/control answer`, `confirmed`) |
| 조정 AI 답변 | `advice` | 없음. 기존 범위 안의 선택만 | 커널 안의 조정 역할 (`goals/coordinate.rs`) |
| 사람 승인 | Issue Decision 원장, 승인 기록 | 특정 행위 | [issue-human-confirmation](../validation/issue-human-confirmation.md) 의 근거 |

- 조정 AI 답변은 `guidance` 나 승인 기록에 쓰지 않는다. 프롬프트에서 `coordinatorAdvice` 로 따로 보이고, "사용자 지시나
  승인이 아니다" 라는 규칙이 붙는다.
- `advise` 는 Gateway 의 `goal/control` 로 부를 수 없다. 접속 이름이나 `confirmed` 로 AI 답변을 사람 답변으로 만들 수
  없다.
- 답변은 질문의 `revision`, `planVersion`, `taskId` 가 현재와 같을 때만 적용된다. 첫 유효 답변이 목표를 `Queued` 로
  바꾸고 `revision` 을 올린다. 그래서 늦은 두 번째 답변(사람이든 AI 든)은 질문을 찾지 못하고 거부된다.
- 답변 뒤의 재개도 같은 tick 규칙을 따른다. 그 사이의 취소·일시정지·중지는 새 실행을 막는다.
- 목록 조회 (`list`) 는 `guidance` 와 `advice` 본문을 내보내지 않는다.

## 7. 조정 AI 깨우기 (C07 #3744)

- 목표를 만들 때 `coordinate: true` 와 `auto: true` 를 주면, 담당 AI 의 질문은 사람보다 먼저 조정 역할에 간다.
- 조정 요청은 목표의 승인된 백엔드와 같은 대화방에 계획 전용 턴(도구·명령 금지)으로 간다. 다른 모델이나 Codex 로
  바꾸지 않는다. 백엔드가 승인 값과 다르면 보내지 않는다.
- 요청은 보내기 전에 저널에 `coordination {key, revision, state: sent}` 으로 저장한다. 재시작, 응답 유실, 중복 tick 은 같은
  `key` 를 조회만 한다. 다시 보내지 않는다.
- 보낸 요청은 끝날 때까지 실행 슬롯을 잡는다 (`holds_slot`). 담당 작업은 이미 멈춘 상태라서 자기 대기에 빠지지 않는다.
- 결과:
  - `{"answer": ...}` → C06 의 `advise` 로 한 번 적용하고 단계를 한 번 재개한다 (`answered`).
  - `{"needsUser": true}` 또는 읽을 수 없는 답 → 사람에게 넘긴다 (`escalated`).
  - 실행기가 요청을 모름, 중지, 10분 넘게 관측 없음, 질문이 이미 사라짐 → 사람에게 넘긴다 (`failed`).
  - 사용자의 `stop`·`cancel`, 30분 넘게 끝나지 않은 턴 → 실행기에 중지를 요청하고 사람에게 넘긴다 (`failed`). 조정 요청은
    `active` 가 아니므로 이 경로가 따로 있다. `stop` 은 목표를 `Blocked` 로 둔다.
- 방의 마지막 턴(`last`)은 조정 턴이 실제로 실행됐을 때만 바뀐다. 늦게 끝난 조정 턴은 사람의 답을 막지 않는다.
- 한 질문(`revision`)에는 한 번만 묻는다. 목표 하나에 최대 2번이다 (`COORDINATION_LIMIT`). 한도가 끝나면 사람에게 묻는다.
- 조정 프롬프트에는 목표, guidance, 현재 단계, 질문만 넣는다. 원문 로그는 넣지 않는다.

## 8. 업데이트 뒤의 자동 재개 (C08 #3745)

- 목표 저널은 형식 번호 `schema` 를 가진다 (`GOAL_BOOK_SCHEMA`). #3745 이전 저널은 0 이다. 저장하면 1 이 되고,
  `verified` 목표(#3706)가 있으면 2, `changes-only:` 기준을 쓴 목표가 있으면 3 이 된다. 그래서 그 필드를 모르는 바이너리는 사람 전용 기준을 통과 처리하지 못한다.
- 바이너리는 자기보다 새 형식의 저널을 읽지도 쓰지도 않는다. 원복한 이전 버전이 모르는 필드를 버리고 덮어쓰지 못한다.
  #3745 이전 바이너리에는 이 검사가 없다. 그 버전으로 원복하면 새 필드(`controls`, `advice`, `coordination`, `project`)를
  잃는다.
- 새 필드는 모두 기본값이 있다. 기존 목표의 `auto`, `approved`, 일시정지·중지·취소, 시도와 영수증은 형식 변경으로 바뀌지
  않는다. 기존 목표는 `coordinate` 가 거짓이라서 조정 AI 를 자동으로 쓰지 않는다. `verified` 도 거짓이라서 기존 자동 실행을
  그대로 한다.

| 업데이트 때의 상태 | 새 버전의 처리 | 근거 |
| --- | --- | --- |
| 완료 확인 | 유지. 다시 실행하지 않는다 | `Done`, `verified_steps` |
| 실행 중 | 같은 요청(`active`)을 관측한다 | `observe`, plan 40 재시작 시험 |
| 전송·실행 결과 불명 | 같은 요청과 산출물을 조회한다. 새로 보내지 않는다 | `Uncertain`, `process_unconfirmed` |
| 실행 가능한 다음 단계 | 슬롯이 비고 권한이 맞으면 한 번 배정한다 | 저장 뒤 전송 (`reserve` → save → submit) |
| 일시정지·보류·중지·취소 | 그대로 둔다 | `Paused`, `Blocked`, `Stopped`, `Cancelled` |
| 승인 대기 | 자동 승인하지 않는다 | `approved` |
| 새 형식 저널 (원복) | 읽지 않는다 | `schema` 검사 |

## 9. 입구별 대응과 적합성 증거 (C09 #3746)

### 9.1 입구 대응표

같은 논리 명령은 입구와 관계없이 같은 응용 서비스와 같은 검사를 지난다. 입구는 요청을 옮기기만 한다.

| 논리 명령 | ADE (Desktop) | CLI | MCP | 응용 서비스 |
| --- | --- | --- | --- | --- |
| 커널 명령 (`set_auto_follow_max_turns` 등) | Gateway `akra/kernel/command` | `akra kernel <scope> <command> [--field value] --json` (같은 Gateway 요청) | 없음 | 저장소 커널 (`NativeClientRuntime`) |
| 커널 조회 (`history`, `sessions` 등) | Gateway `akra/kernel/query` | `akra kernel query <name> --json`, `akra kernel history --after <n>` | 없음 | 저장소 커널 |
| 목표 제어 (`goal/control`) | 웹 호스트 접속의 `goal/control` | [`akra kernel goal control`](cli-goals.md) | 없음 | `GoalService::control` |
| 조정 AI 답변 (`advise`) | 없음 | 없음 | 없음 | 커널 안의 조정 역할만 (6·7 절) |

- MCP 는 외부 서버를 모으는 hub 다. 목표·커널 제어 입구가 없다. MCP 도구로 상태를 바꾸는 경로를 만들지 않는다.
- 접속 이름(`client_name`, `caller`)과 `confirmed` 는 권한이 아니다 (1.3 절). 그래서 어느 입구도 이름으로 사람이나 조정
  AI 가 되지 못한다.

### 9.2 접수·조회·실행 성공의 구분

| 결과 | 뜻 | CLI 종료 코드 |
| --- | --- | --- |
| 접수 (`operation.state = accepted`, `processed = true`) | 커널이 명령을 저장하고 적용했다 | 0 |
| 거부 (`rejection`, `state = rejected`) | 판단 결과 거부. 다시 보내도 같은 결과다 | 2 |
| 결과 불명 (`state = unknown`), 적용 실패 (`failure`), `processed = false` | 적용 여부를 모르거나 실패했다. 같은 키로 다시 읽는다 | 1 |
| 조회 성공 | 기록을 읽었다. 실행·검증 성공이 아니다 | 0 |
| 실행 완료 | 목표의 `Done` 과 그 검증 근거(시험, PR 검사) | 해당 없음 |

CLI 종료 코드 0 은 접수까지만 뜻한다. 실행 완료는 목표 상태와 검증 근거로만 판단한다.

### 9.3 증거 종류

| 증거 | 위치 | 보이는 것 |
| --- | --- | --- |
| 공통 커널 계약 시험 | `gateway/tests/shared_repository_recovery.rs` | 실제 Gateway 세션·저장소 커널·저널. Desktop RPC, CLI·TUI 전송 경로가 같은 영수증, 같은 기록, 같은 `stream` 을 받는다 |
| 목표 제어 적합성 시험 | `chatgpt_shim/tests/goals.rs` (`two_connections_get_the_same_goal_control_result_and_refusal`) | 두 연결이 같은 목표, 같은 `requestKey` 재생, 같은 거부를 받는다. `advise` 는 어느 연결에서도 거부된다 |
| 두 클라이언트 동시 사용 시험 | `chatgpt_shim/tests/goals.rs` (`two_clients_share_one_approval_one_answer_and_the_same_failure`) | 옛 계획의 승인, 확인 없는 답변, 키 없는 옛 요청의 재전송을 두 연결이 같은 오류로 거부한다. 동시 답변은 하나만 적용되고 턴도 하나만 생긴다. 실패와 재시도를 두 연결이 같은 목표 ID, 근거, 남은 횟수로 읽는다 |
| 클라이언트 없음·재시작·실행기 단절 시험 | `chatgpt_shim/tests/goals.rs` (`ade_exit_keeps_the_owner_clock_and_restores_both_turns_without_resending`, `plan40_gateway_restart_observes_the_original_request_before_releasing_the_queue`) | 구독자가 없거나 전송 직후 Gateway 가 끝나도 같은 요청을 다시 보내지 않는다 |
| 가짜 UI 시험 | `desktop/` 단위·e2e 시험 | 화면이 응답을 옮기는 방식 |
| 설치본 시험 | 없음 (2026-12-16) | 실행하지 않았다 |

**설치본 시험은 하지 않았다.** 그래서 #3746 의 완료 기준 중 설치본 업데이트·재접속, 실제 모델 턴, 플랫폼별 결과는
완료로 표시하지 않는다. 시험할 때 실행 SHA, 패키지 버전, OS, 명령, 결과, 미검증 항목과 이유를 이 절에 남긴다.

## 10. 대체와 제거 (C10 #3747)

C01~C08 은 기존 공개 명령·API·프로토콜을 바꾸지 않고 넓혔다. 그래서 대체된 경로가 없고, 지금 지울 구형 경로도 없다.
새 필드는 모두 선택 값이다. 구형 요청은 변환 없이 같은 응용 서비스와 같은 검사를 지난다.

| 대상 | 대체 경로 | 호출자 | 제거 조건 | 상태 (2026-12-15) |
| --- | --- | --- | --- | --- |
| `goal/control` 의 키 없는 재전송 | `requestKey` (C02) | Desktop(선택), CLI #3722(기획은 `requestId`, 변경은 필수) | 없음. 키 없는 요청은 `revision` 검사로 계속 안전하다 | 유지 |
| 웹 thread `cwd` 의 대표 checkout 치환 | `execution_root` (C01) | Gateway 웹 작업 제출 | 이미 바꿨다. 이전 thread 는 저장된 `cwd` 를 그대로 쓴다 | 바꿈 |
| `history` 의 sequence 만 쓰는 cursor | `stream` 과 함께 쓰는 cursor (C03) | Desktop, CLI | 모든 클라이언트가 `stream` 을 비교한 뒤 문서에서 "sequence 만" 설명을 지운다 | 유지 |
| `src/core`, `NativeClientRuntime` 의 이름 | 1.5 절의 대조표 | 내부 | 커널로 옮긴 판단을 뺀 뒤 (plan 18 §5.9) | 유지 |
| TUI | Desktop·CLI (#3545) | 사용자 | #3545 의 대체 검증 | #3545 범위 |

- 원복: C02·C04·C06·C07 의 새 필드는 #3745 의 `schema` 검사로 보호된다 (8 절). #3745 이전 바이너리로 원복하면 새 필드를
  잃지만 목표의 기존 상태는 그대로다.
- 폐기된 요청의 거부 시험은 제거할 경로가 생길 때 그 PR 에 둔다.

## 11. 로그 조회 범위 (C11 #3748)

**D4 결정 (2026-12-16, 사용자): 기본은 실패 요약이다.** 요약으로 부족하면 조회할 때마다 권한을 확인하고, 같은 실패
시도에서 필요한 구간만 마스킹해 보여준다. 이유는 필요한 맥락만 주고 노출을 줄이는 것이다.

이 결정이 허용하지 않는 것은 다음과 같다. 원문 수집과 보존 기간의 확대, 외부 모델로 보내기, 새 조회 기능의 구현과
운영 활성화다. 이 셋은 각각 별도의 사용자 승인이 필요하다.

### 11.1 기록 종류별 책임

| 기록 | 소유자 | 저장 위치 | 연결 키 | 마스킹 | 보존·만료 | 복구·권한 판단에 쓰는가 |
| --- | --- | --- | --- | --- | --- | --- |
| 커널 판단 기록 | 저장소 커널 | `kernel_events` (저장소 authority DB) | `sequence`, `op_id`, `stream` | 명령 본문을 담지 않는다 (`fingerprint` 만) | 현재 정책 그대로 | 예 (C1~C5) |
| 목표 저널 | `GoalService` | home 의 `goals.db` | `goal.id`, `revision`, `plan_version`, `execution` | 목록 조회는 `guidance`·`advice`·실행 식별자를 빼고 내보낸다 | 목표가 남아 있는 동안 | 예 |
| 질문·승인·결정 | 커널, Issue Decision 원장 | authority DB | 결정 id, 권한 세대 | 질문 본문은 이벤트에 싣지 않는다 | 현재 정책 그대로 | 예 |
| 작업 증거의 영수증 | `TaskEvidenceService` | authority DB | 작업, 기준, `scope_id`, 시도, `event_id` | 본문을 담지 않는다. 해시와 크기만 남긴다 | 현재 정책 그대로 | 예 |
| 작업 증거의 봉인 파일 | `TaskEvidenceService` | 저장소 런타임 폴더의 `evidence/sealed` | 시도 ID, SHA-256 | 읽을 때 `sanitized_preview` 가 비밀값을 가린다 | 끝난 작업의 정리 대상은 30일 뒤부터다 | 아니오 |
| 구조화 trace | 진단 | trace 파일 | span | `trace_event_log` sanitizer | 진단 정책 (#2481 A10) | 아니오 |
| prompt log | app-server 대화 | authority DB `app_server_prompt_interactions` | thread, turn | 본문을 담는다 | 최근 100건, 7일 | 아니오 |
| 실행기 원문 출력 | 실행기 (Tunnel, 웹 호스트) | 실행기 쪽 | 요청 id, 턴 | 실행기 정책 | 실행기 정책 | 아니오 |

규칙:

- 원문 기록의 만료·누락은 실행 성공, 승인 소멸, 재실행 허가가 아니다. 복구는 위 표의 "예" 기록만 쓴다.
- 영수증의 수명을 원문 보존 기간에 묶지 않는다. 봉인 파일이 없어도 영수증의 실패 기록은 그대로 남는다.
- 결과를 다섯 가지로 구분한다: 미수집, 보존 만료, 기록 누락(`recorder.degraded`), 권한 거부, 정상 빈 결과.
- 조정 AI 에 질문을 보냈다는 이유로 다른 저장소의 로그 권한을 주지 않는다 (C07 의 프롬프트에는 로그가 없다).

### 11.2 권한 경계

| 단계 | 보이는 것 | 범위 | 상태 |
| --- | --- | --- | --- |
| 실패 요약 | 실패 단계, 시각, 종료 코드, 실패한 시험 이름, 근거 위치(`op_id`, 요청 id, PR·검사 링크), 다음 행동 | 조회 권한이 있는 저장소의 해당 시도 | 현재 허용 |
| 사람의 증거 미리 보기 | 16 KiB 이하의 봉인 파일 하나를 읽어 마스킹한 본문 | 식별자 7개가 현재 영수증과 모두 맞는 시도 하나 | 현재 허용 (`sanitized_preview`, Desktop) |
| 실패 구간 조회 | 같은 실패 시도에서 오류 전후의 마스킹한 구간 | 요청마다 권한을 확인한 시도 하나 | (제안) 구현 보류 |
| 조회 결과를 모델 입력에 넣기 | 실패 요약만 | 해당 시도 | 구간과 본문은 별도 승인 전에는 넣지 않는다 |

- 범위는 저절로 넓어지지 않는다. 같은 작업의 다른 시도, 다른 저장소, 전체 원문은 각각 새 요청과 새 권한 확인이 필요하다.
- 프로젝트에 저장소를 연결하거나 질문을 위임해도 로그 권한은 생기지 않는다.

### 11.3 비교한 선택지 (합성 사례: Desktop 통합 시험이 종료 코드 101 로 끝남)

| 선택지 | AI 가 보는 것 | 사례에서 생기는 일 | 결정 |
| --- | --- | --- | --- |
| A · 실패 요약만 | 11.2 의 실패 요약 | 실패한 시험 이름은 보이지만 오류 문구는 사람이 찾는다 | 기본값으로 채택 |
| B · 시도 전체 로그 | 해당 시도의 정제된 전체 출력 | 원인을 바로 찾을 수 있지만 관련 없는 출력도 간다 | 채택하지 않음 |
| C · 단계별 조회 | 실패 요약부터, 필요하면 오류 전후 구간 | 필요한 구간만 간다 | 같은 실패 시도 안으로 좁혀 채택. "같은 작업의 다른 시도" 단계는 뺐다 |

### 11.4 합성 검증

`tests/task_evidence/preview.rs` 의 `a_failed_attempt_never_shows_another_attempt_or_repository` 가 기존 미리 보기 경로로
다음을 확인한다. 실제 사용자 로그는 쓰지 않는다.

- 실패한 시도의 조회는 그 시도의 본문만 돌려주고 토큰을 가린다.
- 한 시도의 `event_id` 에 다른 시도의 해시를 넣으면 거부한다.
- 같은 식별자를 다른 저장소에서 쓰면 거부한다.
- 봉인 파일을 지우면 `Unavailable` 이다. 실패 영수증과 증거 개정 번호는 바뀌지 않는다.

### 11.5 후속 구현의 산출물과 인수 기준 (제안, 구현 보류)

구간 조회를 시작하려면 사용자의 구현 승인이 필요하다. 그때의 산출물은 하나다: `sanitized_preview` 옆의 구간 조회.

- 입력은 미리 보기와 같은 식별자와 구간이다. 경로, 임의 바이트 수, 다른 시도는 받지 않는다.
- 마스킹을 먼저 하고 구간을 자른다. 구간 경계에서 비밀값의 일부가 나오지 않는다.
- 구간 앞뒤에 생략이 있으면 표시한다. 미수집·만료·누락·권한 거부·빈 결과를 서로 다른 답으로 돌려준다.
- 파일, 미리 보기, 오류 문구, 모델 입력의 각 경계에서 합성 비밀값의 회귀 시험을 둔다.
- 재사용: `secret_spans` 마스킹, `trace_event_log` sanitizer, #2481 A10 로컬 진단, #3664 작업·시도 식별, #3665 필터 조회,
  #3723 CLI 운영 명령. 새 로그 저장소는 만들지 않는다.

미결 범위는 셋이다: 원문 수집과 보존 기간, 외부 모델 전송, 실행기(Tunnel)의 원문 출력 조회.
