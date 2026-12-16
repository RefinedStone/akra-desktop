# 43. dot 위임 백엔드: 병렬로 나눈 일을 dot 의 subagent 에 맡기기

상태: **Proposed**. 현재 제품 동작을 설명하지 않는다. · 기준일: 2026-12-16 (Asia/Seoul) ·
기준 커밋: `d78d4ccad` (`origin/dev`) ·
관련: [plan 29 위임 실행](29-akra-delegated-execution.md), [plan 37 ChatGPT thread PoC](37-chatgpt-thread-mirror-poc.md),
[plan 38 원격 tool host](38-remote-tool-host.md), [plan 40 목표 실행](40-goal-orchestration.md),
[dots 통합 설계](17-akra-desktop/reference/dots-integration.md), [결정 D-13, D-19](17-akra-desktop/03-decisions.md)

## 한 줄 요약

plan 29 위임에 백엔드 종류 `dot_room` 하나를 더한다. Akra 는 dot 의 메시지 방에 작업 봉투를 보낸다. dot 은 일을 병렬
하위 작업으로 나누어 subagent 에 맡기고, 결과를 표식 블록 하나로 돌려준다. 보내기, 실시간 상태, 방 읽기는 이미 있는
dots 코드를 쓴다. 장부, 경로, 대체, 소비자는 바꾸지 않는다. 시도마다 계정 사용량의 변화를 재고, 같은 버킷에서 잰 값이
사용자가 정한 상한을 넘으면 경로에서 이 백엔드를 내린다.

## 1. 사용자가 원하는 것 (요청 2026-12-16)

