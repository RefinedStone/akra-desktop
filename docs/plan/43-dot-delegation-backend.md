# 43. dot 위임 백엔드: 병렬로 나눈 일을 dot 의 subagent 에 맡기기

상태: **Proposed**. 현재 제품 동작을 설명하지 않는다. · 기준일: 2026-12-16 (Asia/Seoul) ·
기준 커밋: `d78d4ccad` (`origin/dev`) ·
관련: [plan 29 위임 실행](29-akra-delegated-execution.md), [plan 37 ChatGPT thread PoC](37-chatgpt-thread-mirror-poc.md),
[plan 38 원격 tool host](38-remote-tool-host.md), [plan 40 목표 실행](40-goal-orchestration.md),
[dots 통합 설계](17-akra-desktop/reference/dots-integration.md), [결정 D-13, D-19](17-akra-desktop/03-decisions.md)

## 한 줄 요약

plan 29 위임에 백엔드 종류 `dot_room` 하나를 더한다. Akra 는 dot 의 메시지 방에 작업 봉투를 보낸다. dot 은 일을 병렬
하위 작업으로 나누어 subagent 에 맡기고, 결과를 표식 블록 하나로 돌려준다. 보내기, 실시간 상태, 방 읽기는 이미 있는
dots 코드를 쓴다. 장부, 경로, 대체, 소비자는 바꾸지 않는다. 시도마다 계정 사용량을 재고, 사용자가 정한 상한을 넘으면
경로에서 이 백엔드를 내린다.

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
3. 시도마다 계정 사용량의 차이를 장부에 적는다. 상한을 넘으면 회로를 연다 (§5.5).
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

- `send_room_message` 는 보낼 때마다 새 UUID 를 `request_id` 로 만든다 (`cloud_dots.rs` 의 `new_request_id`). 위임은 시도 id 로
  만든 값을 보내야 한다. 그래야 응답을 잃었을 때 같은 요청을 알아볼 수 있다.
- dot 의 thread 목록(`GET /tbo/{id}/threads`) 읽기는 실계정으로 확인했지만 port 메서드가 없다.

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
| `health` | `list_dots` 가 성공한다. 정책이 정한 dot 이 `active` 이고 `paused = false` 이며 메시지 방이 있다. 로그인 계정이 작업의 계정과 같다 |
| `dispatch` | live 상태가 일하는 중이 아닐 때만 보낸다. `request_id` 는 시도 id 로 만든다. 봉투(§5.3)를 보낸다. HTTP 응답의 `request_id` 가 같으면 `host_acknowledged` 이다 |
| `observe` | 방 메시지에 봉투 표식이 보이면 `message_observed`. live `working` 이면 `progress_observed`. `working` 에서 `idle` 로 바뀌고 결과 표식이 있으면 끝이다. live 가 끊기면 지금의 dots 규칙(최대 45초 다시 읽기)을 쓴다 |
| `collect` | 이 시도의 결과 표식 블록의 본문이다. 표식이 없으면 "모름"이다. 성공으로 꾸미지 않는다 |
| `stop` | 처음에는 지원하지 않는다. 뒤에 cloud host 의 `thread/stop` 을 쓸 수 있다 (실계정 쓰기, 허락 필요) |

- 보낸 뒤 응답을 잃으면 다시 보내지 않는다. 방을 읽어 표식을 찾는다 (plan 29 원칙 5).
- 결과는 자료이다. 지시문으로 실행하지 않는다 (plan 29 원칙 7).

### 5.3 작업 봉투

봉투는 dot 에게 보내는 글 하나이다. 다음을 담는다.

1. 작업 표식: 작업 id 와 시도 id.
2. 분할 지시: 일을 서로 독립인 하위 작업 2개 이상으로 나누고, 각 하위 작업을 subagent 에 맡긴다. dot 은 일을 직접 하지
   않는다. subagent 는 병렬로 나눌 수 있을 때만 뜨므로 하위 작업은 항상 2개 이상이다.
