# 45. 입력창과 Akra 턴의 Codex 에서 dot 에 보내기: 모델과 effort, 대화 안의 dot 일

상태: **완료** (2026-12-18). 사람이 시안 B 를 골랐다 (2026-12-17). P1 (core 전부), P1b (app-server 의 `AKRA_HOME` 과 PATH, 설치 패키지의 `akra`), P2 (Desktop 시안 B) 를 구현하고, P3 실계정 확인을 했다 (2026-12-18, 사용자 허락: CLI 로 보낸 일이 그 대화에 보임, effort 를 바꾼 일, 줄, 결과 넘기기). 남은 확인: macOS·Windows 설치본에서 Gateway 의 셸이 번들 `akra` 를 찾는지, 서명 · 기준일: 2026-12-17 (Asia/Seoul) · 기준 커밋: `383460e0e` (`origin/dev`) ·
관련: [plan 43 dot 위임 백엔드](43-dot-delegation-backend.md), [plan 44 기획 화면 시나리오](44-plan-screen-scenarios.md),
[현재 제품의 dot 위임](../reference/current-product.md)

## 한 줄 요약

열린 Codex 대화의 입력창에서, 쓴 글을 Codex 대신 dot 에 보낸다. 보낼 때 dot subagent 의 모델과 effort 를 고른다. 고를 수
있는 값은 사용자 정책이 정한다. 한 대화의 dot 일 여럿을 그 대화에서 보고 관리하고, 결과는 사용자가 Codex 대화로 넘긴다.
core 는 `submit_delegation` 에 `dot_settings` 를 더하고, 위임 값에 보낸 글의 앞부분과 고른 값을 더한다. Akra 가 실행한
Codex 턴도 kernel skill 의 `akra` CLI 로 같은 명령을 보낸다. 그 일은 `CODEX_THREAD_ID` 로 그 대화에 묶이고, 사람이 보낸 일과
같은 자리에 보인다 (§5.7). 사람이 고른 화면은 시안 B (dot 칸 따로) 이다: 보내기는 늘 Codex 이고, "dot 에 보내기 ▾" 가
모델과 effort 를 고르는 창을 연다. dot 일은 Codex 대화에 끼우지 않고 옆 패널 "dot 일" 에서 보고 관리한다 (§11).

## 1. 사용자가 원하는 것 (요청 2026-12-17)

- 지금은 대화 위의 dot 줄이 그 대화의 마지막 요청만 dot 에 보낸다. 채팅을 보낼 때 dot 에 보낼 수 있어야 한다.
- 화면에서 모델을 고를 수 있어야 한다. 적어도 effort 는 고를 수 있어야 한다.
- 걱정: 기존 Codex 대화 화면과 어떻게 합치는가. dot 일을 어떻게 관리하는가. 결과를 어떻게 보이는가.
- 화면까지 기획에 넣고 시안 (A/B) 으로 보인다.
- 원칙 (사용자, plan 43 진행 중): 대화 글에 식별자를 넣는 것은 최소로 한다. 연결은 API 수준의 정보로 한다.
- 추가 요청 (2026-12-17): Akra 가 실행한 Codex 턴이 `akra` CLI 로 dot 을 부를 수 있어야 한다. 사람이 부르는 것과 같이,
  양방향 제어의 원칙에 따라 그 일은 그 대화방에도 보여야 한다.

## 2. 지금 구조 (2026-12-17 확인)

