# 43. dot 위임 백엔드: 병렬로 나눈 일을 dot 의 subagent 에 맡기기

상태: **부분 구현**. P1 – P3 를 구현했고 실계정으로 확인했다 (2026-12-17). 현재 동작은
[현재 제품](../reference/current-product.md) 에 있다. P4 는 조건부 제안이고, P5 는 하지 않는다. · 기준일: 2026-12-16 (Asia/Seoul) ·
기준 커밋: `d78d4ccad` (`origin/dev`), M0 결과 반영 `2f3d41999`, dot 구조 분석 (§3.1) 반영 2026-12-16 ·
관련: [plan 29 위임 실행](29-akra-delegated-execution.md), [plan 37 ChatGPT thread PoC](37-chatgpt-thread-mirror-poc.md),
[plan 38 원격 tool host](38-remote-tool-host.md), [plan 40 목표 실행](40-goal-orchestration.md),
[dots 통합 설계](17-akra-desktop/reference/dots-integration.md), [결정 D-13, D-19](17-akra-desktop/03-decisions.md)

## 한 줄 요약

plan 29 위임에 백엔드 종류 `dot_room` 하나를 더한다. Akra 는 dot 의 메시지 방에 작업 봉투를 보낸다. dot 은 Codex 를
부르지 않고 일을 병렬 하위 작업으로 나누어 자체 subagent 에 맡긴다. 결과는 봉투 메시지에 대한 답장(`reply_to`)으로 돌려주고,
완료는 dot 의 방 thread 가 이 일의 턴을 정상으로 끝낸 live 상태로 정한다 (§5.2.1, 2026-12-17 결정).
보내기, 실시간 상태, 방 읽기는 이미 있는 dots 코드를 쓴다. 장부, 경로, 대체, 소비자는 바꾸지 않는다. dot 이 봉투와 달리
Codex 클라우드 세션을 열면(사용량을 쓴다) 그 시도는 보류한다. 시도마다 계정 사용량의 변화를 재어 보여 준다. 이 값은 다음
작업을 막지 않는다 (§5.5). 배압은 동시 1건이다 (§5.4). M0 결과는 §6.1 에 있다.

## 1. 사용자가 원하는 것 (요청 2026-12-16)