3. subagent 설정: 모델과 effort. 값은 정책 파일의 `[backend.dot_room]` 에 둔다. 코드에 쓰지 않는다.
4. 결과 형식: `<akra-result job="…" attempt="…">…</akra-result>` 블록 하나.

봉투의 문장은 M0-1 에서 정한다. 사용자가 실제로 쓴 지시문에서 시작한다 (Q-43-1).

### 5.4 정책

- `policy.rs` 의 허용 종류에 `dot_room` 을 더한다. 사용자 정책의 기본값은 꺼짐이다.
- **저장소 켜기가 필요하다 (새 규칙).** 지금은 사용자가 켠 백엔드를 저장소가 끄기만 한다. `dot_room` 은 저장소의 내용을
  클라우드로 보내므로, 사용자가 켜고 저장소 정책 파일도 켜야 경로에 들어간다 (plan 29 원칙 8).
- `tool_access` 는 `none` 이다. 이 값은 Akra 쪽 로컬 도구를 뜻한다. dot 이 클라우드에서 쓰는 도구는 이 값이 막지 않는다.
- 세션: dot 의 메시지 방은 하나이다. "새 세션"은 새 봉투를 뜻한다. 앞 작업의 맥락이 dot 에 남을 수 있다 (§10).
- 예산: `max_running = 1` (dot 하나는 한 번에 일 하나). `max_started_per_day` 기본값은 5 (제안).
- 정책 값 (제안): `dot` (dot id), `subagent_model`, `subagent_effort`, `usage_ceiling_percent`.

### 5.5 계량 가드

- 보내기 바로 전과 결과를 모은 바로 뒤에 로컬 app-server 의 `account/rateLimits/read` 를 부른다. 같은 계정이다.
- 창별 `used_percent` 의 차이를 시도 기록에 둔다.
- 한 시도의 차이가 `usage_ceiling_percent` 를 넘는 일이 연속 2번 생기면 `dot_room` 회로를 24시간 연다. 주의 항목 하나를 만든다.
  그동안 작업은 경로의 다음 백엔드로 간다.
- 한계: 값의 단위는 1 퍼센트 포인트이다. 작은 사용은 보이지 않는다. 같은 시간의 다른 사용(사용자의 Codex 대화 등)도 차이에
  들어간다. 이 오차는 회로를 일찍 여는 쪽으로만 작용한다.

## 6. M0 측정 게이트

코드를 만들기 전에 지금의 Gateway 명령과 손 확인으로 잰다. 보내기는 실계정 쓰기이므로 매번 사용자가 허락한다 (D-19).
결과의 원문은 저장소 밖 기록에 둔다. 이 문서에는 통과 여부만 적는다.

| # | 확인할 것 | 방법 | 통과 기준 |
| --- | --- | --- | --- |
| M0-1 발동 | 봉투가 subagent 를 매번 띄우는가. 모델의 정확한 이름도 cloud host 의 `model/list` 로 확인한다 | 같은 봉투를 10번 보낸다 | 10번 중 9번 이상 뜬다. 모델과 effort 가 지정한 값으로 남는다 |
| M0-2 보임 | Akra 가 subagent thread 와 그 모델을 읽는가 | `GET /tbo/{id}/threads`, cloud host `thread/read` | 모델 값을 읽을 수 있다 |
| M0-3 작업 자리 | subagent 가 무엇에 접근하는가 | (i) 공개 GitHub 저장소 읽기, (ii) tunnel connector 부르기, (iii) PR 만들기 | 결과로 소비자 범위를 정한다 (§8.3) |
| M0-4 멱등 | 같은 `request_id` 를 두 번 보내면 메시지가 하나만 생기는가 | 2번 보낸다 | 메시지가 하나이다 |
| M0-5 동시성 | dot 이 일하는 중에 보낸 메시지가 진행 중인 일에 섞이는가 | live 상태가 `working` 일 때 보낸다 | 결과로 `dispatch` 의 대기 규칙을 정한다 |