| 무엇 | 지금 | 이 계획에 주는 뜻 |
| --- | --- | --- |
| dot 줄 (`DotBar`) | 대화의 마지막 요청 (`lastRequest`: 글이 있는 가장 새 사용자 메시지) 을 보낸다. 첨부는 보내지 않는다 | 사용자가 보낼 글을 정하지 못한다. 입력창으로 옮긴다 |
| 입력창 (`Composer`) | Codex 로만 보낸다: 턴이 없으면 `turn/start`, 턴이 진행 중이면 `turn/steer`. 입력 방식 전환의 선례가 있다: ChatGPT PoC 의 "대화 / 목표" (`mode`, `editor`) | 보낼 곳을 고르는 칸을 둘 수 있다 |
| Codex 의 모델과 effort | `NextTurnSettings` 가 app-server `model/list` 로 고른다. 고른 값은 다음 턴부터 이어진다 | dot 의 고르기와 다르다. 섞지 않는다 (§3) |
| 위임 접수 (`submit_delegation`) | 칸: `instruction`, `idempotency_key`, `session`, `source_thread_id`, `backend` 등. 모델과 effort 칸이 없다. Rust 의 명령은 `deny_unknown_fields` 이다 | 새 칸이 필요하다. 옛 Gateway 는 새 칸을 거절한다 (§5.2) |
| dot 값의 출처 | 사용자 정책 `[backend.dot_room]` 의 `subagent_model`, `subagent_effort` 하나씩이다. 접수 때 `DotRoute` 로 묶어 장부에 둔다 | 고를 값의 목록이 없다 (§5.1) |
| 보내기 직전 확인 (`binding_problem`) | 장부의 `DotRoute` 전부를 지금 정책과 비교한다. 다르면 `dot_binding_changed` 로 보내지 않는다 | 고른 값을 `DotRoute` 에 넣으면 이 확인에 걸린다. 따로 둔다 (§5.3) |
| 봉투 | 모델과 effort 를 봉투의 글로 요청한다. dot API 에 모델 칸이 없고, dot 은 모델 목록을 주지 않는다 (`model_options` 가 빈 값) | 고른 값은 요청이다. Akra 는 subagent 가 그 값으로 돌았는지 보지 못한다 (plan 43 M0-2) |
| 위임 값 (`Delegation`) | 보낸 글이 없다. 장부의 `instruction` 열에는 있다 | 한 대화에 일이 여럿이면 화면이 일을 구별하지 못한다 (§5.4) |
| 줄 | 정책 `max_concurrent = 1`. 앞 dot 일이 끝날 때까지 다음 일은 `queued` 로 기다린다 | 두 번째 일은 바로 줄에 선다. 바꾸지 않는다 |
| 멈춤 | Akra 는 dot 의 일을 멈출 수 없다. `cancel_delegation` 은 Akra 의 기록만 끝낸다. 지금의 취소는 보내기가 먼저 시작되어도 그 일을 취소로 끝낸다 (경합에서 진 뒤 다시 읽고, 끝나지 않은 일이면 취소한다) | "취소" 는 보내지 않은 일에만 보이고, 보내지 않았을 때만 취소한다 (§5.5) |
| 위임 목록 (`delegations`) | 입력 칸이 없다. 장부 전체의 새 100 건을 준다. `current_backend` 는 마지막 시도에서 구하므로, 시도가 없는 줄의 일은 null 이다 | 대화의 일을 이 목록에서 거르면 줄의 일이 빠지고, 오래된 일이 잘린다 (§5.4) |
| 접수 때의 dot | Gateway 는 접수 때의 정책으로 `DotRoute` 를 정한다. 화면이 본 dot 과 같은지 보지 않는다 | 사람이 본 dot 과 다른 dot 에 갈 수 있다 (§5.2) |
| 대화 끝의 카드 (`DotCard`) | 그 대화의 마지막 위임 하나만 보인다 | 지운다. 옆 패널 "dot 일" 의 목록이 일 여럿을 보인다 (시안 B) |
| 결과 잇기 | "결과로 이어서 대화하기" 는 결과 글을 입력창에 인용한다. Codex thread 를 바꾸지 않는다 (`thread/inject_items` 를 쓰지 않는다) | 그대로 쓴다. 이름은 "Codex 에 넘기기" 로 바꾼다 |
| dot 이 받는 글 | 봉투는 "앞의 대화와 상관없는 새 작업" 이다. 입력창의 글만 간다 | 화면이 이것을 보낼 때 알린다 (§5.6) |
| Akra 턴의 kernel skill | Gateway 가 띄우는 app-server 에 생성된 skill `akra-kernel` 을 넣는다 (`kernel_skill.rs`). Codex 는 이 skill 로 `akra kernel delegation submit_delegation` 과 위임 조회를 안다. 위임의 설명은 아직 "text-only ChatGPT delegation" 이다 | 입구는 이미 있다. skill 을 만드는 spec 의 설명을 고친다 (§5.7) |
| Akra 턴의 환경 (실측 2026-12-17, 턴 1 개) | Gateway 를 거친 턴의 셸에서: `akra` 실행 파일이 PATH 에 없다. `CODEX_THREAD_ID` 는 그 턴의 thread id 와 같다. turn id 의 환경 변수는 없다. `AKRA_*` 변수는 없다: app-server 의 환경은 허용 목록으로 거르고, `AKRA_HOME` 은 목록에 없다. Desktop 패키지는 `akra-gateway` 만 넣는다 | `akra` 를 넣고 `AKRA_HOME` 을 넘긴다. 대화는 `CODEX_THREAD_ID` 로 묶는다 (§5.7) |
| sandbox (실측 2026-12-17) | Akra 는 `thread/start` 에서 sandbox 를 바꾸지 않는다: 사용자의 Codex 설정을 쓴다. 위 턴은 `dangerFullAccess` 였고 Gateway socket 에 닿았다. `codex sandbox` (0.172.0) 의 `:workspace`, `:read-only` 에서는 같은 모양의 Unix socket 연결이 `EPERM` 이다 | sandbox 를 쓰는 대화의 Codex 는 dot 에 보내지 못한다. 제한으로 둔다 (Q-45-7) |
| 위임 명령의 종류 | `submit_delegation` 과 위임 조회는 runtime 명령이다: Gateway 가 있어야 한다. CLI 의 기록은 입구를 `caller: akra-cli` 로만 남긴다. CLI 는 문자열이 아닌 칸을 JSON 글로 받는다 | 보낸 쪽 (사람, 이 대화의 Codex 턴) 을 따로 기록한다. `dot_settings` 에 새 CLI 옵션은 필요 없다 (§5.7) |
| 화면 갱신 | Desktop 은 대화를 열 때와 자기 단추를 누른 뒤에만 위임을 읽는다. kernel 이벤트에 위임 변경이 없다 | 다른 입구가 보낸 일이 바로 보이지 않는다. 이벤트를 더한다 (§5.7) |

