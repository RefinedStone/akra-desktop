# 29-D3. 위임 실행: ChatGPT 채팅 백엔드

상태: **부분 구현**. 텍스트 위임은 PR #2595·#2639, 설치 상태와 조회 화면은 PR #3141·#3145·#3147로 구현됐다.
#2879의 사용자 설정 전환을 구현했다. 아래 정책과 fake 기반 수락 검증으로 실행 경계를 확인한다. 실제 계정 시험과 D7의 외부 저장소 잔여 작업은 별도로 추적한다.
설계 출발점: 2026-11-21 · 기준 커밋: `33a12b72` (`origin/prerelease`),
akra-tunnel `7cd0de6` · 상위: [plan 29 위임 실행](29-akra-delegated-execution.md) (§8) ·
선행: [D1](29-d1-contract-and-ledger.md), [D7](29-d7-akra-tunnel-core.md)
([akra-tunnel-core #1](https://github.com/RefinedStone/akra-tunnel-core/issues/1))
참고 조사: [codex-chatgpt-web 의 숨긴 브라우저 호출](29-ref-codex-chatgpt-web.md) (2026-12-04)

## 목표

위임 작업을 ChatGPT 채팅으로 보낸다. 보내기는 Akra Desktop 의 앱 안 브라우저가 한다. Akra Desktop 은 akra-tunnel-core 를
import 하고 자기 frontend (tunnel frontend) 를 만든다. 전달, 진행, 비정상 중단, 결과는 plan 29 §6 의 공통 값으로 나온다.

## 설계 출발점 (2026-11-21)

- Akra 는 ChatGPT 대화를 읽기만 한다 (`ChatsPort`, `akra/chats/list`, `akra/chats/read`, `ChatDock.tsx`). 이 기능은
  dots 클라우드 플래그로 켜진다. Codex 의 토큰으로 읽는다.
- 대화 조회에는 계정 단위의 요청 한도가 있다. 2026-11-20 의 시험에서 첫 요청부터 HTTP 429 가 왔다.
- 앱 안 브라우저는 창마다 보기 하나이고 프로필별 세션을 쓴다 (`BrowserPanelService`).
- akra-tunnel 은 자기 launcher 안에서만 ChatGPT 페이지를 관찰하고 보낸다. 라이브러리로 쓸 수 없다. D7 이 그것을 나눈다.
- `desktop/` 에 tunnel 의 코드는 없다.

## 사용자 설정과 실행 수명 (#2879, 2026-12-03)

### 켜는 조건과 이행

신규 설치에서는 **꺼짐**이다. 저장소의 내용과 지시가 로그인한 ChatGPT 계정으로 전달될 수 있으므로,
설정을 제공한다는 이유로 기존 사용자의 위임까지 자동으로 켜지 않는다. 읽기 전용 Tunnel 조회, 이미지 작업 기록,
dots 대화 조회와 이 설정은 각각 독립이다.

- 설정 화면의 **Tunnel → ChatGPT 위임**에서 켜고 끈다. Tunnel 패널의 **ChatGPT 위임 설정**으로도 진입한다.
- 켜기 요청은 신뢰한 기본 Desktop 창에서 받고, main의 네이티브 확인창으로 전달 범위를 알린다.
  확인을 취소하면 설정과 driver를 바꾸지 않는다. 저장에 성공한 뒤 driver를 등록한다.
- 설정은 Desktop 프로필의 `userData/delegated-chat-settings.json`에
  `{ "version": 1, "enabled": false }` 형식으로 저장한다. 저장소 정책이나 창 위치 설정과 섞지 않는다.
- 이 파일이 없는 최초 실행만 기존 `AKRA_DESKTOP_DELEGATED_CHAT=1`을 한 번 저장해 이행한다.
  저장된 `false`는 환경 변수가 `1`이어도 유지한다. 형식이 잘못됐거나 읽기·저장에 실패하면 활성화하지 않는다.
- blueprint, hidden window, 개발 renderer, inspector와 remote debugging의 기존 실행 제한을 유지한다.
  설정을 켰다는 이유로 제한을 우회하지 않는다. 개발 화면에서 Tunnel 상태를 읽는 허용 범위도 실행 권한이 아니다.
- 설정은 Desktop main이 소유하며 모든 기본 창이 같은 값과 실행 상태를 받는다. 창마다 driver를 만들지 않는다.

### 허용 설정과 준비 상태

`enabled`는 사용자의 허용이고, 실제 실행 가능 여부와 다르다. 공유 코어의 설치 무결성 검사를 통과한
`install=ready`에서만 driver를 실행한다. 스키마 번호 하나를 Desktop에 고정하거나 파일 존재만으로 허용하지 않는다.
누락·손상된 설치는 사유를 표시하고, 설치를 복구한 뒤 **다시 연결**로 재확인한다.

연결 `connected/offline/unknown`, 로그인·챌린지, 계정 일치, 수동 로그인 창 점유, 다른 frontend의 host 임대는
각각 기존 상태로 구분한다. 설치가 정상이라는 사실을 연결·로그인 성공으로 표시하지 않는다.
텍스트 위임과 `local_tools`를 요구하는 작업의 tunnel 연결 조건도 기존 저장소 정책을 따른다.
Desktop에서 tunnel 런타임을 설치·시작·중지하거나 이미지 작업을 새로 제출하지 않는다.

### 끄기와 다시 켜기

- 끄기 요청을 받으면 설정 저장과 비동기 종료를 기다리기 전에 새 전송을 막는다.
  driver의 대기 중 작업을 제거하고 페이지·역방향 연결·host 임대를 정리한다.
- 종료 중인 driver가 끝나기 전에는 새 driver를 등록하지 않는다. 여러 창에서 켜기와 끄기가 겹쳐도
  이전 활성화 요청이 나중에 실행되어 끄기를 되돌리지 않게 한다.
- 이미 전송한 요청은 미전송으로 바꾸지 않는다. 전송 경계에서 결과를 모르면 기존 request ID와
  영속 장부의 결과 불명을 보존한다. 재활성화는 동일 작업을 새 메시지로 다시 보내는 근거가 아니다.
- 끄기 저장에 실패해도 현재 프로세스의 차단은 유지한다. 화면은 **끄기 다시 저장**을 제공하고,
  이전 `enabled=true`가 디스크에 남아 재시작 후 다시 켜질 수 있음을 알린다.
- driver 종료나 host 임대 해제에 실패하면 새 driver 등록을 계속 막고 `stop_failed`로 앱 재시작을 안내한다.
  종료 결과를 모르는 상태에서 **다시 연결**만으로 이전 host를 교체하지 않는다.
- 다른 frontend의 host 임대를 빼앗거나, 비활성화 전에 제출된 작업의 원격 실행을 취소했다고 표시하지 않는다.

### 수락 검증

설정 저장·이행, 허용된 활성화, 누락·손상 설치, 꺼짐의 전송 0회, 다중 창 동기화, 켜기/끄기 경합,
driver 종료와 재등록, 전송 중 끄기 뒤 중복 없는 복구를 가짜 Gateway·PagePort와 임시 파일로 확인한다.
Electron 화면 시험도 합성 응답과 임시 프로필만 사용한다. 검증 결과는 이 변경의 PR에 기록한다.

실제 ChatGPT 계정 전송, 임시 대화·앱 선택의 실계정 확인은 #2879의 수락 범위가 아니다.
다른 저장소의 [akra-tunnel-core #1](https://github.com/RefinedStone/akra-tunnel-core/issues/1)과
그 하위의 미완료 검증을 이 설정 전환의 완료로 대신 닫지 않는다.

## 서브 이슈

| ID | 결과 하나 | 바뀌는 곳 | 선행 |
| --- | --- | --- | --- |
| D3-1 | tunnel frontend: akra-tunnel-core 의 의존성, 전용 partition 의 보기와 숨긴 창, `PagePort` 의 구현, host 임대, 작업의 줄, 켜는 설정과 경고, 로그인 상태 | `desktop/src/main/`, `desktop/package.json` | D7-3, D7-4, D7-6 (akra-tunnel-core #5, #6, #8) |
| D3-2 | 호출 길: Rust 의 `ChatSessionPort` 와 tunnel frontend 를 잇는다. Desktop 이 없으면 `unavailable` 이다 | `src/adapter/inbound/gateway/`, `src/adapter/outbound/`, `desktop/src/main/` | D1-3, D3-1 |
| D3-3 | `chatgpt_chat` adapter: 작업 보내기, akra-tunnel-core 의 상태를 공통 값으로 옮기기, 결과 읽기와 모양의 확인 | `src/adapter/outbound/` | D3-2, D7-5 (akra-tunnel-core #7) |
| D3-4 | ChatGPT 화면의 정리: 설정을 dots 플래그에서 떼기, 읽기 화면에서 tunnel frontend 의 보기로 열기, 계정이 다를 때의 표시 | `gateway/chats.rs`, `desktop/src/renderer/` | D3-1 |
| D3-5 | tunnel: `status` 의 tunnel 상태, 앱 선택, `local_tools` 능력, `tunnel` 근거 | `src/adapter/outbound/`, tunnel frontend | D3-3, D4-1 |

## 계약

- `ChatSessionPort` 의 호출은 plan 29 §8.2 의 다섯 개이다. 이 port 는 akra-tunnel-core 의 `ChatSessionService` 를 프로세스
  너머로 부른다.
- tunnel frontend 는 akra-tunnel-core 의 호출을 감싼다. DOM 을 직접 읽지 않는다. 복구 규칙을 가지지 않는다. 표식을 만들지
  않는다.
- tunnel frontend 가 가지는 것은 넷이다: 보기, `PagePort` 의 구현, 작업의 줄, 화면.
- adapter 는 akra-tunnel-core 의 값을 공통 값으로 옮긴다.

| akra-tunnel-core 의 값 | plan 29 의 값 |
| --- | --- |
| 관찰 `running` | 단계 `working` |
| 관찰 `complete`, `stopped`, `failed`, `disconnected`, `blocked`, `unknown` | 같은 이름의 단계 |
| 관찰 `load_failed`, 관찰하지 못함 | 단계 `unreachable` |
| 보내기 `sending` | 전달 `sending` |
| 보내기 `host_acknowledged`, `api_returned` | 전달 `accepted` |
| 보내기 `message_observed`, `progress_observed` | 전달 `observed` |
| 보내기 `send_uncertain` | 전달 `uncertain` |
| 보내기 `not_sent`, 줄에서 기다림 | 전달 `not_sent` |

- 세션의 복구 (새로 고침, 재개) 는 akra-tunnel-core 가 한다. adapter 는 `recovery` 를 `none`, `in_progress`, `exhausted` 로
  알린다.
- 같은 작업 ID 의 `submit` 은 한 번만 보낸다. 응답을 잃으면 전달은 `uncertain` 이다. kernel 은 `observe` 로 확인한다.
  자동으로 다시 보내지 않는다.
- 동시 실행은 tunnel frontend 의 줄이 정한다. kernel 은 lease 를 두지 않는다. 줄에 있는 작업은 `stop` 으로 뺀다.
- `cloud` 근거는 akra-tunnel-core 가 준다. 페이지가 이미 받은 응답을 읽는다. 위임은 `ChatsPort` 를 부르지 않는다.
- 계정. Desktop 의 목록 (Codex 의 토큰) 과 tunnel frontend (웹 로그인) 는 계정이 다를 수 있다. 다르면 `continue` 세션을
  받지 않는다. 이유는 `chat_account_mismatch` 이다. 계정의 값은 Desktop main 을 떠나지 않는다.
- tunnel frontend 는 akra-tunnel 의 home 을 쓴다. `$AKRA_HOME` 밖이다. host 임대를 쥐지 못하면 건강은 `unavailable`
  (`chat_host_busy`) 이다.
- 보기는 숨긴 창 안에 둔다. 보기 자체는 보이는 상태이다. `setVisible(false)` 를 쓰지 않는다 (akra-tunnel 의 기록).
- 사용자가 그 보기에 입력하면 그 대화의 자동 행동을 멈춘다 (R9 §8 과 같다).
- 로그인, 챌린지, 승인 화면은 `blocked` 이다. 주의 항목이 사람에게 그 보기를 열어 준다.
- akra-tunnel-core 의 버전은 정확한 값으로 고정한다.

## 완료 기준

- [ ] 가짜 akra-tunnel-core 로 모든 단계와 전달 값이 공통 값으로 나온다.
- [ ] 보내기의 응답을 잃어도 메시지가 둘이 되지 않는다.
- [ ] 두 저장소가 동시에 작업을 내면 메시지는 하나씩 순서대로 간다.
- [ ] Desktop 을 끄면 백엔드 건강이 `unavailable` 이 된다. 진행 중인 시도는 `unreachable` 이고, Desktop 이 돌아오면
  관찰이 이어진다.
- [ ] 다른 frontend 가 host 를 쥐고 있으면 건강은 `unavailable` (`chat_host_busy`) 이고 보내기가 0회이다.
- [ ] 로그아웃 상태에서 보내기가 0회이고 주의 항목이 하나 열린다.
- [ ] 계정이 다르면 `continue` 세션의 보내기가 0회이다.
- [ ] akra-tunnel-core 의 복구가 `exhausted` 가 되기 전에 kernel 의 대체가 0회이다.
- [ ] 위임 작업이 도는 동안 `ChatsPort` 의 요청이 0회이다.
- [ ] Akra Desktop 의 설치본에 `sharp` 와 `playwright-core` 가 없다.

## 검증

- `command`: tunnel frontend 의 vitest (가짜 akra-tunnel-core), 가짜 Gateway 의 e2e (숨긴 창), Rust adapter 의 가짜
  frontend 시험.
- 실제 계정: 서브 이슈마다 사용자가 허락한 한 번. 먼저 chatgpt.com 의 대화 목록이 정상인지 사용자에게 묻는다.
- 실제 계정으로 반복 시험하지 않는다.

## 제외

- DOM 을 읽는 코드, 입력 순서, 표식, 복구 규칙. D7 의 일이다.
- 파일 올리기와 이미지. 모델 고르기. 대화 지우기 (기본 꺼짐, 뒤 조각).
- tunnel 의 시작과 중지 (plan 29 Q-DE16).
- 비공개 보내기 API. 지문 위장. 챌린지 풀기.

## 미결정

| ID | 질문 | 기본값 |
| --- | --- | --- |
| Q-D3-1 | 호출 길은 Gateway 의 되묻기 (`akra/resourceVersion/current` 의 방식) 인가, `desktop_browser_bridge` 인가 | Gateway 의 되묻기. D3-2 에서 두 길을 읽고 정한다 |
| Q-D3-2 | tunnel frontend 의 보기를 어디에 두는가 | 평소에는 숨긴 창 안에 둔다. 사람이 필요할 때 오른쪽 패널로 옮긴다 |
| Q-D3-3 | 그 partition 을 브라우저 패널의 프로필과 나누는가 | 나눈다. 전용 partition 하나이다 |
| Q-D3-4 | 창이 여럿일 때 어느 창의 것이 일하는가 | tunnel frontend 는 창이 아니라 main 에 하나이다 |
| Q-D3-5 | 임시 대화를 여는가 | D7-5 (akra-tunnel-core #7) 에서 동작을 확인한 뒤에 정한다 (plan 29 Q-DE5) |
| Q-D3-6 | akra-tunnel-core 의 home 을 akra-tunnel launcher 와 같이 쓰는가 | 같이 쓴다. host 임대가 하나만 허락한다. `tunnel` 근거는 같은 home 에서만 온다 |
| Q-D3-7 | 계정이 같은지를 무엇으로 비교하는가 | Desktop main 이 두 계정의 식별자를 비교한다. 결과만 밖으로 낸다 |