- 하나라도 통과하지 못하면 P1 을 시작하지 않는다. plan 37 은 동결 상태로 둔다.
- M0-4 가 통과하지 못하면 "응답을 잃은 보내기"는 항상 "모름"이 되고, 사람이 방을 보고 정한다.

## 7. 조각과 견적

가정: 1인과 AI 에이전트. 시험, 리뷰, CI 를 포함한다. 실계정 확인의 대기 시간은 뺀다. 숫자는 추정이다.

| 조각 | 내용 | 실계정 | 작업일 | 선행 |
| --- | --- | --- | --- | --- |
| M0 | §6 측정 | 보내기, 매번 허락 | 1 | - |
| P1 | `dot_room` adapter, 가짜 백엔드, 정책 종류, 저장소 켜기 규칙, `DotsPort` 에 `request_id` 인자와 `threads` 읽기. 기본 꺼짐 | 없음 | 3–5 | M0 |
| P2 | 계량 가드: 사용량 차이 기록, 회로, 주의 항목 | 없음 | 1–2 | P1 |
| P3 | 첫 소비자: 일반 위임 (D6 의 `akra kernel delegation submit_delegation`, Desktop 위임). 이 저장소 하나에서 켠다 | 허락 1번 | 1 | P2 |
| P4 (조건부) | plan 40 목표 작업의 실행 어댑터. M0-3 의 결과로 tunnel 또는 클라우드 PR 로 간다 | 허락 | 5–8 | P3, M0-3 |
| P5 | Desktop 위임 카드에서 subagent thread 를 읽기 전용으로 연다 (cloud host 를 다시 쓴다) | 없음 | 2–3 | P3 |

- 모든 조각은 kernel 시뮬레이션 시험을 통과한다. 시험은 가짜 백엔드와 가짜 시계를 쓴다. 모델 턴이 없다 (D-13).
- 비교: plan 37 의 B–D 남은 견적은 23–54일이고, DOM 대응이 월 1–3일 더 든다. 이 계획은 P1–P3 이 5–8일, P4 를 넣으면
  10–16일이다 (P5 제외).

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
- 켜기와 즉시 끄기는 정책 파일 하나이다.

## 10. 위험

| 위험 | 영향 | 대응 |
| --- | --- | --- |
| 서비스의 사용량 규칙이 바뀐다 | plan 37 과 같이 비용 이점이 사라질 수 있다 | 계량 가드가 경로를 내린다. 이점을 비용에만 두지 않는다: 이 컴퓨터의 부하가 없고, 병렬로 돌고, 이 컴퓨터가 꺼져도 진행한다 |
| 계정 제재 | 자동으로 반복해 보내는 것이 신호가 될 수 있다 | 하루 상한, 동시 1개, dot 하나, 기본 꺼짐. 사용자가 위험을 알고 켠다 |
| 비공개 API 변경 | 보내기나 관찰이 깨진다 | dots 와 같다. 공식 앱 버전이 바뀌면 다시 확인한다 |
| dot 이 봉투를 따르지 않는다 (직접 일함, 다른 모델) | 결과의 질과 사용량이 달라진다 | M0-1, M0-2 의 확인. 계량 가드 |
| 맥락이 섞인다 | 앞 작업의 내용이 다음 결과에 들어간다 | 봉투가 작업을 독립으로 선언한다. 결과는 자료로만 쓴다. 완전히 막지는 못한다 |
| 결과 표식이 없다 | 결과를 모은다고 할 수 없다 | `collect` 가 "모름"을 준다. 다시 보내지 않는다. 사람이 방을 본다 |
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
- `GET /tbo/{id}/threads` 가 subagent thread 를 보여 주는지, thread 에 모델과 effort 가 있는지.
- 서비스가 같은 `request_id` 를 하나의 메시지로 다루는지.
- dot 이 일하는 중에 온 메시지를 어떻게 다루는지 (진행 중인 일에 넣는지, 줄 세우는지).
- subagent 가 사용자의 connector(tunnel 포함)를 쓸 수 있는지.