- ChatGPT Chat 의 사용량이 Codex 사용량과 합쳐졌다. 그래서 plan 37 PoC 의 처음 동기("Chat 한도만 쓴다")가 없어졌다
  ([plan 37 §3](37-chatgpt-thread-mirror-poc.md#3-전제-점검-사용-한도), [게이트 1](37-chatgpt-thread-mirror-poc.md#11-게이트와-중단-기준)).
- dot 에 병렬로 나눌 수 있는 일을 지시하면 dot 이 subagent 를 띄운다. 지시에서 subagent 의 모델과 effort 를 고를 수 있다
  (사용자 관찰 2026-12-15: 병렬로 나눌 수 있을 때만 subagent 가 떴다. 모델 예: astra 6.3, effort `high` 또는 `xhigh`).
- 이것으로 PoC 의 기능을 전환한다: "다른 실행 엔진에 일을 맡기고 결과를 Akra 에서 받는다".
- 사용자 결정 (2026-12-16): M0 에 사용량 실측 항목을 두지 않는다. 사용량은 운영 중에 계량 가드(§5.5)가 본다.

## 2. 범위

### 2.1 목표

1. plan 29 의 백엔드 종류에 `dot_room` 을 더한다. 기본 꺼짐이다.
2. 작업 봉투(§5.3)로 dot 이 일을 병렬 하위 작업으로 나누게 한다. subagent 의 모델과 effort 는 정책 파일의 값이다.
3. 시도마다 계정 사용량의 변화를 장부에 적는다. 잴 수 없으면 `unknown` 이다. 상한을 넘으면 회로를 연다 (§5.5).
4. 조건부: plan 40 목표 실행의 두 번째 실행 대상이 된다 (§8.3).

### 2.2 하지 않는 것

- dot 만들기, 지우기, 멈춤 ([dots 통합 설계](17-akra-desktop/reference/dots-integration.md) D3). 사용자가 공식 앱에서 만든
  dot 하나를 쓴다.
- dot 을 여러 개 만들어 동시 처리를 늘리는 것.
- PR 자동 리뷰 경로. `pr_review` 는 방어 격리를 요구한다 (`src/domain/delegation/policy.rs` 의
  `requires_defensive_isolation`). dot 은 connector 와 클라우드 컴퓨터를 가지므로 격리를 보장하지 못한다.
- 이슈 판정과 이슈 초안 검토. 정책이 Codex 만 허용한다 (`issue assessment requires Codex`).
- 신원이나 기기 증명의 우회. 연결 조건은 지금의 dots 연결과 같다.
- plan 37 코드의 제거. Q-43-4 뒤에 정한다.

## 3. 지금 있는 것 (`d78d4ccad` 에서 확인)

| 부품 | 위치 | 이 설계에서 쓰는 곳 |
| --- | --- | --- |
| dot 목록, 방 메시지 읽기, 실시간 상태, 방에 보내기 | `DotsPort` (`src/application/port/outbound/dots_port.rs`), `cloud_dots.rs`, `cloud_dots_live.rs`, Gateway `dots.rs` | health, dispatch, observe, collect |
| 클라우드 app-server 다리 | `src/adapter/outbound/app_server/cloud_upstream.rs` (`/host/cloud`) | dot 작업 thread 와 subagent thread 읽기 |
| 위임 계약 | `AgentBackendPort` (`src/application/port/outbound/agent_backend_port.rs`) | adapter 하나 |
| 백엔드 종류와 정책 | `src/domain/delegation/policy.rs` (`chatgpt_chat`, `codex_thread`, `openai_text`) | 종류 이름 하나, 저장소 켜기 규칙 |
| 백엔드 고르기와 회로 | Gateway `delegation.rs` 의 `advance`, `circuits` | 종류별 갈래 하나 |
| 계정 사용량 읽기 | `codex_thread/account_limits.rs` (`account/rateLimits/read`, 창별 `used_percent`) | 계량 가드 |
| 목표 실행 port | `GoalExecutionPort`, `GoalObservationPort` (`goal_orchestration_port.rs`) | 조건부 두 번째 어댑터 |

지금 없는 것:

- `send_room_message` 는 보낼 때마다 새 UUID 를 `request_id` 로 만든다 (`cloud_dots.rs` 의 `new_request_id`). 성공 응답의
  본문은 버린다. 위임은 시도 id 로 만든 값을 보내고, 응답의 `request_id` 를 읽어야 한다. 그래야 응답을 잃었을 때 같은 요청을
  알아볼 수 있다.
- dot 의 thread 목록(`GET /tbo/{id}/threads`) 읽기는 실계정으로 확인했지만 port 메서드가 없다.
- 실시간 상태의 `working` 은 방 안의 thread 가 하나라도 일하면 참이다 (`cloud_dots_live.rs`). 작업 하나의 상태가 아니다.
- 위임 장부는 경로를 제출할 때 저장한다 (`sqlite_delegation_store.rs` 의 `delegation_route`). 계정 지문은 선택한 대화 URL 이 있을
  때만 남긴다 (Gateway `kernel.rs`). 그래서 지금의 경로를 그대로 쓰면, 기다리는 동안 끈 설정이나 바꾼 계정이 보내기에 반영되지
  않는다.
- 사용량 읽기(`account_limits.rs` 의 `select_bucket`)는 `codex` 버킷만 고른다.
- 계정을 읽는 자리가 둘이다. 위임의 계정 조회는 `chats_auth_path()` 를 쓴다 (`production.rs` 의 `build_delegations`). 이 경로는
  `AKRA_CHATS_CODEX_HOME` 이 있으면 다른 `auth.json` 을 쓴다. dots 는 `codex_auth_path()` 를 쓰고 (`build_dots`), 요청마다
  자격 증명을 다시 읽는다 (`cloud_dots.rs` 의 `load_credentials`). 그래서 두 계정은 다를 수 있다.
- 위임 장부는 runtime 폴더마다 `delegations.sqlite3` 하나이다. 동시 개수, 하루 상한, 회로는 그 장부 안에서만 센다. 여러 저장소가
  같은 dot 을 쓰면 서로의 작업을 보지 못한다.

## 4. PoC 에서 바뀌는 것

| 층 | plan 37 PoC | `dot_room` |
| --- | --- | --- |
| 모델 실행 | ChatGPT 웹 페이지 | dot (클라우드)과 subagent |
| 보내기 | 페이지 입력 (CDP, B1–B6) | REST 메시지 방 POST (`akra/dots/send` 의 경로) |
| 진행 관찰 | DOM, bearer 대화 기록 읽기 | 실시간 상태 WebSocket, 방 메시지 읽기 |
| thread 표시 | shim 이 다시 만든다 | dot 의 작업 thread 가 이미 app-server 형식이다 (cloud host) |
| 로컬 도구 | tunnel (plan 38) | M0-3 의 결과로 정한다 |
| 유지 비용 | ChatGPT DOM 변경 대응, 월 1–3일 (plan 37 §10) | 비공개 API 경로 변경 대응 (dots 와 같다) |

그대로 쓰는 것: plan 29 장부·경로·대체, plan 40 의 판단(S0), plan 38 의 tool host (조건부).

## 5. 구조

### 5.1 구성 요소

```text
 기능 (일반 위임, 목표 작업) ─▶ 위임 kernel (경로, 장부, 회로, 계량 가드) ─▶ dot_room adapter
                                                                          ├─ DotsPort: send / watch / messages / threads
                                                                          ├─ cloud host: 작업 thread, subagent thread 읽기
                                                                          └─ 계정 사용량 읽기 (로컬 app-server)
```

### 5.2 `AgentBackendPort` 대응

| 메서드 | `dot_room` 의 일 |
| --- | --- |
| `capabilities` | `defensive_isolation = false` |
| `health` | `list_dots` 가 성공한다. 정책이 정한 dot 이 `active` 이고 `paused = false` 이며 메시지 방이 있다. dots 가 보낼 때 쓰는 자격 증명의 계정이 작업에 묶은 계정과 같다 (§5.4.1) |
| `dispatch` | 먼저 결속을 다시 확인한다 (§5.4.1). 방이 일하는 중이 아닐 때만 보낸다. `request_id` 는 시도 id 로 만든다. 봉투(§5.3)를 보낸다. 응답 본문의 `request_id` 가 보낸 값과 같을 때만 `host_acknowledged` 이다. 응답에서 id 를 확인하지 못하면 `send_uncertain` 으로 두고 방 읽기로 확인한다 |
| `observe` | 방 메시지를 다시 읽고 §5.2.1 의 규칙으로 판정한다. 방 메시지에 내 봉투가 보이면 `message_observed` 이다. 보낸 뒤 dot 이 쓴 메시지가 있으면 `progress_observed` 이다. live 상태는 "지금 다시 읽어라"는 신호로만 쓴다 |
| `collect` | §5.2.1 로 받아들인 결과 메시지의 블록 본문이다. 받아들인 메시지가 없으면 "모름"이다. 성공으로 꾸미지 않는다 |
| `stop` | 처음에는 지원하지 않는다. 뒤에 cloud host 의 `thread/stop` 을 쓸 수 있다 (실계정 쓰기, 허락 필요) |

- 보낸 뒤 응답을 잃으면 다시 보내지 않는다. 방을 읽어 확인한다 (plan 29 원칙 5).
- 결과는 자료이다. 지시문으로 실행하지 않는다 (plan 29 원칙 7).

#### 5.2.1 결과를 받아들이는 규칙

live 상태의 `working → idle` 은 완료의 근거가 아니다. `working` 은 방 전체의 값이다. 다른 대화가 끝나도 같은 전이가 생기고,
다시 연결하는 동안 전이를 놓칠 수 있다. 봉투 본문에도 결과 형식의 예시가 들어 있다. 그래서 결과는 메시지로만 정한다.

결과 메시지는 다음을 모두 만족하는 메시지 하나이다.

1. 이 시도의 봉투를 보낸 뒤에 생겼다.
2. 작성자가 대상 dot 이다 (`from_dot`, 방 구성원 id 로 가린다). 사람의 메시지 안에 인용된 블록은 결과가 아니다.
3. 블록의 `job` 과 `attempt` 가 이 시도의 값과 정확히 같다.
4. 이 조건을 만족하는 메시지가 하나뿐이다.

- 받아들인 메시지의 id 를 장부에 고정한다. 그 뒤의 `collect` 와 재시작은 이 id 의 메시지만 읽는다.
- 조건을 만족하는 메시지가 둘 이상이거나, 작성자나 연결을 가리지 못하면 보류한다 (`awaiting_human`).
- 방 읽기는 최근 30개이다. 보낸 뒤의 메시지가 30개를 넘어 봉투가 보이지 않으면 보류한다.
- `observe` 는 마감 시각마다 방을 다시 읽는다. 그래서 전이를 놓친 재연결도 결과를 잃지 않는다.
- 시험 (P1): 사람 메시지 안의 인용 블록, 무관한 턴의 `working → idle`, 전이를 놓친 재연결, 같은 시도의 결과 두 개.

### 5.3 작업 봉투

봉투는 dot 에게 보내는 글 하나이다. 다음을 담는다.

1. 작업 표식: 작업 id 와 시도 id.
2. 분할 지시: 일을 서로 독립인 하위 작업 2개 이상으로 나누고, 각 하위 작업을 subagent 에 맡긴다. dot 은 일을 직접 하지
   않는다. subagent 는 병렬로 나눌 수 있을 때만 뜨므로 하위 작업은 항상 2개 이상이다.
3. subagent 설정: 모델과 effort. 값은 정책 파일의 `[backend.dot_room]` 에 둔다. 코드에 쓰지 않는다.
4. 결과 형식: `<akra-result job="…" attempt="…">…</akra-result>` 블록 하나. 봉투에 이 예시가 있으므로 블록만으로는 결과가
   아니다 (§5.2.1).

봉투의 문장은 M0-1 에서 정한다. 사용자가 실제로 쓴 지시문에서 시작한다 (Q-43-1).

### 5.4 정책

- `policy.rs` 의 허용 종류에 `dot_room` 을 더한다. 사용자 정책의 기본값은 꺼짐이다.
- **저장소 켜기가 필요하다 (새 규칙).** 지금은 사용자가 켠 백엔드를 저장소가 끄기만 한다. `dot_room` 은 저장소의 내용을
  클라우드로 보내므로, 사용자가 켜고 저장소 정책 파일도 켜야 경로에 들어간다 (plan 29 원칙 8).
- `tool_access` 는 `none` 이다. 이 값은 Akra 쪽 로컬 도구를 뜻한다. dot 이 클라우드에서 쓰는 도구는 이 값이 막지 않는다.
- 세션: dot 의 메시지 방은 하나이다. "새 세션"은 새 봉투를 뜻한다. 앞 작업의 맥락이 dot 에 남을 수 있다 (§10).
- 예산: `max_running = 1` (dot 하나는 한 번에 일 하나). `max_started_per_day` 기본값은 5 (제안).
- **작업공간 하나만 (P1 의 규칙).** 장부는 저장소마다 따로이므로 (§3), 동시 1개, 하루 상한, 회로를 여러 저장소에 걸쳐 지킬 수
  없다. 그래서 사용자 정책의 `[backend.dot_room]` 에 허용 작업공간 하나를 적는다 (`workspace`). 다른 작업공간의 경로에서는
  `dot_room` 을 거절한다. 여러 저장소가 필요해지면 계정, dot, 방 단위의 공통 예약, 상한, 회로를 Akra home 에 둔다 (제안, 그때
  설계한다).
- 정책 값 (제안): `dot` (dot id), `workspace`, `subagent_model`, `subagent_effort`, `usage_ceiling_percent`.

#### 5.4.1 제출 때 결속하고 보내기 전에 다시 확인한다

지금의 장부는 제출 때의 경로를 쓰고, 계정 지문은 선택 URL 이 있을 때만 남긴다 (§3). 이것을 그대로 쓰면, 작업이 줄에서
기다리는 동안 사용자가 끄거나 계정을 바꾸어도 제출 때의 설정으로 클라우드에 보낸다. 그래서 `dot_room` 은 다음을 지킨다.

- 제출할 때 계정 지문, dot id, 메시지 방 id, 저장소 작업공간을 작업에 묶는다. 계정 지문은 선택 URL 과 상관없이 항상 남긴다.
  계정은 dots 가 보낼 때 쓰는 자격 증명(`codex_auth_path()`)의 계정이다. 위임의 Chat 계정 조회(`chats_auth_path()`)를 쓰지 않는다.
- 클라우드로 보내기 바로 전에 다시 확인한다: 그 보내기 요청에 쓸 자격 증명을 읽고, 그 계정이 묶은 계정과 같다, 사용자
  정책과 저장소 정책이 지금도 `dot_room` 을 켠다, 정책의 dot, 방, 허용 작업공간이 묶은 값과 같다.
- 하나라도 다르면 보내지 않는다. 작업은 `awaiting_human` 이 되고 이유를 남긴다 (예: `dot_backend_disabled`, `dot_account_mismatch`,
  `dot_binding_changed`).
- 검사와 보내기는 같은 자격 증명 값을 쓴다. 검사한 뒤 파일을 다시 읽어 보내지 않는다.
- P1 통과 조건 (가짜 백엔드 시험):
  - 기다리는 작업이 있을 때 끄기나 계정 전환을 하면 보내기가 0건이다.
  - Chat 계정은 그대로이고 dots 계정만 바뀌면 보내기가 0건이다.
  - 두 작업공간에서 동시에 내면 실제 보내기는 1건이고, 상한을 넘은 보내기는 0건이다.

### 5.5 계량 가드

- 보내기 바로 전과 결과를 받아들인 바로 뒤에 로컬 app-server 의 `account/rateLimits/read` 를 부른다.
- 이 값은 dot 의 사용량 자체가 아니다. 지금의 읽기는 `codex` 버킷만 고른다. dot 의 사용이 다른 버킷에 잡히거나 늦게 잡히면,
  차이 0 이나 작은 값은 아무것도 증명하지 않는다. 그래서 이 값은 "계정 사용량 변화 신호"로만 기록하고 표시한다.
- 차이는 다음이 모두 같을 때만 숫자로 적는다: 계정, 버킷(`limitId`), 창(창의 종류와 `resetsAt`). 하나라도 다르거나 읽지
  못하면 `unknown` 이다. 창이 그 사이에 초기화되면 단순 차이는 실제보다 작거나 음수이므로 `unknown` 으로 둔다.
- 숫자로 적은 마지막 두 시도가 모두 `usage_ceiling_percent` 를 넘으면 `dot_room` 회로를 24시간 연다. 주의 항목 하나를 만든다.
  그동안 작업은 경로의 다음 백엔드로 간다. `unknown` 은 넘음으로도, 넘지 않음으로도 세지 않는다.
- 하루 상한(`max_started_per_day`)은 이 가드와 상관없이 항상 적용한다.
- 한계: 값의 단위는 1 퍼센트 포인트이다. 작은 사용은 보이지 않는다. 같은 시간의 다른 사용(사용자의 Codex 대화 등)도 차이에
  들어간다. 다른 버킷의 사용은 보이지 않는다. 그래서 이 가드는 같은 버킷에 보이는 변화만 잡는다.

## 6. M0 측정 게이트

제품 코드를 만들기 전에 잰다. 보내기는 실계정 쓰기이므로 매번 사용자가 허락한다 (D-19).
결과의 원문은 저장소 밖 기록에 둔다. 이 문서에는 통과 여부만 적는다.

측정 경로:

- M0-1, M0-2, M0-3, M0-5 는 지금의 Gateway 명령(`akra/dots/send`, `akra/dots/messages`, `akra/dots/watch`)과 cloud host
  읽기로 잰다.
- M0-4 는 지금의 경로로 잴 수 없다. `send_room_message` 가 매번 새 id 를 만들고 응답 본문을 버리기 때문이다 (§3). 그래서
  M0 에 시험 전용 경로 하나를 둔다: `cloud_dots.rs` 의 `#[ignore]` 실계정 시험이다. 이 시험은 정한 `request_id` 로 보내고, 응답
  본문과 방 메시지를 읽는다. 지금의 `cloud_upstream::tests::live_*` 와 같은 방식이다. 제품 경로는 바꾸지 않는다.

| # | 확인할 것 | 방법 | 통과 기준 |
| --- | --- | --- | --- |
| M0-1 병렬 실행 | 봉투가 subagent 를 병렬로 띄우는가. 모델의 정확한 이름도 cloud host 의 `model/list` 로 확인한다 | 같은 봉투를 10번 보낸다. 회차마다 새 시도 id 를 쓴다 | 10번 중 9번 이상 성공. 성공 1회는 다음을 모두 만족한다: 그 시도에 속한 서로 다른 하위 작업 2개 이상이 있다, 그 실행 시간이 겹친다, 각 하위 작업의 실제 모델과 effort 가 지정한 값이다. 하위 작업 1개만 돌았거나 차례로 돌았으면 성공이 아니다. 시각이나 모델을 읽지 못한 회차는 "확인 안 됨"이고 성공으로 세지 않는다 |
| M0-2 보임 | Akra 가 subagent thread 와 그 모델, effort, 실행 시각을 읽는가 | `GET /tbo/{id}/threads`, cloud host `thread/read`, `thread/turns/list` | 시도와 subagent thread 를 이을 수 있고, 모델, effort, 시작과 끝 시각을 읽을 수 있다. M0-1 의 판정은 이 읽기를 쓴다 |
| M0-3 작업 자리 | subagent 가 무엇에 접근하는가 | (i) 공개 GitHub 저장소 읽기, (ii) tunnel connector 부르기, (iii) PR 만들기 | 결과로 소비자 범위를 정한다 (§8.3) |
| M0-4 멱등 | 같은 `request_id` 를 두 번 보내면 메시지가 하나만 생기는가 | 시험 전용 경로로 같은 id 를 2번, 다른 id 를 1번(대조군) 보낸다 | 같은 id 2번은 방에 남는 메시지(메시지 id 기준) 1건이다. 다른 id 는 새 메시지 1건이다. 각 응답 본문에 보낸 `request_id` 가 있는지는 따로 기록한다 (아래) |
| M0-5 동시성 | dot 이 일하는 중에 보낸 메시지가 진행 중인 일에 섞이는가 | live 상태가 `working` 일 때 보낸다 | 결과로 `dispatch` 의 대기 규칙을 정한다 |

- 하나라도 통과하지 못하면 P1 을 시작하지 않는다. plan 37 은 동결 상태로 둔다.
- M0-4 에서 응답 본문의 `request_id` 를 확인하지 못하면, P1 은 응답을 `host_acknowledged` 로 적지 않는다. 그때 응답을 잃은
  보내기는 항상 "모름"이 되고, 사람이 방을 보고 정한다.

## 7. 조각과 견적

가정: 1인과 AI 에이전트. 시험, 리뷰, CI 를 포함한다. 실계정 확인의 대기 시간은 뺀다. 숫자는 추정이다.

| 조각 | 내용 | 실계정 | 작업일 | 선행 |
| --- | --- | --- | --- | --- |
| M0 | §6 측정과 M0-4 의 시험 전용 경로 | 보내기, 매번 허락 | 1–1.5 | - |
| P1 | `dot_room` adapter, 가짜 백엔드, 정책 종류, 저장소 켜기 규칙, 작업공간 하나 규칙 (§5.4), 제출 결속과 보내기 전 재확인 (§5.4.1, `retry_delegation` 도 거친다), 결과 수락 규칙 (§5.2.1), `DotsPort` 에 `request_id` 인자, 응답 읽기. 기본 꺼짐. 제품의 `threads` 읽기는 하지 않는다 (시안 A 는 하위 작업을 보이지 않는다) | 없음 | 4–6 | M0 |
| P2 | 계량 가드: 같은 계정·버킷·창일 때만 차이 기록, 나머지 `unknown`, 회로, 주의 항목 | 없음 | 1–2 | P1 |
| P3 | 첫 소비자: 일반 위임 (D6 의 `akra kernel delegation submit_delegation`, Desktop 위임). 이 저장소 하나에서 켠다. 시안 A 를 제품으로 옮긴다 (§13 의 core 범위 표): 위임에 보낸 대화를 남기고 그 대화로 읽기, 대화 위의 dot 줄, 대화 끝의 카드, "결과로 이어서 대화하기", "다시 맡기기". S4 의 패널 코드를 지우거나 이 화면으로 바꾼다 | 허락 1번 | 2–3 | P2 |
| P4 (조건부) | plan 40 목표 작업의 실행 어댑터. M0-3 의 결과로 tunnel 또는 클라우드 PR 로 간다 | 허락 | 5–8 | P3, M0-3 |
| P5 (하지 않음) | Desktop 위임 카드에서 subagent thread 를 읽기 전용으로 연다. 시안 A 는 하위 작업을 보이지 않으므로 하지 않는다. 다시 하려면 새 시안 비교부터 한다 | 없음 | - | - |

- 화면은 먼저 정했다 (plan 44 S9): 사람이 §13 의 시안 셋 중 A (대화 카드) 를 골랐다. 이 표는 A 의 core 범위 표에 맞춘
  것이다: P1 에서 제품의 `threads` 읽기를 뺐고, P3 에 A 의 화면을 더했고, P5 는 하지 않는다. 시나리오의 답은 P1 – P3 이 보낼
  답을 제안하는 모양이다.
- 모든 조각은 kernel 시뮬레이션 시험을 통과한다. 시험은 가짜 백엔드와 가짜 시계를 쓴다. 모델 턴이 없다 (D-13).
- 비교: plan 37 의 B–D 남은 견적은 23–54일이고, DOM 대응이 월 1–3일 더 든다. 이 계획은 P1–P3 이 7–11일, P4 를 넣으면
  12–19일이다.

## 8. 다른 계획과의 관계

### 8.1 plan 37

- 동결을 제안한다 (Q-43-4). 근거는 plan 37 §11 게이트 1 의 규칙이다: 한도를 공유하면 B 이후는 "ChatGPT 전용 모델이나
  기능이 필요한가"로만 정한다.
- 코드는 기본 꺼짐 상태로 둔다. 제거(plan 37 §9, 0.5–1일)는 M0 뒤에 정한다.
- 브라우저 강화(B0, B2–B6, B8, B9, C1)는 plan 37 §9 대로 위임에 남는다.

### 8.2 plan 38

- M0-3 (ii)가 통과하면 tool host 선택을 `dot_room` 에도 적용한다. 이 경우 엔진만 페이지 driver 에서 dot 메시지 방으로 바뀐다.
  tunnel, 장부, 목표 실행은 그대로 쓴다.
- 통과하지 못하면 plan 38 은 plan 37 과 같이 동결 후보이다.

### 8.3 plan 40

- 실행 백엔드 표(plan 40 "실행 백엔드 계약과 인계")에 `dot_room` 열을 더한다. "자동 대체 경로는 없다" 규칙은 그대로이다.
- `ExecutionTarget` 대응 (제안): `account_id` = 로그인 계정, `profile_id` = dot id, `thread_id` = dot 작업 thread,
  `conversation_id` = 메시지 방 id, `tool_host_id` 와 `connector_id` = M0-3 (ii)가 통과할 때의 tunnel.
- M0-3 의 결과에 따른 소비자 범위:

| M0-3 결과 | 맡길 수 있는 일 |
| --- | --- |
| (i)만 | 읽기 전용 일 (조사, 분석, 설계 검토) |
| (i)와 (iii) | 클라우드에서 만든 PR. Akra 는 PR 과 CI 를 검증 근거로 읽는다 |
| (ii) | 이 컴퓨터의 파일과 셸 (plan 38 의 tool host) |

## 9. 안전

- 실계정 쓰기는 D-19 를 따른다. M0 은 보내기마다 허락한다. P3 부터의 상시 허락 범위는 Q-43-2 에서 정한다.
- 토큰은 지금의 dots 경로로 얻는다. 로그, 진단, 장부에 넣지 않는다.
- 이 백엔드로 갈 수 있는 저장소는 사용자와 저장소 정책이 모두 켠 것뿐이다 (§5.4).
- 켜기와 즉시 끄기는 정책 파일 하나이다. 끄기는 이미 줄에 있는 작업에도 적용된다 (보내기 바로 전의 재확인, §5.4.1).

## 10. 위험

| 위험 | 영향 | 대응 |
| --- | --- | --- |
| 서비스의 사용량 규칙이 바뀐다 | plan 37 과 같이 비용 이점이 사라질 수 있다 | 계량 가드는 같은 버킷에 보이는 변화만 잡는다 (§5.5). 하루 상한이 따로 지킨다. 이점을 비용에만 두지 않는다: 이 컴퓨터의 부하가 없고, 병렬로 돌고, 이 컴퓨터가 꺼져도 진행한다 |
| 계정 제재 | 자동으로 반복해 보내는 것이 신호가 될 수 있다 | 하루 상한, 동시 1개, dot 하나, 기본 꺼짐. 사용자가 위험을 알고 켠다 |
| 비공개 API 변경 | 보내기나 관찰이 깨진다 | dots 와 같다. 공식 앱 버전이 바뀌면 다시 확인한다 |
| dot 이 봉투를 따르지 않는다 (직접 일함, 다른 모델) | 결과의 질과 사용량이 달라진다 | M0-1, M0-2 의 확인 (하위 작업별 모델, effort, 겹친 실행 시간). 계량 가드 |
| 맥락이 섞인다 | 앞 작업의 내용이 다음 결과에 들어간다 | 봉투가 작업을 독립으로 선언한다. 결과는 자료로만 쓴다. 완전히 막지는 못한다 |
| 결과를 잘못 받아들인다 (다른 대화의 끝, 인용된 블록, 같은 시도의 결과 두 개) | 틀린 결과가 성공으로 기록된다 | 메시지로만 정한다: 보낸 뒤, dot 작성, job·attempt 일치, 하나뿐 (§5.2.1). 아니면 보류한다 |
| 결과 표식이 없다 | 결과를 모은다고 할 수 없다 | `collect` 가 "모름"을 준다. 다시 보내지 않는다. 사람이 방을 본다 |
| 기다리는 동안 설정이나 계정이 바뀐다 | 끈 백엔드나 다른 계정으로 보낸다 | 제출 때 결속, 보내기 바로 전에 보내기와 같은 자격 증명으로 재확인 (§5.4.1) |
| 여러 저장소가 같은 dot 을 쓴다 | 동시 1개, 하루 상한, 회로가 깨진다 | P1 은 작업공간 하나만 허용한다 (§5.4) |
| 내용 반출 | 저장소 내용이 클라우드로 간다 | 저장소 켜기 규칙 (§5.4) |

## 11. 결정

| 번호 | 질문 | 상태 |
| --- | --- | --- |
| Q-43-1 | M0 봉투의 시작점 | **미결.** 권장: 사용자가 2026-12-15 에 실제로 쓴 지시문에서 시작한다. 사용자가 그 지시문을 준다 |
| Q-43-2 | D-19 의 "실계정 쓰기는 매번 허락"을 위임 백엔드에 어떻게 적용하나 | **미결.** 권장: M0 은 매번 허락. P3 부터 "켠 저장소, 하루 5건"의 상시 허락 |
| Q-43-3 | PR 자동 리뷰를 `dot_room` 에서 하나 | **미결.** 권장: 하지 않는다. `pr_review` 의 방어 격리 요구를 바꾸지 않는다 |
| Q-43-4 | plan 37 의 처분 | **미결.** 권장: 동결. 제거는 M0 뒤에 정한다 |
| Q-43-5 | `usage_ceiling_percent` 의 기본값 | **미결.** 권장: 2 |
| Q-43-6 | M0 에 사용량 실측을 두나 | **결정 (2026-12-16, 사용자).** 두지 않는다. 운영 중의 계량 가드가 본다 |

## 12. 확인하지 않은 것

이 설계를 쓰는 동안 실계정 요청은 보내지 않았다. 다음은 모두 M0 에서 확인한다.

- subagent 를 띄우는 지시의 조건과 모델 이름.
- `GET /tbo/{id}/threads` 가 subagent thread 를 보여 주는지, thread 에 모델, effort, 실행 시각이 있는지.
- 서비스가 같은 `request_id` 를 하나의 메시지로 다루는지. 응답 본문에 `request_id` 가 있는지 (지금의 코드는 응답을 버린다).
- dot 의 사용이 계정 사용량의 어느 버킷에 잡히는지, 언제 잡히는지. 이것은 M0 에서 재지 않는다 (Q-43-6). 계량 가드는 `unknown` 을
  허용하는 모양으로 만든다.
- dot 이 일하는 중에 온 메시지를 어떻게 다루는지 (진행 중인 일에 넣는지, 줄 세우는지).
- subagent 가 사용자의 connector(tunnel 포함)를 쓸 수 있는지.

## 13. 사용자 화면

plan 44 의 규칙으로 쓴다 (plan 44 S9). 기존 앱은 실제 코드로 그리고, 바뀌는 곳만 시안으로 그린다. 시안을 고르면 그 시안이
§7 의 조각 범위를 정한다. S4 의 화면(지금 위임 패널에 값을 넣은 것)은 시안이 아니었다
([plan 44 §7.1](44-plan-screen-scenarios.md#71-s4-구현됨-시안-없는-첫-적용과-교훈)).

사용자의 질문:

- 맡긴 일이 잘 가고 있는가?
- dot 이 일을 어떻게 나누었고, 무엇이 끝났는가?
- 계정 사용량을 얼마나 썼는가?
- 내가 확인하거나 할 일이 있는가?

들어가는 길 (세 시안이 같이 쓴다. 화면 모양과 따로 정한다): ChatGPT 위임은 꺼져 있고 dot 은 준비되어 있다. 지금은 위임
패널이 ChatGPT 위임이 켜져 있을 때만 보이므로 이 사용자는 위임에 들어갈 곳이 없다. 시안의 길: dot 이 준비되면 열린 대화
위에 dot 줄(`dot · akra-worker 준비됨`, "이 대화의 일을 dot 에 맡기기")이 보인다. 누르면 그 대화의 마지막 요청을 작업 봉투로
보낸다. 계정이 다르면 dot 줄이 `dot · 계정이 다름` 이다.

시나리오: `desktop/scenarios/43-dot-delegation/scenario.ts` ([plan 44](44-plan-screen-scenarios.md)). 단계는 `start` (맡기기
전), `sent`, `parallel`, `result`, `account-mismatch` 이다. 단계의 값은 같은 폴더의 `core.ts` 이고, 답은 이 계획이 제안하는
모양이다. 실제 kernel 은 아직 보내지 않는다.

### 시안

| id | 사용자가 보는 것 | 답하는 질문 | core 가 지원할 것 (§7) |
| --- | --- | --- | --- |
| A · 대화 카드 | 맡긴 일이 그 대화의 끝에 카드로 붙는다. 카드는 "dot 이 일하는 중", "결과 도착", "확인 필요" 로 바뀌고, 결과 글과 사용량 변화가 그 자리에 온다. 하위 작업은 보이지 않는다 | 잘 가는가, 사용량, 할 일. "어떻게 나누었는가" 에는 답하지 않는다 | 위임 상태, 결과 글, 사용량 변화 (P1 – P3). 화면은 하위 작업 목록과 P5 를 쓰지 않는다. M0-2 는 M0-1 판정에 쓰므로 "검증에만 씀" 으로 남는다. core 가 가장 작다 |
| B · 보드 | 본문이 "맡긴 일" 보드가 된다: 진행 중, 결과 도착, 내 확인 필요. 아래에 일 하나의 하위 작업(모델 · effort, 상태, 시각)이 표로 보인다 | 네 질문 모두. 대화 화면을 떠나서 본다 | A 에 더해 하위 작업 목록과 그 모델, effort, 시각 (M0-2 통과, P1 의 `threads` 읽기). 맡긴 일이 여럿일 때의 목록. 하위 작업을 여는 것은 P5 |
| C · 타임라인 | 옆 패널에서 일 하나의 과정을 시간 순서로 본다: 보냄, 받음, 하위 작업마다 시작과 끝, 결과 도착 | 네 질문 모두. 대화를 보면서 같이 본다 | B 의 값에 더해, 시각이 있는 이벤트 기록. 지금의 관찰 기록(받음, 진행, 완료)으로는 하위 작업의 시작과 끝을 기록하지 않으므로 관찰 기록을 늘린다 |

고른 시안 A 의 그림 (`result` 단계). B 와 C 의 그림과 코드는 고른 뒤에 지웠다. 비교한 그림은 PR #3808 에 남아 있다.

![시안 A: 대화 끝의 카드에 결과 글과 계정 사용량 변화가 보인다](screens/43-dot-delegation-A.png)

고른 시안: A

고른 근거: [PR #3808 의 선택 댓글](https://github.com/RefinedStone/akra-desktop/pull/3808#issuecomment-7763414297). 사람이 길 A 에서 세
시안의 흐름을 직접 눌러 본 뒤 A 로 정했다. 따로 적은 이유는 없다.

### core 범위

시안 A 의 화면 요소마다 core 가 줄 값이나 동작이다. §7 의 조각은 이 표에 맞춘다.

| 화면 요소 | core 가 줄 값이나 동작 | 조각 |
| --- | --- | --- |
| 들어가는 길: 대화 위의 dot 줄 | `delegation_backends` 의 `dot_room` 상태, dot 이름, 계정 일치. ChatGPT 위임이 꺼져 있어도 dot 이 준비되면 Desktop 이 위임에 들어간다 | P1 (상태), P3 (Desktop) |
| "이 대화의 일을 dot 에 맡기기" | 대화의 마지막 요청으로 `submit_delegation` (백엔드 `dot_room`). 맡긴 일이 있거나 계정이 다르면 단추가 꺼진다 | P3 |
| 대화 끝의 카드 (`conversation-end`) | **새 값:** 위임에 보낸 대화의 thread id 를 남기고 (제안: `submit_delegation` 의 인자와 `Delegation` 의 칸 `source_thread_id`), 그 값으로 위임을 읽는다. 지금의 `Delegation` 에는 이 칸이 없다 | P3 |
| 카드의 상태 "dot 이 일하는 중", "결과 도착", "확인 필요" | 위임의 `state` (`running`, `succeeded`, `awaiting_human`) 와 `reason` | P1 |
| 보낸 때, "맡김 · 보내지 않음" | `created_at` 과 `delivery`. `not_sent` 이면 보낸 때로 쓰지 않는다 | P1 |
| 결과 글 | `delegation_result`: §5.2.1 로 받아들인 결과 메시지의 본문 | P1 |
| 계정 사용량 변화 | §5.5 의 사용량 변화. 같은 계정, 버킷, 창일 때만 숫자이고, 아니면 `unknown` ("잴 수 없었습니다") | P2 |
| "결과로 이어서 대화하기" | core 없음. Desktop 이 결과 글을 그 대화의 입력창에 인용으로 넣는다 (기존 인용과 같은 길) | P3 (Desktop) |
| "다시 맡기기" (`account-mismatch`) | `retry_delegation`. 보내기 전에 결속을 다시 확인한다 (§5.4.1). 계정이 아직 다르면 다시 `awaiting_human` 이다 | P1 (재확인), P3 |
| 보내지 않은 위임 (`account-mismatch`) | `awaiting_human` 과 이유 `dot_account_mismatch`, 내 차례 목록 | P1 (§5.4.1) |
| 화면에 없음, 만들지 않음 | 하위 작업 목록, 모델, effort, 시각 (시안 B, C), subagent thread 열기 (P5) | - |
| 화면에 없음, 검증에만 씀 | M0-1 – M0-5. M0-1 의 병렬 판정은 M0-2 의 읽기를 쓴다 (§6 의 측정 경로) | M0 |

걸어 보기: `cd desktop && npm run scenario -- 43-dot-delegation`. 대화 "시험 정리" 가 열린다. 시안은 눌러서 써 볼 수 있다:
"이 대화의 일을 dot 에 맡기기" 를 누르면 `sent` 로 가고, dot 이 일하는 시간을 흉내 내어 `parallel`, `result` 로 저절로 넘어간다.
화면 위 띠의 "다음 단계" 로 바꾸면 그 단계에 머문다. `account-mismatch` 는 띠로 간다. "다시 맡기기" 는 `sent` 로 간다.
"결과로 이어서 대화하기" 는 결과 글을 인용으로 입력창에 넣는다 (보내기는 시나리오에 답이 없다).

1. `start`: 열린 대화 위에 dot 줄이 보인다. 아직 맡긴 일이 없다.
2. `sent`: 일을 맡겼다. 대화 끝에 "dot 이 일하는 중" 카드가 붙는다.
3. `parallel`: dot 이 일을 둘로 나누었다. 카드는 그대로이다 (하위 작업은 보이지 않는다).
4. `result`: 카드가 "결과 도착" 으로 바뀌고, 결과 글과 계정 사용량 변화 `+3%p (codex 5시간 창 12% → 15%)` 가 보인다.
5. `account-mismatch`: 보내지 않았다. dot 줄과 카드가 이유와 할 일(dot 앱에서 계정 맞추기)을 문장으로 보인다.

이 계획이 더한 화면 파일 (계획을 버리면 지운다, plan 44 R4):

- 시안: 위 시나리오의 폴더 (`core.ts`, `entry.tsx`, `variants/A.tsx`, `scenario.ts`),
  `docs/plan/screens/43-dot-delegation-A.png`.
- 대화 끝의 자리 `conversation-end` (`desktop/src/renderer/slots.ts`, `ConversationView.tsx`). 제품에서는 아무것도 그리지 않는다.
- S4 에서 더한 제품 코드: `desktop/src/shared/dotDelegation.ts`, `desktop/src/renderer/work/dotDelegationView.ts`,
  `DelegationPanel.tsx` 의 `DotDelegation`, `delegationGateway.ts` 의 `dot_room` 갈래, `delegationHints.ts` 의
  `delegationReasonHint`, `desktop/test/dotDelegationView.test.ts`. P3 에서 시안 A 로 바꾸거나 지운다 (plan 44 §7.1).