## 3. 범위

목표:

- G1. 입력창에 쓴 글을 dot 에 보낸다.
- G2. 보낼 때마다 dot subagent 의 모델과 effort 를 고른다. 값은 사용자 정책이 허락한 것이다.
- G3. 한 대화의 dot 일 여럿을 그 대화에서 보고 관리한다: 줄, 진행, 결과, 보내기 전 취소.
- G4. 사용자가 결과를 Codex 대화로 넘긴다.
- G5. Akra 가 실행한 Codex 턴이 `akra` CLI 로 dot 에 보내고 조회한다. 그 일은 그 대화방에, 사람이 보낸 일과 같은 자리에
  보인다 (양방향 제어, [공통 계약 §9.1](../reference/bidirectional-control.md#91-입구-대응표)).

범위 밖:

- Codex 의 다음 턴 설정. dot 의 고르기는 Codex thread 의 모델과 effort 를 바꾸지 않는다. Codex 의 프롬프트별 설정은 PR #3772
  가 따로 다룬다.
- 앞 대화를 dot 에 저절로 붙이기 (Q-45-3).
- 결과를 Codex thread 에 저절로 넣기 (`thread/inject_items`) (Q-45-4).
- 동시 2건 이상, 첨부 (이미지, 파일) 를 dot 에 보내기.
- sandbox (`workspace`, `read-only`) 를 쓰는 대화의 Codex 턴에서 보내기 (Q-45-7).
- Codex 에 주는 dynamic tool (`item/tool/call`). 도구 등록 (`thread/start.dynamicTools`) 이 실험 API 에만 있고, 새 thread 에만
  된다 (2026-12-17, codex 0.172.0 의 안정·실험 schema 비교). Akra 의 연결은 `experimentalApi: false` 이다.
- subagent 가 고른 값으로 돌았는지 확인하기. API 로 볼 수 없다 (plan 43 M0-2).

## 4. 사용자 흐름

1. 사용자가 Codex 와 대화한다.
2. 입력창에 글을 쓴다. 보내기 옆의 "dot 에 보내기 ▾" 를 누른다 (시안 B).
3. 모델과 effort 를 고른다. 처음 값은 정책의 기본값 (`subagent_model`, `subagent_effort`) 이다.
4. 보낸다. Desktop 은 `submit_delegation` 을 보낸다: `backend: "dot_room"`, `source_thread_id` (이 대화), `dot_settings`.
5. 앞 dot 일이 끝나지 않았으면 새 일은 줄에 선다. 앞 일이 끝나면 kernel 이 보낸다.
6. 결과가 오면 사용자는 "Codex 에 넘기기" 로 결과를 입력창에 인용한다. 사용자가 보고 Codex 에 보낸다.
7. 대화 위의 dot 줄은 없앤다. dot 의 상태 (준비, 멈춤, 꺼짐) 는 입력창의 dot 고르기에 보인다. dot 을 쓸 수 없으면 고르기를
   끄고 이유를 보인다.

## 5. core 변경

### 5.1 정책: 고를 수 있는 값

- 사용자 정책 `[backend.dot_room]` 에 목록 `subagent_models`, `subagent_efforts` 를 더한다. 값의 규칙은 지금의
  `subagent_model` 과 같다 (영숫자와 `-._~`, 128 자 이하).
- 목록이 없으면 고를 값은 기본값 하나이다. 지금 동작과 같다.
- 기본값 (`subagent_model`, `subagent_effort`) 은 목록 안에 있어야 한다. 아니면 정책 오류이다.
- 저장소 정책에는 두지 않는다. dot 의 값은 사용자 정책에만 둔다 (plan 43 §5.4).
- 정책에 두는 이유: dot 은 모델 목록을 주지 않는다. Akra 는 이름을 지어내지 않는다. 사용자가 쓰는 이름을 적는다.

### 5.2 접수: `dot_settings`

- `submit_delegation` 에 선택 칸 `dot_settings: { model?, effort? }` 를 더한다. 빈 칸은 기본값이다.
- `backend` 가 `dot_room` 이 아니면 거절한다.
- 값이 정책 목록에 없으면 거절한다. 다른 값으로 바꾸어 보내지 않는다.
- 같은 요청 키로 다시 보내면 `dot_settings` 도 같아야 한다. 다르면 거절한다 (지금의 글, 대화 비교와 같다).
- 장부는 `dot_settings` 를 `DotRoute` 와 따로 둔다 (새 열). 이유는 §5.3 이다.
- 다시 맡기기 (`retry_delegation`) 는 같은 `dot_settings` 를 쓴다.
- CLI 는 이 칸을 JSON 글로 받는다: `--dot-settings '{"effort":"high"}'`. 새 CLI 옵션은 만들지 않는다.
- 사람이 본 dot: `submit_delegation` 에 선택 칸 `expected_dot_target` 을 더한다. 값은 `dot_backend` 가 준 `target_version`
  (§5.4) 이다. kernel 은 접수 때 정한 `DotRoute` 의 판을 이 값과 비교한다. 다르면 아무것도 장부에 넣지 않고
  `dot_target_changed` 로 거절한다. Desktop 은 글을 입력창에 남기고 `dot_backend` 를 다시 읽어 새 dot 을 보인다. 사람은 다시
  보낸다. CLI 는 이 칸을 쓰지 않아도 된다: Codex 턴은 dot 의 이름을 보고 고르지 않는다.
- 옛 Gateway: 명령이 `deny_unknown_fields` 이므로 새 칸을 거절한다. Desktop 은 `dot_backend` 의 답에 `choices` (§5.4) 가
  있을 때만 고르기를 보이고 `dot_settings` 를 보낸다. 새 능력 표시는 더하지 않는다.

### 5.3 보내기 직전 확인

- `binding_problem` 은 그대로이다. `dot_settings` 는 `DotRoute` 밖에 있으므로 이 비교에 들어가지 않는다.
- 보내기 직전에 `dot_settings` 의 값이 지금 정책 목록에 아직 있는지 본다. 없으면 보내지 않고 `awaiting_human`
  (`dot_binding_changed`) 로 둔다. 사용자는 그 일을 취소 (보내지 않음, §5.5) 하고 새로 보낸다. 줄에서 기다리는 동안 정책이
  바뀐 경우이다. 이 일은 `delivery` 가 `not_sent` 이다.
- 봉투: `dot_settings` 가 있으면 그 값을, 없으면 `DotRoute` 의 값을 쓴다. 봉투 글의 모양은 바꾸지 않는다.

### 5.4 위임 값과 dot 상태

- `Delegation` 에 칸을 더한다:
  - `dot_settings: { model, effort }`: 봉투에 쓴 값이다. `dot_room` 위임에만 있다.
  - `instruction_preview`: 보낸 글의 앞 200 자이다. 한 대화에 일이 여럿이면 사용자는 일을 글로 구별한다.
  - `requested_backend`: 접수 때 정한 백엔드이다. 시도가 생기기 전 (줄의 일) 에도 있다. `current_backend` 는 그대로
    마지막 시도의 값이다.
- 대화의 일 목록: `delegations` query 에 선택 입력 `source_thread_id`, `backend`, `before_id` (앞 페이지의 마지막 일의 id.
  장부의 순서로 자른다: 같은 시각의 일과 시계 조정에도 빠지거나 겹치지 않는다. 처음 계획은 `created_at` 이었다) 를 더한다. 장부는 이 값으로 먼저 거르고 100 건씩 나눈다. 그래서 장부의 다른 일이 많아도 그 대화의 일이 빠지지 않는다.
  장부에 두 열 (`source_thread_id`, `requested_backend`) 과 index 를 둔다. 입력이 없으면 지금처럼 새 100 건이다.
- 전체 글은 장부에 있다. 화면은 앞부분만 쓴다. 전체 글을 읽는 query 는 제안이다.
- `dot_backend` 와 `delegation_backends` 의 `dot_room` 에 `choices: { models, efforts, default_model, default_effort }` 를
  더한다. 같은 곳에 `target_version` 을 더한다: 지금 정책이 정하는 `DotRoute` (계정의 지문, dot, 방, 기본값, 목록) 의 판이다.
  뜻 없는 값이고, 계정과 dot 의 식별자를 드러내지 않는다.

### 5.5 줄과 관리

- 바꾸지 않는다: dot 은 동시 1건이고 뒤 일은 `queued` 로 기다린다. 공통 하루 예산 (`max_started_per_day`, 기본 20) 과
  `max_running` (기본 2) 도 그대로이다.
- 취소 (보내지 않음): `cancel_delegation` 에 선택 칸 `only_if_not_sent: true` 를 더한다. 장부는 보내기의 예약과 같은 비교
  교체 (같은 행) 에서, `delivery` 가 아직 `not_sent` 이고 일이 끝나지 않았을 때만 취소한다. 보내기가 먼저 시작되었으면
  취소하지 않는다: 지금의 위임 값을 이유 `already_sent` 와 함께 돌려준다. Desktop 은 "이미 dot 에 보냈습니다" 를 보이고 그 일을
  계속 본다.
- 화면은 끝나지 않았고 `delivery` 가 `not_sent` 인 일에만 "취소 (보내지 않음)" 를 보인다: 줄의 일 (`queued`) 과 보내기 전에
  멈춘 일 (`awaiting_human`, §5.3). 보낸 일은 Akra 가 멈출 수 없으므로 취소를 보이지 않는다.
- 칸이 없으면 지금의 취소와 같다 (CLI 와 옛 Desktop).

### 5.6 dot 이 받는 글

- 입력창의 글만 간다. 봉투의 규칙 ("앞의 대화와 상관없는 새 작업") 은 그대로이다. 화면은 보낼 때 이것을 알린다.
- 사용자는 앞 대화의 일부를 인용해 글에 넣을 수 있다 (지금의 인용 기능).
- 첨부가 있으면 dot 에 보내지 않고 "dot 에는 글만 보냅니다" 를 보인다.
- 대화 글에 식별자를 넣지 않는다. 일과 대화는 `source_thread_id` 로, 일과 결과는 `request_id` 와 `reply_to` 로 잇는다
  (plan 43 그대로).

### 5.7 Akra 턴의 Codex 가 보낼 때

입구를 새로 만들지 않는다. Codex 는 kernel skill 이 알려 준 `akra` CLI 로 같은 `submit_delegation` 을 보낸다. 그래서 사람의
입력창과 Codex 턴이 같은 장부, 같은 줄 (동시 1건), 같은 하루 예산을 쓴다.

1. 실행 파일과 home: Desktop 패키지에 `akra` CLI 를 `akra-gateway` 옆에 넣는다. Gateway 가 app-server 를 띄울 때 그 폴더를
   PATH 앞에 넣고 `AKRA_HOME` 을 넘긴다. 그래서 턴의 CLI 가 그 턴을 띄운 Gateway 와 같은 home 을 본다.
2. 대화 묶기: CLI 의 `submit_delegation` 에 `source_thread_id` 가 없고 환경에 `CODEX_THREAD_ID` 가 있으면, CLI 가 그 값을
   `source_thread_id` 로 쓴다. 측정에서 이 값은 턴의 thread id 와 같았다. 대화 글에 식별자를 넣지 않는다.
3. 보낸 쪽: `Delegation` 에 `origin` 칸을 더한다: `human` (Desktop 입력창) 또는 `agent_turn` (`CODEX_THREAD_ID` 가 있는 CLI).
   화면 표시에만 쓴다. 권한 판단에는 쓰지 않는다: 이 값은 스스로 밝히는 값이다
   ([공통 계약 §1.3](../reference/bidirectional-control.md#13-호출-주체와-권한)). turn id 는 환경에 없으므로 남기지 않는다.
4. skill: spec 의 위임 설명을 고친다. 그러면 생성되는 skill 이 바뀐다: `backend: dot_room`, `dot_settings`, 대화는 CLI 가
   묶음, 한 번에 1 건이고 뒤 일은 줄에서 기다림, 보낸 일은 멈출 수 없음, 결과는 `query delegation_result` 로 읽음.
5. 화면 갱신: kernel 이벤트에 위임 변경 (`delegations`: 생김, 상태 바뀜) 을 더한다. Desktop 은 이 이벤트를 받으면 열린 대화의
   목록을 다시 읽는다. 그래서 Codex 턴이 보낸 일이 그 대화방에 바로 보인다.
6. 결과: Codex 는 같은 턴에서 조회로 결과를 읽을 수 있다. 턴이 끝난 뒤에 온 결과는 사람이 "Codex 에 넘기기" 로 넘긴다. 결과로
   새 턴을 저절로 시작하지 않는다 (Q-45-4). skill 은 "접수 뒤 턴을 끝낸다" 를 권한다 (Q-45-6).
7. 제한: 위임 명령은 runtime 명령이다. sandbox 가 Gateway socket 을 막으면 CLI 는 "Gateway 에 닿지 못함" 을 돌려준다. 이것을
   현재 제품 문서에 적는다.

## 6. Desktop 변경 (시안 B)

- 대화 위의 dot 줄 (`DotBar`) 과 대화 끝의 카드 (`DotCard`) 를 지운다. Codex 대화에는 dot 일을 끼우지 않는다. plan 43 에서
  고른 대화 카드 (plan 43 §13 시안 A) 를 이 계획이 옆 패널로 바꾼다.
- 입력창: 보내기 단추는 늘 Codex 이다. 옆의 "dot 에 보내기 ▾" 가 작은 창 (모델, effort 단추, "보내기" 또는 "줄에 세우기") 을
  연다. 보낼 때마다 고른다. 창은 dot 이 받는 글 (입력창의 글만, 앞 대화 없음) 을 알린다. dot 을 쓸 수 없으면 단추를 끄고
  이유를 보인다.
- 입력창 위의 줄: 이 대화의 일의 수 ("dot 일 2 · 진행 1 · 결과 1") 와 "dot 일 보기" 이다. 일이 없으면 줄이 없다.
- 옆 패널 "dot 일" (새 패널 종류): 이 대화의 일 목록, 오래된 것부터. 일마다 상태, 고른 값, 보낸 글, 시각, 결과,
  "Codex 에 넘기기", "복사", 보내기 전의 일에는 "취소 (보내지 않음)". 일을 처음 보내면 패널이 열린다.
- 대화의 dot 일: `delegations` 를 `source_thread_id` (이 대화) 와 `backend: dot_room` 으로 거른 답이다 (§5.4). 앞 페이지는
  `before_id` 로 읽는다.
- 보낼 때 `expected_dot_target` 을 같이 보낸다. `dot_target_changed` 이면 글을 남기고 새 dot 을 보인다 (§5.2).
- "취소 (보내지 않음)" 는 `only_if_not_sent` 로 보낸다. `already_sent` 이면 그 일을 보낸 일로 다시 그린다 (§5.5).
- 보내기는 새 요청 키의 `submit_delegation` 이다. 접수되면 입력창을 비운다. 거절되면 글을 남기고 이유를 보인다.
- "Codex 에 넘기기" 는 지금의 인용 (`quoteIntoDraft`) 이다.
- 다른 입구 (CLI, Akra 턴의 Codex) 가 보낸 일도 같은 목록에 보인다. `origin = agent_turn` 이면 "Codex 가 보냄" 을 보인다.
  위임 변경 이벤트 (§5.7) 를 받으면 목록과 일의 수를 다시 읽는다. 패널은 저절로 열지 않는다: 사람은 줄의 수로 안다.
- plan 43 의 카드 코드와의 관계: `dotCardView` (위임 상태를 badge, 글, 단추로 바꿈) 와 인용 경로는 패널의 일마다 그대로
  쓴다. `threadDelegation` (마지막 하나) 과 `useThreadDot` (위임 하나의 상태, 읽기, 결과) 은 대화의 위임 목록을 다루도록
  바꾼다. `DotBar`, `DotCard`, `lastRequest`, `dotBarView` 는 지운다. kernel 은 처음부터 위임 하나를 따로 다루므로 바꿀 것이
  없다.

## 7. 조각과 견적

| 조각 | 내용 | 견적 |
| --- | --- | --- |
| P1 core | §5 전부: 정책 목록, `dot_settings` 의 접수와 장부와 봉투와 다시 맡기기, 보내기 직전 확인, `Delegation` 의 새 칸 (`dot_settings`, `instruction_preview`, `origin`, `requested_backend`), `choices`, `target_version` 과 `expected_dot_target`, `delegations` 의 거르기와 페이지, 보내지 않았을 때만의 취소, CLI 의 `CODEX_THREAD_ID` 기본값, 위임 변경 이벤트, spec 의 위임 설명 (skill), 생성 타입. kernel 시뮬레이션 시험은 그대로 통과한다 | 중상 |
| P1b 패키지와 환경 | Desktop 패키지에 `akra` CLI. Gateway 가 띄우는 app-server 의 PATH 와 `AKRA_HOME`. 턴의 셸에서 `akra` 와 Gateway 에 닿는지 보는 시험 (모델 턴 없이: 가짜 app-server 의 환경) | 소 – 중 |
| P2 Desktop | 시안 B 의 화면 (§6): "dot 에 보내기 ▾" 와 고르기 창, 입력창 위의 줄, 옆 패널 "dot 일", dot 줄과 대화 카드 삭제, 화면 시험 (`npm run e2e`), 현재 제품 문서 | 중 |
| P3 실계정 확인 | 사용자가 허락한 뒤에만: effort 를 바꾼 일 하나, 두 번째 일의 줄, 결과 넘기기, Akra 턴의 Codex 가 CLI 로 보낸 일이 그 대화에 바로 보이는지. 원시 결과는 private-notes 에만 둔다 | 소 |

## 8. 위험

- 결과를 놓침 (시안 B): 결과는 대화가 아니라 옆 패널에 온다. 패널을 닫아 두면 사람이 결과를 늦게 볼 수 있다. 줄이는 방법:
  입력창 위의 줄이 "결과 n" 을 보인다.
- 고른 값을 dot 이 따르는지 Akra 는 보지 못한다. 값은 봉투 글의 요청이다. 정책 목록에 dot 이 모르는 이름이 있으면 dot 이
  다른 모델을 쓸 수 있다.
- 옛 Gateway 와 새 Desktop: §5.2 의 방법으로 고르기를 숨긴다. 그때 Desktop 은 기본값으로 보낸다.
- Codex 가 결과를 기다리며 같은 턴에서 조회를 되풀이하면 토큰을 쓴다. dot 일은 몇 분이 걸린다. skill 에 "접수 뒤 턴을
  끝낸다" 를 적는다 (Q-45-6).
- Codex 턴은 사람의 확인 없이 dot 에 보낸다 (사용자 설정이 `approval: never` 일 때). 막는 것은 사용자의 dot 정책 (켬),
  동시 1건, 하루 예산이다. 사람은 그 대화방에서 "Codex 가 보냄" 과 줄을 보고, 보내기 전의 일을 취소한다.
- `PATH` 와 `AKRA_HOME` 을 app-server 에 넘기면 모든 턴의 명령이 이 값을 본다. 두 값은 비밀이 아니다.

## 9. 결정

- Q-45-1 시안: **B · dot 칸 따로** (사용자 결정 2026-12-17, §11).
- Q-45-2 모델도 고르는가, effort 만인가. 제안: 둘 다 둔다. 모델 목록이 하나이면 모델 고르기는 숨긴다.
- Q-45-3 앞 대화를 dot 에 붙이는가. 제안: 붙이지 않는다. 봉투의 규칙 그대로이고, 사용자가 인용으로 고른다.
- Q-45-4 결과를 Codex 에 저절로 넣는가. 제안: 넣지 않는다. 사용자가 보고 넘긴다.
- Q-45-5 (시안 A 의 보낼 곳 전환) 해당 없음: 시안 B 를 골랐다.
- Q-45-6 Akra 턴의 Codex 는 같은 턴에서 결과를 기다리는가. **기다리지 않는다** (사용자 결정 2026-12-17). 접수를 알리고 턴을
  끝낸다. 결과는 그 대화의 dot 일에 오고, 사람이 넘긴다.
- Q-45-7 sandbox 를 쓰는 대화의 Codex 도 보내게 하는가. **이번에는 하지 않는다** (사용자 결정 2026-12-17). 필요해지면 승인
  요청으로 sandbox 밖에서 CLI 를 돌리는 길이나, 안정 API 가 된 뒤의 dynamic tool 을 다시 본다.

## 10. 확인하지 않은 것

- dot 이 봉투의 모델과 effort 를 따르는지 (plan 43 M0-2, API 로 볼 수 없다).
- 정책 목록에 적을 모델 이름. plan 43 M0-1 의 제안 (cloud host 의 `model/list`) 은 아직 하지 않았다.
- 두 번째 일의 줄이 실계정에서 끝까지 가는지 (P3).
- Finder 로 띄운 앱 설치본의 Gateway 가 받는 PATH. 이번 측정은 셸에서 띄운 Gateway 이다.
- 네트워크를 켠 `workspace` sandbox 에서 Gateway socket 에 닿는지. `codex sandbox` 의 설정 덮어쓰기가 profile 에 적용되지
  않아 시험하지 못했다.

## 11. 사용자 화면

plan 44 의 규칙으로 쓴다. 기존 앱은 실제 코드로 그리고, 바뀌는 곳만 시안으로 그린다. 이 계획은 제품에 자리 두 개를 더한다:
`conversation-top` (대화 위의 dot 줄) 과 `composer` (열린 대화의 입력창). 제품에서는 표가 비어 있으므로 화면이 바뀌지 않는다.

Akra 턴의 Codex 가 보낸 일도 패널 목록에서 사람이 보낸 일과 같은 모양으로 보이고, "Codex 가 보냄" 만 다르다. 시나리오에는
이 일이 없다: 표시는 P2 에서 목록 줄에 더한다.

사용자의 질문:

- 이 글을 Codex 와 dot 중 어디에 보내는가? 실수 없이 고를 수 있는가?
- dot 에 어떤 모델과 effort 를 요청하는가?
- 이 대화에서 dot 에 맡긴 일이 몇 개이고, 각각 어디까지 왔는가?
- 결과를 어떻게 보고 Codex 대화로 잇는가?

시나리오: `desktop/scenarios/45-dot-composer/scenario.ts`. 단계는 `compose` (쓰기), `pick` (dot 과 값 고르기), `sent` (첫 일이
일하는 중, 입력창에 두 번째 요청), `queued` (두 번째 일이 줄에 섬), `result` (첫 결과 도착, 두 번째 일이 일하는 중),
`handoff` (결과를 Codex 입력창에 넘김) 이다. 값은 같은 폴더의 `core.ts` 이고, `Proposed` 가 붙은 타입은 이 계획이 제안하는
core 칸이다. 시안은 눌러서 흐름을 걷는다: `pick` 에서 보내면 `sent`, `sent` 에서 두 번째 요청을 보내면 `queued` 이고 4 초
뒤 `result` 로 간다. 결과의 "Codex 에 넘기기" 는 `handoff` 로 간다. 고른 뒤 시나리오에는 시안 B 만 남았다.

### 시안

| id | 사용자가 보는 것 | 답하는 질문 | core 가 지원할 것 (§7) |
| --- | --- | --- | --- |
| A · 대화 안에 섞기 | 입력창 위에 "보낼 곳 `[Codex \| dot]`" 이 있다. dot 을 고르면 입력창 테두리가 바뀌고 모델과 effort 고르기와 "dot 에 보내기" 가 보인다. 고른 곳은 바꿀 때까지 남는다. 보낸 글은 dot 표시와 고른 값과 함께 대화에 들어가고, 그 아래 카드가 "줄에 섬", "dot 이 일하는 중", "결과 도착" 으로 바뀐다. Codex 의 턴과 dot 일이 한 흐름에 시간 순서로 있다 | 넷 모두. 대화 하나만 보면 된다. 보낼 곳을 실수할 수 있다 | §5 전부. Desktop 은 대화의 가상 목록에 dot 항목을 끼운다 (P2 가 크다) |
| B · dot 칸 따로 | 보내기는 늘 Codex 이다. 옆의 "dot 에 보내기 ▾" 가 작은 창 (모델, effort 단추, 보내기) 을 연다. Codex 대화는 그대로이다. 입력창 위에 "dot 일 2 · 진행 1 · 결과 1" 이 있고, 옆 패널 "dot 일" 이 이 대화의 일 목록 (상태, 고른 값, 보낸 글, 결과, "Codex 에 넘기기") 을 보인다 | 넷 모두. 보낼 곳 실수가 없다. 결과를 보려면 옆 패널을 본다 | §5 전부. Desktop 은 옆 패널 하나를 더한다. 대화 목록은 바꾸지 않는다 |

고른 시안 B 의 그림 (`result` 단계). A 의 그림과 코드는 고른 뒤에 지웠다. 비교한 그림은 고른 근거의 댓글에 남아 있다.

![시안 B: Codex 대화는 그대로이고 옆 패널 dot 일 에 일 목록과 결과가 있다](screens/45-dot-composer-B.png)

고른 시안: B

고른 근거: [PR #3846 의 선택 댓글](https://github.com/RefinedStone/akra-desktop/pull/3846#issuecomment-7800356410). 사람이
두 시안을 본 뒤 B 로 정했다. 따로 적은 이유는 없다.

### core 범위

| 화면 요소 | core 가 줄 값이나 동작 | 조각 |
| --- | --- | --- |
| "dot 에 보내기 ▾" 와 dot 의 상태 | `dot_backend` 의 `dot_room` (`state`, `reason`, `name`). 지금 값 그대로이다. 보낼 때 `target_version` 을 `expected_dot_target` 으로 돌려준다 (§5.2) | P1 |
| 고르기 창의 모델과 effort | `dot_room.choices` (§5.4). 없으면 고르기를 숨기고 기본값으로 보낸다 | P1 |
| 창의 "보내기", "줄에 세우기" | `submit_delegation` 의 `backend: "dot_room"`, `source_thread_id`, `dot_settings` (§5.2) | P1 |
| 패널의 일: 보낸 글과 고른 값 | `Delegation.instruction_preview`, `Delegation.dot_settings` (§5.4) | P1 |
| 패널의 일 목록 (줄의 일, 앞 페이지 포함) | `delegations` 의 `source_thread_id`, `backend`, `before_id` 와 `Delegation.requested_backend` (§5.4) | P1 |
| "줄에 섬", "dot 이 일하는 중", "결과 도착" | `state` (`queued`, `running`, `succeeded`) 와 `reason`. 지금 값 그대로이다 | - |
| 입력창 위의 줄: 일의 수 | `delegations` 를 이 대화로 거른 수. Desktop 이 센다 | P2 |
| 결과 글 | `delegation_result`. 지금 값 그대로이다 | - |
| "취소 (보내지 않음)" | `delivery` 가 `not_sent` 인 일의 `cancel_delegation` + `only_if_not_sent`. 경합에서 지면 `already_sent` (§5.5) | P1 |
| "Codex 에 넘기기" | core 없음. Desktop 의 인용 (`quoteIntoDraft`) | P2 |
| "Codex 가 보냄" (Akra 턴의 Codex 가 CLI 로 보낸 일) | `Delegation.origin`, CLI 의 `CODEX_THREAD_ID` 기본값 (§5.7) | P1, P2 |
| 다른 입구가 보낸 일이 바로 보임 | 위임 변경 이벤트 (§5.7) | P1, P2 |
| 옆 패널 "dot 일" 과 그 열고 닫기 | core 없음. Desktop 의 새 패널 종류 | P2 |
| 화면에 없음, 만들지 않음 | 보낸 일의 멈춤, 앞 대화 붙이기, 결과의 자동 넣기, subagent 목록, 대화 안의 dot 항목 (시안 A) | - |

걸어 보기: `cd desktop && npm run scenario -- 45-dot-composer`. 대화 "PR 리뷰" 가 열린다. 띠에서 단계를 바꾼다.