- ChatGPT Chat 의 사용량이 Codex 사용량과 합쳐졌다. 그래서 plan 37 PoC 의 처음 동기("Chat 한도만 쓴다")가 없어졌다
  ([plan 37 §3](37-chatgpt-thread-mirror-poc.md#3-전제-점검-사용-한도), [게이트 1](37-chatgpt-thread-mirror-poc.md#11-게이트와-중단-기준)).
- dot 에 병렬로 나눌 수 있는 일을 지시하면 dot 이 subagent 를 띄운다. 지시에서 subagent 의 모델과 effort 를 고를 수 있다
  (사용자 관찰 2026-12-15: 병렬로 나눌 수 있을 때만 subagent 가 떴다. 모델 예: astra 6.3, effort `high` 또는 `xhigh`).
- 이것으로 PoC 의 기능을 전환한다: "다른 실행 엔진에 일을 맡기고 결과를 Akra 에서 받는다".
- 사용자 결정 (2026-12-16): M0 에 사용량 실측 항목을 두지 않는다. 사용량은 운영 중에 사용량 기록(§5.5)으로 본다.
- 사용자 확인 (2026-12-16, M0 중): dot 의 자체 subagent 는 무료이다 (그날 많은 일을 dot 직접 호출로 진행했다). dot 은 외부
  tunnel 로 작업하고 PR 까지 만든다. dot 이 일하는 중에 다른 일을 맡으면 그 일에도 subagent 를 따로 부른다.
- 사용자 지적 (2026-12-16, M0 중): 봉투가 "Codex 작업을 시작하라" 고 하면 dot 은 Codex 클라우드 세션을 연다. 그것은 토큰을
  쓰므로 목적에 어긋난다. 위임은 dot 내부의 숨은 subagent 를 쓰게 해야 한다.

## 2. 범위

### 2.1 목표

1. plan 29 의 백엔드 종류에 `dot_room` 을 더한다. 기본 꺼짐이다.
2. 작업 봉투(§5.3)로 dot 이 일을 병렬 하위 작업으로 나누게 한다. subagent 의 모델과 effort 는 정책 파일의 값이다.
3. 시도마다 계정 사용량의 변화를 장부에 적는다. 잴 수 없으면 `unknown` 이다. 보여 주기만 한다 (§5.5. 상한과 회로는
   2026-12-17 사용자 결정으로 지웠다).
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
| 클라우드 app-server 다리 | `src/adapter/outbound/app_server/cloud_upstream.rs` (`/host/cloud`) | 쓰지 않는다. dot 자체 subagent 는 여기에 보이지 않는다 (M0-2). M0 의 시험 도구만 썼다 |
| 위임 계약 | `AgentBackendPort` (`src/application/port/outbound/agent_backend_port.rs`) | adapter 하나 |
| 백엔드 종류와 정책 | `src/domain/delegation/policy.rs` (`chatgpt_chat`, `codex_thread`, `openai_text`) | 종류 이름 하나, 저장소 켜기 규칙 |
| 백엔드 고르기와 회로 | Gateway `delegation.rs` 의 `advance`, `circuits` | 종류별 갈래 하나 |
| 계정 사용량 읽기 | `codex_thread/account_limits.rs` (`account/rateLimits/read`, 창별 `used_percent`) | 사용량 기록 |
| 목표 실행 port | `GoalExecutionPort`, `GoalObservationPort` (`goal_orchestration_port.rs`) | 조건부 두 번째 어댑터 |

지금 없는 것:

- `send_room_message` 는 보낼 때마다 새 UUID 를 `request_id` 로 만든다 (`cloud_dots.rs` 의 `new_request_id`). 성공 응답의
  본문은 버린다. 위임은 시도 id 로 만든 값을 보내고, 응답의 `request_id` 를 읽어야 한다. 그래야 응답을 잃었을 때 같은 요청을
  알아볼 수 있다.
- 방 메시지 읽기(`cloud_dots.rs` 의 `parse_room_messages`)는 `reply_to` 와 첨부(`content.attachments`)를 버린다. 결과 수락
  (§5.2.1)과 Codex 세션 감지가 이 두 칸을 쓴다.
- dot 의 활동 읽기가 없다. 완료의 근거인 activity item (§5.2.1) 을 읽는 adapter 가 필요하다.
- 실시간 상태의 `working` 은 방 안의 thread 가 하나라도 일하면 참이다 (`cloud_dots_live.rs`). 작업 하나의 상태가 아니다.
- 위임 장부는 경로를 제출할 때 저장한다 (`sqlite_delegation_store.rs` 의 `delegation_route`). 계정 지문은 선택한 대화 URL 이 있을
  때만 남긴다 (Gateway `kernel.rs`). 그래서 지금의 경로를 그대로 쓰면, 기다리는 동안 끈 설정이나 바꾼 계정이 보내기에 반영되지
  않는다.
- 사용량 읽기(`account_limits.rs` 의 `select_bucket`)는 `codex` 버킷만 고른다.
- 계정을 읽는 자리가 둘이다. 위임의 계정 조회는 `chats_auth_path()` 를 쓴다 (`production.rs` 의 `build_delegations`). 이 경로는
  `AKRA_CHATS_CODEX_HOME` 이 있으면 다른 `auth.json` 을 쓴다. dots 는 `codex_auth_path()` 를 쓰고 (`build_dots`), 요청마다
  자격 증명을 다시 읽는다 (`cloud_dots.rs` 의 `load_credentials`). 그래서 두 계정은 다를 수 있다.
- 위임 장부는 runtime 폴더마다 `delegations.sqlite3` 하나이다. 동시 개수와 회로는 그 장부 안에서만 센다. 여러 저장소가
  같은 dot 을 쓰면 서로의 작업을 보지 못한다.

### 3.1 dot 의 안쪽 구조 (2026-12-16 분석)

공식 Codex 앱(Windows, 26.1212.5555.0)의 화면 번들을 정적으로 읽고, 실계정에는 GET 과 WebSocket 구독(읽기)만 했다. 화면에서는
방 하나에서 dot 과 이어서 대화하는 것처럼 보인다. 안쪽은 다음 층으로 나뉜다.

| 층 | API | 하는 일 | 근거 |
| --- | --- | --- | --- |
| 메시지 방 | `GET`, `POST /messaging/rooms/{room}/messages`. 읽기는 `limit` 최대 30, 메시지 id cursor `after`, `before` | 사람이 보는 대화 기록이다. 모든 일, 예약 보고, 사람 대화가 시간순으로 섞인다. 방 종류는 `DM` 이다 | 실측 |
| root thread | `GET /tbo/{id}/root-thread` | dot 의 실행 thread 하나이다. 방 메시지, 예약, 시계, 하위 작업의 완료 알림이 오면 이 thread 에 turn 이 생긴다 (`turn_trigger`: `chatgpt_messaging`, `automation`, `automation_cron_scheduled`, `clock`, `parent_notification`) | 실측: 일 하나에 turn 4 개, 그중 3 개는 방 메시지 없이 시작했다 |
| 숨은 subagent | 없음 | root thread 가 서버 안의 도구로 만든다. 끝나면 root thread 를 다시 깨우는 것으로 보인다 | API 로 보이지 않는다 (M0-2). dot 의 설명과 turn 모양에서 추정 |
| Codex thread | `GET /tbo/{id}/threads`, 메시지의 thread 첨부 | dot 이 Codex 로 일할 때만 생긴다. 사용량을 쓴다 | 실측 |
| activity topic | `GET /tbo/{id}/activity/topics` (cursor), `GET .../activity/topics/{topic_id}` | dot 이 맡은 일 하나의 장부이다. 상태는 `in_progress`, `complete`, `needs_attention`, `failed` 이다 (옛 값 `active`, `inactive`, `blocked`). `title`, `description` (dot 이 쓴 요약), `last_activity_at`, 예약 작업이면 `automation_id`, `scheduled_*` 를 담는다 | 실측, 상태 값은 번들 |
| activity item | `GET .../activity/topics/{topic_id}/items?include_message_sources=true` | topic 안의 단계 하나이다. `status` (`complete`, `cancelled` 를 보았다), `completed_at`, `source_message_ids` (그 단계의 요청과 결과 메시지) 를 담는다 | 실측 |
| 사람 확인 요청 | `GET .../messages/{message_id}/elicitation`, `POST .../elicitation/response` | dot 이 방에서 사람에게 승인이나 입력을 묻는다 | 번들 |
| automation | `GET /tbo/{id}/automations` | dot 이 스스로 만든 예약, 조건 감시 작업이다. `executor = cloud`, `thread_mode = existing_chat` 이다. `model`, `reasoning_effort` 칸이 있지만 11 건 모두 `null` 이었다. 같은 root thread 와 같은 방에서 돈다 | 실측 |
| 실시간 이벤트 | celsius WebSocket. 주제 `calpico-room-live:<room>` (live 상태) 와 `calpico-chatgpt-messaging` (`calpico-message-add`, `calpico-message-update`, `calpico-is-responding-heartbeat`, `calpico-dot-activity-topic-updated`) | 방과 topic 의 바뀜을 밀어 준다. topic 이벤트는 쌍으로 온다: 옛 `last_meaningful_update_time` 으로 한 번, 2–3 초 뒤 새 값으로 한 번. dot 이 답하는 동안 heartbeat 가 약 2 초마다 온다. 그 `progress.request_id` 에는 dot 이 답하는 입력 메시지의 **메시지 id** 가, `after_reply_message_id` 에는 마지막 답 메시지 id 가 왔다. `activity_topic_id`, `input_message_id` 칸은 번들에 있지만 관찰한 heartbeat 50 건에는 없었다. `calpico-message-update` 는 오지 않았다. topic 이벤트는 `topic_id`, `status`, `last_meaningful_update_time` 을 준다 | 번들과 실측 (구독 25 분, 2026-12-16) |

클라이언트가 할 수 없는 것:

- dot 의 subagent 를 직접 만들거나 그 모델을 정하는 API 는 없다. subagent 는 dot 서버 안의 도구이다. 봉투의 글로만 유도한다.
- 일마다 따로 떨어진 thread 나 방을 여는 API 도 없다. `POST /tbo/start_dot_thread/{dot_id}` 는 dot 을 처음 만들 때 root thread
  를 한 번 시작하는 온보딩 호출이다. `POST /messaging/dots/{dot_id}/dm` 은 공유 dot 과의 DM 방을 연다. 그래서 모든 위임은 같은
  root thread 를 지나고, 앞 일의 맥락이 섞일 위험이 남는다 (§10).
- `GET /messaging/rooms/{room}/activity/topics/{topic_id}/messages` 는 topic 의 대화를 준다. 그러나 item 의 `source_message_ids`
  와 목록이 달랐다 (결과 하나가 빠지고 접수 응답이 들었다, 1 회). 결과 수락에는 쓰지 않는다.

설계에 주는 뜻:

- 결과의 단위는 봉투에 답장한 dot 메시지 묶음이다. 완료는 live 의 끝난 턴으로 정한다 (§5.2.1, 2026-12-17 측정으로 바꿈).
- 방은 최근 30 개를 읽지 않는다. 봉투 메시지 id 뒤를 `after` cursor 로 넘기며 읽는다.
- 바뀜은 WebSocket 이벤트로 알고, 판정은 REST 로 다시 읽어서 한다. 이벤트를 놓쳐도 마감 시각마다 다시 읽는다.

## 4. PoC 에서 바뀌는 것

| 층 | plan 37 PoC | `dot_room` |
| --- | --- | --- |
| 모델 실행 | ChatGPT 웹 페이지 | dot (클라우드)과 subagent |
| 보내기 | 페이지 입력 (CDP, B1–B6) | REST 메시지 방 POST (`akra/dots/send` 의 경로) |
| 진행 관찰 | DOM, bearer 대화 기록 읽기 | 실시간 상태 WebSocket (끝난 턴, 완료), 방 메시지 읽기 (`reply_to`), activity item (멈춤, 실패, 사람 필요) |
| thread 표시 | shim 이 다시 만든다 | 없다. dot 의 subagent 는 API 로 보이지 않는다 (M0-2). 결과는 방의 답장 글이다 |
| 로컬 도구 | tunnel (plan 38) | dot 이 쓰는 외부 tunnel (M0-3, 사용자 확인) |
| 유지 비용 | ChatGPT DOM 변경 대응, 월 1–3일 (plan 37 §10) | 비공개 API 경로 변경 대응 (dots 와 같다) |

그대로 쓰는 것: plan 29 장부·경로·대체, plan 40 의 판단(S0), plan 38 의 tool host (조건부).

## 5. 구조

### 5.1 구성 요소

```text
 기능 (일반 위임, 목표 작업) ─▶ 위임 kernel (경로, 장부, 회로, 사용량 기록) ─▶ dot_room adapter
                                                                            ├─ DotsPort: send / watch / messages (reply_to, 첨부, after cursor)
                                                                            ├─ dot activity: topics / items / 이벤트 (§3.1)
                                                                            └─ 계정 사용량 읽기 (로컬 app-server)
```

### 5.2 `AgentBackendPort` 대응

| 메서드 | `dot_room` 의 일 |
| --- | --- |
| `capabilities` | `defensive_isolation = false` |
| `health` | `list_dots` 가 성공한다. 정책이 정한 dot 이 `active` 이고 `paused = false` 이며 메시지 방이 있다. dots 가 보낼 때 쓰는 자격 증명의 계정이 작업에 묶은 계정과 같다 (§5.4.1) |
| `dispatch` | 먼저 결속을 다시 확인한다 (§5.4.1). 방의 live 상태와 상관없이 보낸다: dot 은 일하는 중에 온 일을 따로 처리한다 (M0-5). `request_id` 는 시도 id 로 만든다. 봉투(§5.3)를 보낸다. 응답 본문의 `request_id` 가 보낸 값과 같을 때만 `host_acknowledged` 이다. 응답의 메시지 id 를 장부에 고정한다 (결과 수락의 기준). 응답에서 id 를 확인하지 못하면 `send_uncertain` 으로 두고 방 읽기로 확인한다 |
| `observe` | WebSocket 주제 `calpico-chatgpt-messaging` 의 이벤트(§3.1)나 마감 시각이 오면 방 메시지와 dot 의 activity item 을 다시 읽고 §5.2.1 의 규칙으로 판정한다. 방 메시지에 내 봉투가 보이면 `message_observed` 이다. 내 봉투에 답장한 dot 메시지가 있거나 봉투를 가진 item 이 `in_progress` 이면 `progress_observed` 이다. 접수 응답만으로는 완료가 아니다. 완료는 live 의 끝난 턴이다 (§5.2.1 "live 의 끝난 턴"). 이 시도의 item 이 `needs_attention` 이면 "확인 필요" 신호를 보이고 관찰을 이어 간다. 이 시도에 묶인, 아직 답하지 않은 사람 확인 요청(elicitation)이 있으면 `awaiting_human` (`dot_elicitation`) 이다. topic 의 상태는 다시 읽으라는 신호로만 쓴다 (§5.2.1). `failed` 이면 실패이다. 보낸 뒤 dot 메시지에 thread 첨부가 있으면 dot 이 Codex 클라우드 세션을 연 것이다: `awaiting_human`, 이유 `dot_opened_codex` (사용량을 쓴다). 구현 (P1d-3b): 시도가 있는 방의 live 상태(`calpico-room-live:<room>`)를 구독한다. dot 이 턴을 마쳤거나 (일하는 중에서 쉼으로, 또는 정상으로 끝난 턴) 통로가 다시 붙으면 다음 관찰이 간격을 기다리지 않고 읽는다. 그 밖에는 20 초마다 읽는다. `calpico-chatgpt-messaging` 구독은 아직 하지 않는다 |
| `collect` | §5.2.1 로 받아들인 결과 메시지의 본문이다. 받아들인 결과가 없으면 "모름"이다. 성공으로 꾸미지 않는다 |
| `stop` | 처음에는 지원하지 않는다. 뒤에 방에 멈춤 요청 메시지를 보낼 수 있다 (실계정 쓰기, 허락 필요). M0 에서 멈춤 요청 하나로 dot 이 연 Codex 세션의 subagent 2 개가 22 초 안에 `interrupted` 가 되었다. 자체 subagent 의 멈춤은 확인하지 않았다 |

- 보낸 뒤 응답을 잃으면 다시 보내지 않는다. 방을 읽어 확인한다 (plan 29 원칙 5).
- 결과는 자료이다. 지시문으로 실행하지 않는다 (plan 29 원칙 7).

#### 5.2.1 결과를 받아들이는 규칙

live 상태의 `working → idle` 은 완료의 근거가 아니다. `working` 은 방 전체의 값이다. 다른 대화가 끝나도 같은 전이가 생기고,
다시 연결하는 동안 전이를 놓칠 수 있다. dot 은 subagent 를 기다리는 동안에도 턴을 `interrupted` 로 끝내 쉼이 된다. 완료의
근거는 턴 id 와 `turn_status == completed` 로 이 일에 묶은 끝난 턴이다 (아래 "live 의 끝난 턴"). 결과는 메시지로 모은다. 글 안의
표식을 쓰지 않고 API 의 칸으로 잇는다.

M0 에서 본 방의 모양 (2026-12-16):

- 결과는 여러 메시지로 나뉘어 온다 (3 건). 그 앞에 짧은 접수 응답이 먼저 온다.
- dot 메시지의 `reply_to` 는 봉투가 답장을 요구할 때만 채워졌다. 요구하면 접수 응답과 결과 3 건이 모두 봉투 메시지를 가리켰다.
  같은 시간에 사람이 화면에서 4 번 대화했다. 그 답은 봉투가 아니라 각 사람 메시지를 가리켰다 (`reply_to`,
  `reply_root_message_id`).
- `message_metadata.turn_trigger` 로는 결과를 가리지 못한다. 결과와 dot 의 예약 보고가 같은 값(`automation_cron_scheduled`)으로
  온 적이 있다. 사람 메시지에 대한 답이 그 값으로 온 적도 있다.
- 사람이 화면에서 보낸 메시지에도 `request_id` 가 있다. 그 메시지의 `message_metadata` 에는 `dot_owner_locale` 이 있고, Akra
  가 보낸 메시지는 `null` 이다.

답장 묶음은 다음을 모두 만족하는 메시지들이다.

1. 이 시도의 봉투를 보낸 뒤에 생겼다.
2. 작성자가 대상 dot 이다 (`from_dot`, 방 구성원 id 로 가린다).
3. `reply_to.message_id` 가 이 시도의 봉투 메시지 id 이다 (`dispatch` 가 고정한 값).

답장 묶음만으로는 완료를 정하지 않는다. 묶음에는 접수 응답이 들어 있고, 방이 잠잠해져도 결과가 늦게 올 수 있다. 완료는 live 의
끝난 턴으로 정한다 (아래). activity item 은 멈춤, 실패, 사람 필요만 따른다.

##### live 의 끝난 턴 (사용자 결정 2026-12-17: 자동 완료)

처음 규칙은 activity item 의 `complete` 였다. P3 실계정 확인과 측정 4 건 (2026-12-17) 에서 item 은 1 건에만 생겼고, 그 item 의
`source_message_ids` 에는 봉투만 있었다 (결과 메시지 없음). 그래서 그 규칙으로는 결과를 받지 못하고 마감에 끝났다. 측정에서 본 것:

- live 상태의 thread 는 dot 의 방 thread 하나이다. dot 은 일 하나를 여러 턴으로 한다. subagent 를 기다리면 턴을 `interrupted`
  로 끝내고, 결과가 오면 새 턴을 연다. 4 건 모두 `completed` 는 마지막 결과 메시지 뒤 2–9 초에 한 번만 나왔다. 그 앞에는
  `in_progress` 와 `interrupted` 만 있었다 (`interrupted` 가 17 초 이어진 적도 있다).
- 턴 id 는 UUIDv7 이다. 앞 48 비트가 턴 시작 시각(ms)이다. 봉투가 연 첫 턴은 봉투보다 0.5–1.5 초 뒤에 시작했다.
- 메시지 없이 따로 도는 턴이 있다 (두 번 보았다: 앞 일이 끝나고 1–6 분 뒤, 20 초 안에 `completed`).
- 결과는 1–4 개 메시지로 왔고, 접수 답장과 결과 모두 `reply_to` 가 봉투였다.

규칙 (구현):

1. adapter 는 방마다 마지막 live 상태만 둔다: 일하는 중이 아니고 턴이 `completed` 이면 그 턴의 시작 시각(턴 id 의 시각),
   아니면 (새 턴, `interrupted`) 없음. 통로가 끊기면 모르는 것으로 지운다.
2. 관찰은 방을 읽기 전과 뒤에 그 값을 본다. 턴은 결과를 보낸 뒤에 끝나므로, 그 턴의 결과는 이어지는 방 읽기에 모두 보인다.
   읽는 동안 값이 바뀌었으면 (새 턴, 끊김) 이번에는 정하지 않고 다음 관찰이 바로 다시 읽는다.
3. 그 턴이 이 일의 턴이다: 봉투의 서비스 시각 (보내기 응답의 `created_at`, 재시작 뒤에는 방에서 찾은 봉투의 시각) 뒤에 시작했고
   (시계 차이 2 초를 견딘다), 마지막 답장 묶음 메시지의 시각보다 앞에 시작했다. 앞 일의 턴과 메시지 없이 따로 돈 턴은 빠진다.
4. 그러면 답장 묶음을 받은 순서대로 모두 결과로 받는다 (접수 답장도 든다: 글로 가리지 않는다).
5. 봉투 뒤에 dot 이 아닌 쪽이 쓴 메시지가 있으면 받지 않고 보류한다 (`awaiting_human`, `dot_other_message`). 끝난 턴이 그 말에
   답한 것일 수 있다. 방은 하나이므로 사람이 그 사이에 말하면 사람이 본다.
6. item 이 `cancelled`, `failed`, `needs_attention` 이면 그것을 따른다. item 의 `complete` 는 완료를 정하지 않는다.
   `needs_attention` 으로 본 item 이 잠깐 보이지 않으면, 다시 진행으로 돌아온 것을 볼 때까지 끝을 정하지 않는다.
7. 재시작 뒤 첫 관찰과 마감 때의 관찰은 결과를 받을 마지막 기회일 수 있다. 읽기 전에 방을 구독하고 첫 live 상태를 5 초까지
   기다린다 (서비스는 구독하자마자 지금 상태를 보낸다). 봉투 시각이 영수증에 없으면 방에서 같은 봉투를 찾아 채운다.
8. 끝난 턴을 보지 못하면 (구독 실패, 턴 id 가 UUIDv7 이 아님, 봉투 시각 모름) 마감까지 기다리고 마감에 끝난다. 추측하지 않는다.

- 읽는 곳: `GET /tbo/{id}/activity/topics` (dot 이 맡은 일마다 topic 하나, cursor) 와
  `GET /tbo/{id}/activity/topics/{topic_id}/items?include_message_sources=true`. item 에는 `status`, `completed_at`,
  `source_message_ids` 가 있다. 공식 Codex 앱이 쓰는 엔드포인트이고, 2026-12-16 에 GET 으로 한 번 읽었다.
- 이 시도의 item: `source_message_ids` 에 이 시도의 봉투 메시지 id 가 든 item 이다. 봉투 id 가 없는 item 은 다른 시도나 다른
  일이므로 쓰지 않는다.
- 진행 신호: heartbeat 의 `progress.request_id` 가 이 시도의 봉투 메시지 id 이면 dot 이 이 봉투에 답하는 중이다
  (`progress_observed`). 완료의 근거는 아니다.
- topic 찾기: heartbeat 에 `activity_topic_id` 가 있으면 그 topic 을 먼저 본다. 없으면 topic 목록을 `last_activity_at` 이 봉투를
  보낸 뒤인 것까지 읽는다. `created_at` 으로 거르지 않는다: 오래된 예약 작업의 topic 이 새 메시지 뒤에 다시 `in_progress` 로
  바뀌는 것을 보았다.
- topic 은 늦게 생긴다. M0 에서는 봉투를 보내고 20–40 초 뒤에, 접수 응답보다 늦게 생겼다 (2 회). 그 사이 item 이 없는 것은
  "아직" 이다. 보류 이유가 아니다.
- (2026-12-17 에 바꿈, 위 "live 의 끝난 턴") 옛 완료 규칙: 이 시도의 item 이 `status = complete` 이고 `completed_at` 이 있다. 결과는 item 의 `source_message_ids` 에서 봉투를 뺀
  메시지들이다. 그 메시지는 모두 위의 1–3 을 만족해야 하고, 방 읽기에서 모두 보여야 한다. 덜 보이면 다시 읽는다. M0 에서는
  마지막 결과 메시지보다 `completed_at` 이 8–14 초 늦었다 (2 회).
- 접수만 도착: 답장 묶음은 있지만 이 일의 끝난 턴이 없다. 완료가 아니다. live 가 쉼(`interrupted`)이 되거나 방이 잠잠해도
  기다린다. 마감 시각이 지나면 끝난다 (`expired`, `deadline_exceeded`, 다시 맡길 수 있다). 다시 보내지 않는다.
- `needs_attention` 은 끝 상태가 아니다. 예약 topic 하나가 `in_progress` → `needs_attention` → `in_progress` 로 3 분 만에 돌아온
  것을 보았다 (WebSocket 구독 25 분, 2026-12-16). 지금의 `Phase::Blocked` 는 바로 `awaiting_human` 으로 올리고 시도를 끝낸다
  (`delegation.rs` 의 `apply_observation`, `interactive.rs` 의 `NeedsHuman`). 그래서 dot 의 일시 신호에는 `Blocked` 를 쓰지
  않는다. 기존 백엔드의 `Blocked` 동작은 바꾸지 않는다.
  - 상태를 바꾸는 것은 이 시도에 묶인 것뿐이다: 봉투 id 를 가진 item 의 상태, 그리고 봉투에 답장한 dot 메시지나 그 item 의
    메시지에 붙은, 아직 답하지 않은 사람 확인 요청. topic 의 상태와 WebSocket 이벤트는 다시 읽으라는 신호로만 쓴다. 다른 일의
    item, 다시 쓰이는 상위 topic 의 알림, 이미 답한 확인 요청, 늦거나 겹친 이벤트는 상태를 바꾸지 않는다.
  - 이 시도의 item 이 `needs_attention` 이면 adapter 는 `Phase::Working` 을 그대로 보고하고 `reason = dot_needs_attention` 을
    붙인다. 위임은 `running` 이다. 화면은 "확인 필요" 신호를 보인다. item 이 다시 진행 상태가 되면 `reason` 을 지운다.
  - 관찰 마감과 작업 마감을 나눈다. 관찰 마감 `attention_grace` 는 정책 값이다 (처음 10 분). `needs_attention` 이 그보다 오래
    이어지면 그때 `Phase::Blocked` (`dot_needs_attention`) 를 보고한다: `awaiting_human`, 끝 이유 `NeedsHuman`. 작업 마감
    (`effective_deadline`) 은 지금의 마감 처리를 따른다.
  - 아직 답하지 않은 사람 확인 요청은 dot 이 사람을 기다리는 것이다. 바로 `Phase::Blocked` (`dot_elicitation`) 이다.
  - `needs_attention` 이 시작된 시각은 시도의 관찰 기록에 저장한다. 재시작 뒤에도 그 시각으로 이어 센다. 기록이 없으면 새로
    센다: 보류가 늦어질 뿐이다.
    - 구현 (P1d-3b): 아직 adapter 의 메모리에만 둔다. 재시작하면 새로 센다. 장부에 남기려면 위임 view 의 모양을 바꾸어야
      하므로 P3 (화면의 "확인 필요" 신호) 와 함께 한다.
  - 작업 마감에는 한 번 더 읽고 판정한다. 그때 item 이 `complete` 이면 결과를 받는다.
    - 구현 (P1d-3b): 보낸 dot 시도가 마감에 닿으면 coordinator 는 바로 마감하지 않고 한 번 더 관찰한다. 결과가 있으면
      `succeeded` 이고, 없으면 그 관찰 끝에서 마감한다. 마감 때의 읽기는 앞 읽기를 다시 쓰지 않고 지금 방을 읽는다.
    - 마감은 기다리는 시간의 끝이지, 결과가 맞는지의 기준이 아니다. 절전 등으로 마감 판정이 늦어져 그 사이 dot 이 끝냈으면
      그 결과도 받는다. dot 이 받은 일은 다른 경로로 넘기지 않으므로 (§5.4.1), 버리면 다시 받을 길이 없다.
  - 어느 경우에도 다시 보내지 않는다.
- 멈춤과 실패: item 이 `cancelled` 이면 결과로 받지 않고 멈춘 시도로 적는다. 이 시도의 item 이 `failed` 이면 실패로 적는다.
- 어긋남: dot 이 답장 지시를 따르지 않으면 답장 묶음이 없어 끝난 턴이 이 일에 묶이지 않는다. 마감에 끝난다. 순서나 글로
  추측하지 않는다. (옛 규칙의 `dot_result_mismatch` 는 item 완료와 함께 지웠다.)
- M0 에서 본 모양 (2026-12-16, 한 번 읽음): 답장을 요구한 시도의 item 은 [봉투, 결과 3 건] 이었고 접수 응답은 없었다. 답장을
  요구하지 않은 시도도 [봉투, 결과 3 건] 이었다. 멈춘 시도는 `cancelled`, `completed_at` 없음, [봉투, 멈춤 요청] 이었다.
- 받아들인 메시지 id 들을 장부에 고정한다. 그 뒤의 `collect` 와 재시작은 이 id 의 메시지만 읽는다.
- 방 읽기: 봉투 메시지 id 를 `after` cursor 로 주고 `next_cursor` 를 따라 읽는다 (한 번에 30 개). 그래서 보낸 뒤 메시지가
  많아도 봉투와 결과를 놓치지 않는다.
- `observe` 는 WebSocket 이벤트(`calpico-dot-activity-topic-updated`, `calpico-message-add`)가 오거나 마감 시각이 되면 방과
  activity 를 다시 읽는다. 이벤트는 "지금 다시 읽어라"는 신호로만 쓴다. 그래서 끊김으로 이벤트를 놓쳐도 결과를 잃지 않는다.
- 진행 보기 (peek): item 과 topic 의 `description`, `last_activity_at` 을 보여 준다. dot 이 쓴 요약이므로 자료로만 쓴다.
- 시험 (P1, 가짜 백엔드의 합성 자료): 접수만 도착 (item 없음, `in_progress`), topic 이 늦게 생김, 오래된 topic 에 붙은 새 item,
  `needs_attention` 뒤 스스로 돌아옴, `attention_grace` 를 넘긴 `needs_attention`, 답하지 않은 사람 확인 요청, 이미 답한 확인
  요청, 작업 마감 직전에 온 결과, 재시작 뒤 `needs_attention` 시각 이어 세기, 동시 작업이 다시 쓰는 상위 topic 의 알림, 늦거나
  겹친 이벤트, `failed`, 다른 시도의 item 과 답장, 최종 결과 지연
  (`complete` 가 결과 메시지보다 먼저 보임, 결과가 마감 뒤에 옴), `cancelled`, 봉투를 가리키지 않는 dot 답(사람 대화의 답, 예약
  보고), 무관한 턴의 `working → idle`, 전이를 놓친 재연결, 사람 메시지 안에 인용된 결과 글.

### 5.3 작업 봉투

봉투는 dot 에게 보내는 글 하나이다. 작업 id 나 시도 id 같은 표식은 넣지 않는다. 시도와 결과는 API 의 칸
(`request_id`, `reply_to`)으로 잇는다 (§5.2.1). 봉투는 다음을 담는다.

1. 독립 선언: 앞의 대화와 상관없는 새 작업이다. 앞의 맥락이나 결과를 쓰지 않는다.
2. **Codex 금지:** Codex 를 호출하지 않는다 (Codex 작업이나 Codex 클라우드 세션을 시작하지 않는다). 자체 dots 서브에이전트로
   진행한다. 이 줄이 없거나 "Codex 작업을 시작하라" 고 쓰면 dot 은 Codex 클라우드 세션을 연다 (M0, 사용량을 쓴다).
3. 분할 지시: 일을 서로 독립인 하위 작업 2개 이상으로 나누고, 서브에이전트를 병렬로 띄워 하나씩 맡긴다. dot 은 직접 하지
   않고 결과를 모으기만 한다.
4. subagent 설정: 서브에이전트마다 모델, effort, 앞 대화를 넘기지 않는다는 지시. 값은 정책 파일의 `[backend.dot_room]` 에
   둔다. 코드에 쓰지 않는다. dot 이 설명한 생성 인자(지시, 모델, 추론 강도, 앞 대화 넘김 여부)에 맞춘 것이다.
5. 결과 보내기: 결과는 새 메시지가 아니라 이 메시지에 대한 답장으로 보낸다. 나누어 보내면 모두 답장으로 보낸다.

M0 에서 쓴 문장 (Q-43-1 의 답, 사용자 제안 "Codex 를 호출하지 말고 자체 dots 서브에이전트로 진행하세요" 를 넣었다):

```text
이 일은 앞의 대화와 상관없는 새 작업입니다. 앞의 맥락이나 앞의 결과를 쓰지 마세요.

할 일: <일>

실행 방법: Codex 를 호출하지 마세요 (Codex 작업이나 Codex 클라우드 세션을 시작하지 마세요). 자체 dots 서브에이전트로
진행하세요. 일을 서로 독립인 하위 작업 2개로 나누고, 서브에이전트 2개를 병렬로 띄워 하나씩 맡기세요. 직접 조사하지 말고
서브에이전트의 결과를 모으기만 하세요.
- 하위 작업 1: <하위 작업>
- 하위 작업 2: <하위 작업>

서브에이전트 설정: 서브에이전트마다 모델 <model>, effort <effort>, 앞 대화는 넘기지 마세요.

결과 보내는 방법: 결과는 새 메시지가 아니라 이 메시지에 대한 답장(reply)으로 보내 주세요. 결과가 길어 여러 메시지로
나누면 모두 이 메시지에 대한 답장으로 보내 주세요.
```

- 진행 상황(제안, P1 밖): dot 은 자기 subagent 의 상태(실행 중, 끝, 중단)와 중간 보고를 볼 수 있다고 설명했다. Akra 는 이것을
  API 로 읽지 못한다. 필요하면 봉투에 답장하는 상태 질문("끝낸 것, 하는 것, 막힌 것, 근거")을 보내고 그 답을 마지막 보고로
  보인다. 마지막 보고가 오래되었으면 "실행 중, 최근 진척 미확인" 으로 보인다. "실행 중" 은 live 상태로 안다.

### 5.4 정책

- `policy.rs` 의 허용 종류에 `dot_room` 을 더한다. 사용자 정책의 기본값은 꺼짐이다.
- **저장소 켜기가 필요하다 (새 규칙).** 지금은 사용자가 켠 백엔드를 저장소가 끄기만 한다. `dot_room` 은 저장소의 내용을
  클라우드로 보내므로, 사용자가 켜고 저장소 정책 파일도 켜야 경로에 들어간다 (plan 29 원칙 8).
- `tool_access` 는 `none` 이다. 이 값은 Akra 쪽 로컬 도구를 뜻한다. dot 이 클라우드에서 쓰는 도구는 이 값이 막지 않는다.
- 세션: dot 의 메시지 방은 하나이다. "새 세션"은 새 봉투를 뜻한다. 앞 작업의 맥락이 dot 에 남을 수 있다 (§10).
- 배압: 동시 1건이다 (`max_concurrent = 1`). dot 은 일하는 중에도 새 일을 따로 처리하지만 (M0-5), 동시 1건이면 회로가
  단순하다. 늘리는 것은 쓰임을 본 뒤에 정한다.
  - 구현 (P1d-3): 동시 1건은 장부가 고르기와 같은 거래에서 지킨다. 앞의 dot 작업이 끝날 때까지 다음 작업은 줄에서 기다린다.
    그래서 짧은 시간에 몰아 보내는 일이 없다.
  - 하루 상한은 두지 않는다 (사용자 결정 2026-12-17: "배압만 되면 된다. 몇 분 만의 버스트만 아니면 된다"). P1d-3 의 하루
    5건 상한 (`DOT_MAX_STARTED_PER_DAY`) 은 지웠다.
- 쓰는 기능: 일반 위임(`manual`)만 쓴다. PR 리뷰, 이슈 초안, 이슈 평가의 경로에 `dot_room` 을 넣으면 정책 오류이다.
- **작업공간 하나만 (P1 의 규칙).** 장부는 저장소마다 따로이므로 (§3), 동시 1개와 회로를 여러 저장소에 걸쳐 지킬 수
  없다. 그래서 사용자 정책의 `[backend.dot_room]` 에 허용 작업공간 하나를 적는다 (`workspace`). 다른 작업공간의 경로에서는
  `dot_room` 을 거절한다. 여러 저장소가 필요해지면 계정, dot, 방 단위의 공통 예약과 회로를 Akra home 에 둔다 (제안, 그때
  설계한다).
- 정책 값: `dot` (dot id), `workspace`, `subagent_model`, `subagent_effort`.

#### 5.4.1 제출 때 결속하고 보내기 전에 다시 확인한다

지금의 장부는 제출 때의 경로를 쓰고, 계정 지문은 선택 URL 이 있을 때만 남긴다 (§3). 이것을 그대로 쓰면, 작업이 줄에서
기다리는 동안 사용자가 끄거나 계정을 바꾸어도 제출 때의 설정으로 클라우드에 보낸다. 그래서 `dot_room` 은 다음을 지킨다.

- 제출할 때 계정 지문, dot id, 메시지 방 id, 저장소 작업공간을 작업에 묶는다. 계정 지문은 선택 URL 과 상관없이 항상 남긴다.
  계정은 dots 가 보낼 때 쓰는 자격 증명(`codex_auth_path()`)의 계정이다. 위임의 Chat 계정 조회(`chats_auth_path()`)를 쓰지 않는다.
  - 구현 (P1d-3): 묶은 값은 작업의 경로(`Backend.dot`: dot id, 작업공간, subagent 모델과 effort, 계정 지문)에 남는다. 계정
    지문을 읽지 못하면 제출 때 그 경로에서 `dot_room` 을 뺀다. dot 의 메시지 방은 하나이므로 (§5.4) 방 id 는 따로 묶지 않고,
    보내기 바로 전에 묶은 dot 의 방을 읽는다.
- 클라우드로 보내기 바로 전에 다시 확인한다: 그 보내기 요청에 쓸 자격 증명을 읽고, 그 계정이 묶은 계정과 같다, 사용자
  정책과 저장소 정책이 지금도 `dot_room` 을 켠다, 정책의 dot, 방, 허용 작업공간이 묶은 값과 같다.
- 하나라도 다르면 보내지 않는다. 작업은 `awaiting_human` 이 되고 이유를 남긴다 (예: `dot_backend_disabled`, `dot_account_mismatch`,
  `dot_binding_changed`).
- 검사와 보내기는 같은 자격 증명 값을 쓴다. 검사한 뒤 파일을 다시 읽어 보내지 않는다.
  - 구현 (P1d-3): `dot_room` adapter 가 보내기 바로 전에 지금 정책의 경로 값과 묶은 값을 견준다. 보내기 요청
    (`DotsPort::send_room_request`)은 자격 증명을 한 번 읽어 계정을 견주고 같은 값으로 보낸다. 막힌 시도는 보내지 않은 것으로
    남고 다시 관찰하지 않는다.
- P1 통과 조건 (가짜 백엔드 시험):
  - 기다리는 작업이 있을 때 끄기나 계정 전환을 하면 보내기가 0건이다.
  - Chat 계정은 그대로이고 dots 계정만 바뀌면 보내기가 0건이다.
  - 두 작업공간에서 동시에 내면 실제 보내기는 1건이다.

### 5.5 사용량 기록

- **사용자 결정 (2026-12-17):** 사용량 가드 (상한을 넘으면 회로를 여는 것과 그 주의 항목) 를 지운다. 사용량 변화는 기록하고
  카드에 보여 주기만 한다. 아래의 P2 구현 중 상한, 회로, 주의 항목은 이 결정으로 지웠다.
- 사용자는 dot 자체 subagent 의 사용을 무료로 확인했다 (§1). 이 기록은 서비스 규칙이 바뀌거나 dot 이 봉투와 달리 Codex 를
  쓸 때를 사람이 보게 한다. Codex 세션을 연 것은 `observe` 가 thread 첨부로 먼저 잡는다 (§5.2).
- 보내기 바로 전과 결과를 받아들인 바로 뒤에 로컬 app-server 의 `account/rateLimits/read` 를 부른다.
- 이 값은 dot 의 사용량 자체가 아니다. 지금의 읽기는 `codex` 버킷만 고른다. dot 의 사용이 다른 버킷에 잡히거나 늦게 잡히면,
  차이 0 이나 작은 값은 아무것도 증명하지 않는다. 그래서 이 값은 "계정 사용량 변화 신호"로만 기록하고 표시한다.
- 차이는 다음이 모두 같을 때만 숫자로 적는다: 계정, 버킷(`limitId`), 창(창의 종류와 `resetsAt`). 하나라도 다르거나 읽지
  못하면 `unknown` 이다. 창이 그 사이에 초기화되면 단순 차이는 실제보다 작거나 음수이므로 `unknown` 으로 둔다.
- 구현 (P2):
  - 읽기: `dot_room` adapter 가 dots 목록 조회 뒤, 결속 재확인 앞에서 한 번 읽는다 (결속 확인이 마지막 외부 조회로 남는다).
    coordinator 가 결과를 받아들여 저장한 바로 뒤에 adapter 가 한 번 더 읽는다. 읽기는 격리한 로컬 app-server 의
    `account/read` 와 `account/rateLimits/read` 이다. 턴을 시작하지 않는다. 버킷은 허가 판정(`account_limits`)과 같이 고른다.
  - 계정은 이메일과 요금제의 지문으로만 견주고 저장하지 않는다. 창은 자리(primary, secondary), 길이, `resetsAt` 으로 견준다.
    `resetsAt` 이 없거나, 같은 창에서 값이 줄었으면 `unknown` 이다. 창 여럿이면 가장 큰 차이를 쓴다.
  - 앞 읽기는 adapter 의 메모리에만 있다. 재시작한 시도는 `unknown` 이다.
  - 장부: 모든 결과를 사건 `dot_usage` (`backend`, `points`, 모름은 `null`) 로 남기고, 위임 view 의 `dot_usage` 에도 둔다
    (P3a). 이 값으로 회로를 열지 않는다.
  - 계정: 사용량을 읽는 app-server 의 Codex home 은 dots 가 보낼 때 쓰는 자격 증명(`codex_auth_path()`)의 폴더이다. 그래서
    같은 계정을 읽는다. 앞뒤 읽기 사이에 자격 증명이 바뀌면 이메일이나 요금제, 창이 달라 `unknown` 이 된다.
- 한계: 값의 단위는 1 퍼센트 포인트이다. 작은 사용은 보이지 않는다. 같은 시간의 다른 사용(사용자의 Codex 대화 등)도 차이에
  들어간다. 다른 버킷의 사용은 보이지 않는다. 그래서 이 기록은 같은 버킷에 보이는 변화만 보인다.

## 6. M0 측정 게이트

제품 코드를 만들기 전에 잰다. 보내기는 실계정 쓰기이므로 매번 사용자가 허락한다 (D-19).
결과의 원문은 저장소 밖 기록에 둔다. 이 문서에는 통과 여부만 적는다.

측정 경로:

- 지금의 Gateway 명령은 응답 본문, `reply_to`, 첨부를 버린다 (§3). 그래서 M0 은 모두 `#[ignore]` 실계정 시험으로 쟀다.
  지금의 `cloud_upstream::tests::live_*` 와 같은 방식이다. 제품 경로는 바꾸지 않는다.
  - `cloud_dots::tests::live_m0_watch`: live 상태의 원래 프레임과 `GET /tbo/{id}/threads` 의 새 항목을 기록한다 (읽기).
  - `cloud_upstream::tests::live_m0_observe`: 한 시도를 API 칸으로 따라간다. thread 첨부(Codex 세션), `reply_to`, 결과 표식
    단어의 유무를 찍는다. 글은 찍지도 저장하지도 않는다 (읽기).
  - `cloud_upstream::tests::live_m0_inspect`: dot 항목, `/tbo/{id}/threads` 의 모든 쪽, root thread, 메시지의 메타 칸 (읽기).
  - 남은 시험은 모두 읽기만 하고, dot 은 이름이 아니라 id (`AKRA_M0_DOT_ID`) 로 고른다.
  - 보내기(M0-4 의 같은 `request_id` 재전송 포함)와 Codex 세션 보관은 M0 에서 실계정 쓰기 시험으로 했다. 리뷰에 따라 그 쓰기
    시험은 저장소에 두지 않는다. 다시 재려면 P1 의 가짜 백엔드 시험과, 사용자 허락 아래의 제품 경로를 쓴다. 클라우드 호스트는
    `thread/delete` 를 모르고 (`-32601`) `thread/archive` 를 받는다.

| # | 확인할 것 | 방법 | 통과 기준 |
| --- | --- | --- | --- |
| M0-1 병렬 실행 | 봉투가 subagent 를 병렬로 띄우는가. 모델의 정확한 이름도 cloud host 의 `model/list` 로 확인한다 | 같은 봉투를 10번 보낸다. 회차마다 새 시도 id 를 쓴다 | 10번 중 9번 이상 성공. 성공 1회는 다음을 모두 만족한다: 그 시도에 속한 서로 다른 하위 작업 2개 이상이 있다, 그 실행 시간이 겹친다, 각 하위 작업의 실제 모델과 effort 가 지정한 값이다. 하위 작업 1개만 돌았거나 차례로 돌았으면 성공이 아니다. 시각이나 모델을 읽지 못한 회차는 "확인 안 됨"이고 성공으로 세지 않는다 |
| M0-2 보임 | Akra 가 subagent thread 와 그 모델, effort, 실행 시각을 읽는가 | `GET /tbo/{id}/threads`, cloud host `thread/read`, `thread/turns/list` | 시도와 subagent thread 를 이을 수 있고, 모델, effort, 시작과 끝 시각을 읽을 수 있다. M0-1 의 판정은 이 읽기를 쓴다 |
| M0-3 작업 자리 | subagent 가 무엇에 접근하는가 | (i) 공개 GitHub 저장소 읽기, (ii) tunnel connector 부르기, (iii) PR 만들기 | 결과로 소비자 범위를 정한다 (§8.3) |
| M0-4 멱등 | 같은 `request_id` 를 두 번 보내면 메시지가 하나만 생기는가 | 시험 전용 경로로 같은 id 를 2번, 다른 id 를 1번(대조군) 보낸다 | 같은 id 2번은 방에 남는 메시지(메시지 id 기준) 1건이다. 다른 id 는 새 메시지 1건이다. 각 응답 본문에 보낸 `request_id` 가 있는지는 따로 기록한다 (아래) |
| M0-5 동시성 | dot 이 일하는 중에 보낸 메시지가 진행 중인 일에 섞이는가 | live 상태가 `working` 일 때 보낸다 | 결과로 `dispatch` 의 대기 규칙을 정한다 |

- 하나라도 통과하지 못하면 P1 을 시작하지 않는다. plan 37 은 동결 상태로 둔다. 예외: M0-2 는 사용자 결정으로 게이트에서
  뺐다 (Q-43-7, §6.1).
- M0-4 에서 응답 본문의 `request_id` 를 확인하지 못하면, P1 은 응답을 `host_acknowledged` 로 적지 않는다. 그때 응답을 잃은
  보내기는 항상 "모름"이 되고, 사람이 방을 보고 정한다.

### 6.1 M0 결과 (2026-12-16)

보내기는 모두 사용자가 허락했다. 원문 기록은 저장소 밖에 있다.

| # | 판정 | 근거 |
| --- | --- | --- |
| M0-1 병렬 실행 | **통과 (기준을 바꿈)** | 처음 봉투들은 "Codex 작업을 시작하라" 고 해서 dot 이 Codex 클라우드 세션을 열었다. 그 회차들은 무효로 했다 (§1 의 사용자 지적). Codex 금지 봉투(§5.3)로 2 번 보냈다: 두 번 모두 Codex 세션 없이 1 분 50 초, 2 분 32 초에 결과가 왔고, 결과의 개수가 그 커밋의 저장소와 맞았다. dot 은 "서브에이전트 2 개, astra 6.3 high, 병렬" 로 했다고 스스로 적었다. subagent 의 모델과 겹친 실행은 API 로 확인할 수 없다 (M0-2). 사용자 결정으로 결과만 본다 (Q-43-7). 10 번 반복은 하지 않았다: 결과만 보는 기준에서는 반복이 subagent, 모델, 병렬을 재지 못하고, 사용자가 그날 dot 직접 호출로 많은 일을 진행했다 |
| M0-2 보임 | **API 로 불가. 게이트에서 뺌** | dot 자체 subagent 는 어디에도 보이지 않았다: live 상태의 `threads[]` 에는 dot 의 root thread 하나뿐이다, `GET /tbo/{id}/threads` 의 모든 쪽에 숨은 항목이 없다 (모두 `is_user_visible: true`), root thread 의 `thread/turns/list` 는 0 개이다. dot 항목의 `model_options` 는 빈 목록, `model_picker_enabled` 는 `false` 이다. 간접 신호만 있다: 일 하나에 root thread 의 턴이 4 개 이어졌고 그중 3 개는 방 메시지 없이 시작했다 (subagent 완료 알림으로 보인다). Codex 세션은 보인다: thread 첨부와 `/tbo/{id}/threads` 의 새 항목, 그 턴의 `subAgentActivity` (모델, effort, 시각) |
| M0-3 작업 자리 | **(i)(ii)(iii) 모두 예** | (i) 공개 저장소 읽기는 M0 결과로 확인했다. (ii) 외부 tunnel, (iii) PR 만들기는 사용자의 실사용으로 확인했다 (§1) |
| M0-4 멱등 | **통과** | 같은 `request_id` 로 두 번 보내자 두 응답의 메시지 id 가 같았고 방에는 1 건이 남았다. 두 응답 모두 `request_id` 를 담았다. 두 번째 응답에는 `request_admitted_at_ms` 칸이 없었다 (중복 응답의 표시로 보인다, 1 회 관찰). 다른 id 의 보내기는 매번 새 메시지였다 |
| M0-5 동시성 | **섞이지 않음** | dot 이 다른 일을 하던 중에 보낸 봉투는 따로 처리되었고 결과에 다른 일의 내용이 없었다. 사용자도 dot 이 일하는 중에 온 새 일에 subagent 를 따로 부른다고 확인했다. 그래서 `dispatch` 는 live 상태를 기다리지 않는다 (§5.2) |

M0 에서 함께 확인한 것:

- 결과를 잇는 칸: 봉투가 답장을 요구하면 dot 은 접수 응답과 결과를 모두 봉투 메시지에 대한 답장으로 보낸다 (§5.2.1).
- 완료의 칸: dot 의 activity item 이 봉투와 결과 메시지를 `source_message_ids` 로 잇고, `status` 와 `completed_at` 을 준다.
  접수 응답은 item 에 들지 않는다 (§5.2.1). 2026-12-17 측정에서는 이것이 이어지지 않았다: 완료는 live 의 끝난 턴으로 바꿨다.
- 멈춤: 방의 멈춤 요청 하나로 dot 이 연 Codex 세션의 subagent 가 22 초 안에 멈췄다 (`subAgentActivity` 의 `interrupted`).
- Codex 세션의 정리: 클라우드 호스트는 `thread/delete` 를 모르고 `thread/archive` 를 받는다. 보관한 세션도 dot 의 thread 목록에는
  남는다.

## 7. 조각과 견적

가정: 1인과 AI 에이전트. 시험, 리뷰, CI 를 포함한다. 실계정 확인의 대기 시간은 뺀다. 숫자는 추정이다.

| 조각 | 내용 | 실계정 | 작업일 | 선행 |
| --- | --- | --- | --- | --- |
| M0 | §6 측정과 시험 전용 경로. **끝남 (2026-12-16, §6.1)** | 보내기, 매번 허락 | 1–1.5 | - |
| P1 | `dot_room` adapter, 가짜 백엔드, 정책 종류, 저장소 켜기 규칙, 작업공간 하나 규칙 (§5.4), 제출 결속과 보내기 전 재확인 (§5.4.1, `retry_delegation` 도 거친다), 결과 수락 규칙 (§5.2.1: 답장 묶음과 activity item 의 완료), Codex 세션 감지 (`dot_opened_codex`), `DotsPort` 에 `request_id` 인자, 보내기 응답의 메시지 id 읽기, 방 메시지의 `reply_to` 와 첨부 읽기, `after` cursor 방 읽기, activity topic 과 item 읽기, WebSocket 주제 `calpico-chatgpt-messaging` 구독. 기본 꺼짐. 제품의 `threads` 읽기는 하지 않는다 (시안 A 는 하위 작업을 보이지 않고, M0-2 에서 보이지도 않았다) | 없음 | 4–6 | M0 |
| P2 | 계량 가드: 같은 계정·버킷·창일 때만 차이 기록, 나머지 `unknown`, 회로, 주의 항목. **구현 (§5.5)**. 회로와 주의 항목은 2026-12-17 사용자 결정으로 지웠다. 기록과 카드 표시는 남는다 | 없음 | 1–2 | P1 |
| P3 | 첫 소비자: 일반 위임 (D6 의 `akra kernel delegation submit_delegation`, Desktop 위임). 이 저장소 하나에서 켠다. 시안 A 를 제품으로 옮긴다 (§13 의 core 범위 표): 위임에 보낸 대화를 남기고 그 대화로 읽기, 대화 위의 dot 줄, 대화 끝의 카드, "결과로 이어서 대화하기", "다시 맡기기". S4 의 패널 코드를 지우거나 이 화면으로 바꾼다. **P3a (core 연결) 구현:** `source_thread_id`, `backend`, `dot_room` 상태, 위임의 `dot_usage` (§13 표). **P3b (Desktop) 구현:** 대화 위의 dot 줄, 대화 끝의 카드 (맡긴 일이 끝날 때까지 5 초마다 그 위임을 읽는다), "결과로 이어서 대화하기", "다시 맡기기" (끝난 위임), 멈춘 위임의 "취소", 성공 뒤 사용량 기록 (1 분까지) 을 본 다음 주의 목록 다시 읽기. S4 코드를 지웠다. **저장소 켜기:** `.akra/delegation.toml` 이 `dot_room` 을 켠다 (사용자 정책도 켜야 경로에 든다). **실계정 확인 (2026-12-17, 완료):** Desktop 의 dot 줄로 맡긴 일 1 건이 제출 뒤 약 35 초에 `succeeded` 가 되었다. 봉투 뒤 4 초에 접수 답장, 24 초에 결과 답장이 왔고, 끝난 턴 신호로 결과 뒤 약 5 초에 완료했다 (§5.2.1). 결과는 봉투에 답장한 dot 메시지 2 개였다. dot 답장에 thread 첨부는 보이지 않았고, 고른 Codex 버킷의 표시 변화는 0%p 였다 (무료의 일반 증거는 아니다, §5.5) | 허락 1번 | 2–3 | P2 |
| P4 (조건부) | plan 40 목표 작업의 실행 어댑터. M0-3 은 tunnel 과 클라우드 PR 이 모두 된다고 답했다. 어느 쪽으로 갈지는 P3 뒤에 정한다 | 허락 | 5–8 | P3 |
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

- M0-3 (ii)가 통과했다 (사용자 확인: dot 은 외부 tunnel 로 작업한다). 그래서 tool host 선택을 `dot_room` 에도 적용한다. 엔진만
  페이지 driver 에서 dot 메시지 방으로 바뀐다. tunnel, 장부, 목표 실행은 그대로 쓴다.

### 8.3 plan 40

- 실행 백엔드 표(plan 40 "실행 백엔드 계약과 인계")에 `dot_room` 열을 더한다. "자동 대체 경로는 없다" 규칙은 그대로이다.
- `ExecutionTarget` 대응 (제안): `account_id` = 로그인 계정, `profile_id` = dot id, `thread_id` = 없음 (dot 자체 subagent 는
  thread 로 보이지 않는다), `conversation_id` = 메시지 방 id, `tool_host_id` 와 `connector_id` = dot 이 쓰는 tunnel.
- M0-3 의 결과에 따른 소비자 범위 (M0 결과: 세 줄 모두 가능하다):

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
| 서비스의 사용량 규칙이 바뀐다 | plan 37 과 같이 비용 이점이 사라질 수 있다 | 사용량 기록은 같은 버킷에 보이는 변화만 보인다 (§5.5). 사람이 카드에서 본다. 이점을 비용에만 두지 않는다: 이 컴퓨터의 부하가 없고, 병렬로 돌고, 이 컴퓨터가 꺼져도 진행한다 |
| 계정 제재 | 자동으로 반복해 보내는 것이 신호가 될 수 있다 | 동시 1개 (몰아 보내지 않는다), dot 하나, 기본 꺼짐. 사용자가 위험을 알고 켠다. 하루 상한은 사용자 결정으로 두지 않는다 |
| 비공개 API 변경 | 보내기나 관찰이 깨진다 | dots 와 같다. 공식 앱 버전이 바뀌면 다시 확인한다 |
| dot 이 봉투를 따르지 않는다 (Codex 세션을 연다) | Codex 사용량을 쓴다 | 봉투의 Codex 금지 줄 (§5.3). `observe` 가 thread 첨부를 보면 `dot_opened_codex` 로 보류한다 (§5.2). 사용량 기록 |
| dot 이 봉투를 따르지 않는다 (직접 일함, 다른 모델) | 결과의 질이 달라질 수 있다 | API 로 확인할 수 없다 (M0-2). 결과만 본다 (Q-43-7). dot 이 스스로 적은 subagent 보고는 기록만 한다 |
| 맥락이 섞인다 | 앞 작업의 내용이 다음 결과에 들어간다 | 모든 일이 같은 root thread 를 지나고, 일마다 따로 thread 를 여는 API 는 없다 (§3.1). 봉투가 작업을 독립으로 선언한다. 결과는 자료로만 쓴다. 완전히 막지는 못한다 |
| live 나 activity 의 모양이 바뀌거나 다르다 | 완료를 알지 못하거나 다른 턴, 다른 item 을 쓴다 | 완료는 봉투 뒤에 시작해 이 일의 답장을 보낸 끝난 턴만 쓴다. 턴 id 가 UUIDv7 이 아니면 끝을 정하지 않고 마감에 끝난다. item 은 봉투 id 를 가진 것만 쓴다 |
| 결과를 잘못 받아들인다 (사람 대화의 답, 예약 보고, 인용된 글) | 틀린 결과가 성공으로 기록된다 | 메시지로만 정한다: 보낸 뒤, dot 작성, `reply_to` 가 봉투 메시지 (§5.2.1). 아니면 보류한다 |
| 결과가 답장으로 오지 않는다 | 결과를 모은다고 할 수 없다 | 답장 묶음이 없으면 끝난 턴이 이 일에 묶이지 않아 마감에 끝난다. 순서로 추측하지 않는다. 다시 보내지 않는다. 사람이 방을 본다 |
| 접수 응답이나 일부 결과를 완료로 본다 | 결과의 일부만 받거나 다른 일의 결과를 붙인다 | 완료는 이 일의 끝난 턴 (`completed`) 으로만 정한다. `interrupted`, live `idle`, 방의 잠잠함은 쓰지 않는다. 봉투 뒤에 사람 메시지가 있으면 보류한다. 마감까지 없으면 끝난다 (§5.2.1). 남는 위험: dot 이 결과를 다 보내기 전에 턴을 `completed` 로 끝내는 모양 (측정 4 건에서는 없었다) |
| 기다리는 동안 설정이나 계정이 바뀐다 | 끈 백엔드나 다른 계정으로 보낸다 | 제출 때 결속, 보내기 바로 전에 보내기와 같은 자격 증명으로 재확인 (§5.4.1) |
| 여러 저장소가 같은 dot 을 쓴다 | 동시 1개와 회로가 깨진다 | P1 은 작업공간 하나만 허용한다 (§5.4) |
| 내용 반출 | 저장소 내용이 클라우드로 간다 | 저장소 켜기 규칙 (§5.4) |

## 11. 결정

| 번호 | 질문 | 상태 |
| --- | --- | --- |
| Q-43-1 | M0 봉투의 시작점 | **결정 (2026-12-16).** 사용자가 2026-12-15 에 쓴 지시문에서 시작했고, 사용자가 제안한 "Codex 를 호출하지 말고 자체 dots 서브에이전트로 진행하세요" 를 넣었다 (§5.3) |
| Q-43-2 | D-19 의 "실계정 쓰기는 매번 허락"을 위임 백엔드에 어떻게 적용하나 | **결정 (2026-12-17, 사용자).** M0 은 매번 허락했다. P3 부터는 사용자 정책과 저장소 정책으로 켠 저장소에서 상시 허락이다. 하루 상한은 두지 않는다. 배압은 동시 1건이다 |
| Q-43-3 | PR 자동 리뷰를 `dot_room` 에서 하나 | **미결.** 권장: 하지 않는다. `pr_review` 의 방어 격리 요구를 바꾸지 않는다 |
| Q-43-4 | plan 37 의 처분 | **미결.** 권장: 동결. 제거는 M0 뒤에 정한다 |
| Q-43-5 | `usage_ceiling_percent` 의 기본값 | **결정 (2026-12-17, 사용자).** 상한을 두지 않는다. 사용량 가드를 지우고 기록만 남긴다 (§5.5) |
| Q-43-6 | M0 에 사용량 실측을 두나 | **결정 (2026-12-16, 사용자).** 두지 않는다. 운영 중의 사용량 기록으로 본다. 사용자는 dot 자체 subagent 를 무료로 확인했다 |
| Q-43-7 | subagent 가 API 로 보이지 않을 때 M0-1 을 어떻게 판정하나 | **결정 (2026-12-16, 사용자).** API 로 모델을 읽는 길(3-a)을 먼저 찾고, 없으면 모델을 확인하지 않고 결과만 본다(3-c). 길이 없었으므로 결과만 본다. M0-2 는 게이트에서 뺀다 |

## 12. 확인하지 않은 것

M0 (§6.1) 뒤에도 남은 것이다.

- dot 자체 subagent 의 모델, effort, 병렬 실행. API 로 보이지 않는다. dot 이 스스로 적은 보고만 있다.
- heartbeat 가 Akra 가 보낸 봉투에도 같은 모양으로 오는지 (`progress.request_id` = 봉투 메시지 id). 사람 메시지에서만 보았다.
  `activity_topic_id` 가 언제 채워지는지도 보지 않았다.
- item 의 `status` 값 전체. `complete`, `cancelled` 만 보았다. topic 의 `needs_attention` 은 예약 작업에서 한 번 보았다. 위임
  중에 `needs_attention`, `failed`, 사람 확인 요청이 생기는 모양은 보지 않았다.
- topic 대화 API 의 목록이 item 의 `source_message_ids` 와 다른 까닭 (1 회).
- activity item 의 모양 (§5.2.1). 2026-12-16 에 한 번 읽었고, 2026-12-17 측정 4 건에서는 1 건에만 생겼다.
- live 의 끝난 턴 규칙 (§5.2.1) 은 측정 4 건으로 정했다. 위임 장부를 거친 자동 완료는 실계정 1 건으로 봤다 (2026-12-17).
  결과를 여러 메시지로 나눈 일과, 일하는 도중 사람이 방에 쓴 경우는 장부를 거쳐 보지 않았다.
  topic 목록의 다음 쪽(`next_cursor`)도 읽지 않았다.
- dot 이 답장 지시를 늘 따르는지. 답장 지시가 있는 봉투는 한 번 보냈다.
- 멈춤 요청이 dot 자체 subagent 도 멈추는지. Codex 세션의 subagent 만 확인했다.
- 두 번째 보내기 응답에 `request_admitted_at_ms` 가 없는 것이 중복 응답의 규칙인지 (한 번 관찰).
- 사용량 기록의 앞뒤 읽기는 실계정 1 건에서 고른 Codex 버킷의 표시 변화 0%p 를 읽었다 (2026-12-17). 0 이 아닌 변화는 보지 않았다.
- dot 줄의 맡기기는 글이 있는 가장 최근 사용자 메시지를 보낸다. 가장 최근 메시지가 이미지뿐이면 그 앞의 글을 보낸다. 막을지는
  정하지 않았다 (제안).
- dot 의 사용이 계정 사용량의 어느 버킷에 잡히는지. 사용자는 무료로 확인했고, M0 에서 재지 않았다 (Q-43-6). 사용량 기록은
  `unknown` 을 허용하는 모양으로 만든다.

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
모양이다. P3 에서 시안 A 를 제품으로 옮겼다: 값은 kernel 의 생성 타입이고, 시나리오는 시안 칸을 채우지 않는다. 제품의 dot 줄과
카드가 이 답을 읽는다.

### 시안

| id | 사용자가 보는 것 | 답하는 질문 | core 가 지원할 것 (§7) |
| --- | --- | --- | --- |
| A · 대화 카드 | 맡긴 일이 그 대화의 끝에 카드로 붙는다. 카드는 "dot 이 일하는 중", "결과 도착", "확인 필요" 로 바뀌고, 결과 글과 사용량 변화가 그 자리에 온다. 하위 작업은 보이지 않는다 | 잘 가는가, 사용량, 할 일. "어떻게 나누었는가" 에는 답하지 않는다 | 위임 상태, 결과 글, 사용량 변화 (P1 – P3). 화면은 하위 작업 목록과 P5 를 쓰지 않는다. M0-2 는 API 로 보이지 않아 게이트에서 뺐다 (§6.1). core 가 가장 작다 |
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
| 들어가는 길: 대화 위의 dot 줄 | `delegation_backends` 의 `dot_room` 상태, dot 이름, 계정 일치. ChatGPT 위임이 꺼져 있어도 dot 이 준비되면 Desktop 이 위임에 들어간다. **구현 (P3a):** `dot_room` 의 `state`, `reason`, `name`, `circuit`. dots 클라이언트가 없거나 붙은 작업공간의 경로에 dot 이 없으면 칸이 없다. 계정 일치는 백엔드 상태에 두지 않는다: dot 은 Codex 와 같은 자격 증명으로 보내므로 지금 계정과 늘 같다. "계정 다름" 은 그 대화 위임의 이유 `dot_account_mismatch` 로 보인다. **P3b:** Desktop 은 대화마다 가벼운 조회 `dot_backend` (같은 `dot_room` 칸만) 로 읽는다. `delegation_backends` 는 Codex 상태를 보려고 app-server 를 띄우므로 대화마다 부르지 않는다. dot 을 쓸 수 없는 동안 (멈춤, 회로) 30 초마다 다시 읽는다 | P1 (상태), P3a, P3 (Desktop) |
| "이 대화의 일을 dot 에 맡기기" | 대화의 마지막 요청으로 `submit_delegation` (백엔드 `dot_room`). 맡긴 일이 있거나 계정이 다르면 단추가 꺼진다. **구현 (P3a):** `submit_delegation` 의 `backend: "dot_room"` 은 그 위임의 경로를 dot 으로 좁힌다. 경로에 dot 이 없으면 `backend_not_in_route` 로 거절한다: 다른 백엔드로 보내지 않는다 | P3a, P3 |
| 대화 끝의 카드 (`conversation-end`) | 위임에 보낸 대화의 thread id 를 남기고, 그 값으로 위임을 읽는다. **구현 (P3a):** `submit_delegation` 의 인자와 `Delegation` 의 칸 `source_thread_id`. 같은 요청 키에 다른 대화를 주면 거절한다. "다시 맡기기" 도 같은 대화를 잇는다 | P3a, P3 |
| 카드의 상태 "dot 이 일하는 중", "결과 도착", "확인 필요" | 위임의 `state` (`running`, `succeeded`, `awaiting_human`) 와 `reason`. `running` 이면서 `reason = dot_needs_attention` 이면 "확인 필요" 신호를 함께 보인다. `awaiting_human` 의 이유는 `dot_needs_attention` (관찰 마감을 넘김) 이나 `dot_elicitation` 이다 (§5.2.1) | P1 |
| 보낸 때, "맡김 · 보내지 않음" | `created_at` 과 `delivery`. `not_sent` 이면 보낸 때로 쓰지 않는다 | P1 |
| 결과 글 | `delegation_result`: §5.2.1 로 받아들인 결과 메시지의 본문 | P1 |
| 계정 사용량 변화 | §5.5 의 사용량 변화. 같은 계정, 버킷, 창일 때만 숫자이고, 아니면 `unknown` ("잴 수 없었습니다"). **구현 (P3a):** `Delegation.dot_usage.points` (숫자, 잴 수 없으면 null). 칸이 없으면 재지 않았다. 앞뒤 원값 (시안의 "12% → 15%") 은 core 에 남기지 않는다 (§5.5): 카드는 차이만 보인다 | P2, P3a |
| "결과로 이어서 대화하기" | core 없음. Desktop 이 결과 글을 그 대화의 입력창에 인용으로 넣는다 (기존 인용과 같은 길) | P3 (Desktop) |
| "다시 맡기기" (`account-mismatch`) | `retry_delegation`. 보내기 전에 결속을 다시 확인한다 (§5.4.1). 계정이 아직 다르면 다시 `awaiting_human` 이다. **구현 (P3b) 에서 바꿈:** kernel 은 멈춘 위임 (`awaiting_human`) 을 다시 맡기지 않는다: `can_retry` 는 끝난 위임 (실패, 만료, 취소) 만이고, 취소는 `stop_pending` 이 풀린 뒤에야 다시 맡길 수 있다. 그래서 카드는 멈춘 위임에 "취소" (`cancel_delegation`) 를 보이고, 사용자는 dot 줄에서 새로 맡긴다 (지금 계정으로 묶는다). "다시 맡기기" 는 kernel 이 `can_retry` 를 준 끝난 위임에만 보인다. 멈춘 위임을 한 번에 다시 맡기는 kernel 동작은 제안이다 | P1 (재확인), P3 |
| 보내지 않은 위임 (`account-mismatch`) | `awaiting_human` 과 이유 `dot_account_mismatch`, 내 차례 목록 | P1 (§5.4.1) |
| 화면에 없음, 만들지 않음 | 하위 작업 목록, 모델, effort, 시각 (시안 B, C), subagent thread 열기 (P5) | - |
| 화면에 없음, 검증에만 씀 | M0-1, M0-3 – M0-5 (§6.1). M0-2 는 API 로 볼 수 없어 뺐다 (Q-43-7) | M0 |

걸어 보기: `cd desktop && npm run scenario -- 43-dot-delegation`. 대화 "시험 정리" 가 열린다. 화면은 제품의 dot 줄과 카드이다.
단계는 화면 위 띠의 "다음 단계" 로 바꾼다. "맡기기" 와 "취소" 의 명령은 시나리오에 답이 없다. "결과로 이어서 대화하기" 는
결과 글을 인용으로 입력창에 넣는다.

1. `start`: 열린 대화 위에 dot 줄이 보인다. 아직 맡긴 일이 없다.
2. `sent`: 일을 맡겼다. 대화 끝에 "dot 이 일하는 중" 카드가 붙는다.
3. `parallel`: dot 이 일을 둘로 나누었다. 카드는 그대로이다 (하위 작업은 보이지 않는다).
4. `result`: 카드가 "결과 도착" 으로 바뀌고, 결과 글과 계정 사용량 변화 `+3%p` 가 보인다. 앞뒤 원값은 core 에 남기지 않는다 (§5.5).
5. `account-mismatch`: 보내지 않았다. dot 줄은 "계정이 다름" 을, 카드는 이유와 "취소" 를 보인다. 취소한 뒤 dot 줄에서 지금
   계정으로 새로 맡긴다 (§13 core 범위 표의 "다시 맡기기" 줄).

이 계획이 더한 화면 파일 (계획을 버리면 지운다, plan 44 R4):

- 시나리오: 위 폴더의 `core.ts`, `scenario.ts`, 그리고 `docs/plan/screens/43-dot-delegation-A.png`. 시안 A 의 파일
  (`entry.tsx`, `variants/A.tsx`) 은 제품으로 옮긴 뒤 지웠다.
- 제품 (P3): `desktop/src/renderer/conversation/DotDelegation.tsx` (dot 줄, 카드, 읽기), `dotDelegationView.ts` 와 그 시험
  (값과 kernel 동작), `app.css` 의 `.dot-*`, `ConversationView.tsx` 와 `App.tsx` 의 연결, 주의 목록 다시 읽기
  (`kernelConnection.refreshAttention`). 대화 끝의 자리 `conversation-end` 는 제품에서 이 카드를 그린다.
- S4 에서 더한 코드는 P3 에서 지웠다 (`shared/dotDelegation.ts`, `work/dotDelegationView.ts`, 패널의 `DotDelegation`, 그 시험).
  위임 패널은 `dot_room` 을 백엔드 줄로만 보인다. `delegationHints.ts` 의 `delegationReasonHint` 는 카드가 쓴다.
