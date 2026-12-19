# plan 37 C3 실측: ChatGPT 도구 승인 카드의 허용과 거부

상위: #3219 의 마지막 완료 조건 ("사용자가 허락한 실제 계정의 도구 턴에서 허용과 거부를 각각 1번 확인한다").
결과에는 대화 내용, 대화 ID, URL, 계정 정보를 적지 않는다.

## 실행 방법

[G2 실행 순서](plan37-g2-real-turns.md#실제-실행-순서-b1-3236-merge-뒤)에 따라 Desktop과 Gateway를 준비한다.
[실제 인수 기준](desktop-interaction-final-acceptance.md#remaining-acceptance-do-not-replace-with-fixture-success)에 따라 사용자가 Desktop 카드에서 선택한다.

- `$AKRA_HOME/chatgpt-shim/tools.json` 에 사용자의 Tunnel connector 를 적는다 (`connector.name`, `connector.appId`).
  `observationDirectory` 는 적지 않는다.
- `AKRA_HOME` 은 짧은 경로로 둔다. 길면 Gateway 가 "socket path ... is 109 bytes; the limit is 103" 으로 멈춘다.
- 사용자의 Akra Tunnel launcher 가 실제 tunnel home 의 host lease 를 쥐고 있으면 Desktop 의 위임 driver 가 페이지를
  잡지 못한다. 그때는 launcher 를 끄지 않고, 새 임시 tunnel home 에 실제 `runtime/cokacremote` 를 복사해 쓴다.
  ChatGPT 위임 로그인은 Desktop userData 에 있으므로 그대로 쓴다.
- 실제 계정에서 시험용 읽기 도구에 승인 카드가 표시되는 권한인지 먼저 조회한다.
  카드가 표시되지 않는 권한이면 실측을 보류한다. 계정 권한 선택은 사용자에게 맡긴다.
- 실제 계정과 도구 턴에 대한 사용자 허락을 확인한다. 첫 번째 시험 대화에서 상태 조회처럼 개인 데이터를 읽지 않는
  도구를 한 번 호출한다. 사용자가 `chatgpt-poc` Desktop 카드의 `Allow once`를 선택한다.
- 새 시험 대화에서 같은 도구를 한 번 호출한다. 사용자가 두 번째 Desktop 카드의 `Deny`를 선택한다.
  화면 표시, 승인 요청 수, 선택마다 일치하는 driver 응답 한 건, 최종 턴 상태를 확인한다.
- `akraToolApprovals`와 `approvalHistory`의 관측 결과를 요약한다. 실행기는 관찰에만 사용한다.
  두 턴의 결과와 사용자 계정 경고 확인 여부를 남긴다. 중복 선택과 낡은 응답 거절은 아래 자동 회귀 결과를 사용한다.

## 결과

### 2026-12-08: 미완료 (승인 카드가 나오지 않음)

- 사용자 허락: PoC 실제 계정 송신 상시 허락 (2026-12-05), 이 실측은 2026-12-08 의 작업 지시.
- 구성: Gateway 와 Desktop 은 `dev@f6bdc0446` 에 이 PR 의 변경을 더했다. Gateway 는 숨김, 격리 AKRA_HOME,
  빈 CODEX_HOME, 기록 읽기용 AKRA_CHATS_CODEX_HOME 이다. Desktop 은 보이는 창, 실제 userData, 임시 tunnel home
  (실제 runtime 복사) 이다. 사용자의 Akra Tunnel launcher 는 끄지 않았다.
- 턴 1 (`accept` 예정): 송신 1번, marker 1개. ChatGPT 는 도구를 1번 불렀고 대화 기록에 도구 응답과 최종 답이
  있다. 그러나 승인 카드는 나오지 않았다 (`mcpServer/elicitation/request` 0개, core `approvalHistory` 0개, 누름 0).
  아무도 누르지 않았는데 도구 응답이 있으므로, 이 connector 의 이 도구는 사용자의 ChatGPT 설정에서 확인 없이
  실행되는 것으로 본다. Akra 는 이 설정을 바꾸지 않는다 (Q-37-7).
- 같은 턴에서 core 관찰은 10분 동안 `phase: unknown` 이었다 (관찰 294번). 대화 기록은 이미 끝났지만 페이지가
  완료로 보이지 않았다. 실행기가 10분 뒤 `turn/interrupt` 를 보냈고 턴은 `interrupted` 로 끝났다 ("the page did not
  confirm the stop"). 원인은 아직 모른다. 도구 턴의 DOM 이 core 의 완료 조건 (복사 단추 등) 과 다를 수 있다.
- 턴 2 (`decline` 예정): 승인 카드가 나오지 않는 것을 확인하고 실행기를 멈췄다. 이 턴은 driver 에 닿지 않았다
  (작업 기록 0개, 송신 0번).
- 실제 `~/.codex/auth.json` 은 바뀌지 않았다 (수정 시각 2026-12-04).

### 2026-12-10 Windows 오프라인 검증

- Electron 45.5.0에서 제품의 숨김 보기와 Core를 연결했다. 임시 대화 URL은 시험 프로필의 HTTPS 핸들러가
  로컬 HTML로 응답했다. 해당 프로필의 요청은 외부 서비스로 나가지 않았다.
- Chromium이 첫 줄을 텍스트 노드로 남기고 이후 빈 줄과 문장을 `div`로 만든 경우를 재현했다. Core 수정 후
  같은 요청 ID당 사용자 메시지 하나가 생겼다. 합성 승인 카드에 `Allow once`와 `Deny`를 각각 보내고, 두 시험
  모두 marker에 대응하는 답을 읽었다. 이미 처리한 카드에 재응답하면 클릭이 생기지 않았다.
- 별도의 fake Gateway 화면 시험에서 허용·거부 응답을 한 번씩 확인했다. 다른 창의 카드 정리, 페이지에서 자체
  해소한 카드의 정리, Dots·다른 호스트·승인 권한이 꺼진 PoC의 응답 거절을 확인했다.
- [#3244의 Rust 시험](https://github.com/RefinedStone/akra-desktop/actions/runs/47505019697/job/145627346019)에서
  교체·만료·낡은 응답·연결 끊김·클릭 결과 불명의 회귀 결과를 확인했다.

실계정의 승인 카드와 실제 도구 응답은 여전히 확인해야 한다.

### 2026-12-10 Power 레이아웃의 완료 응답

- [공개 Power fixture](https://github.com/miuuyy/codex-chatgpt-web/blob/main/tests/fixtures/chatgpt-power-complete.html)에
  합성 요청 표식을 넣었다. 이전 Core는 표식 1개를 읽고
  `unknown`을 반환했다. 이 레이아웃은 assistant 역할을 제목에 두고 별도 본문을 사용한다.
  복사 버튼은 도구 모음에 있었으며 기존 test ID는 없었다.
- 변경한 Core는 같은 요청의 본문과 도구 모음에 있는 복사 버튼을 확인한 뒤 `complete`와 답변을 반환했다.
  다른 턴과 중첩 도구의 복사 버튼은 완료로 세지 않았다.
- Windows Electron 45.5.0의 숨김 보기에서도 이전 Core는 승인 뒤 완료를 놓쳤다. 수정한 Core는
  승인 뒤 Power 응답을 읽었다. 거부 시험은 기존 레이아웃으로 실행했다.
  두 시험 모두 외부 요청이 없는 합성 페이지를 사용했다.

12-08 실제 도구 턴에서 어느 DOM 조건을 읽지 못했는지는 확인하지 못했다. 실제 계정의 허용과 거부는 별도로 검증한다.

### 2026-12-10 Windows 전체 화면 시험

- 대상은 `main@03be4567c20bc42d3103074e6911212aeff335f9`이다. 첫 실행의 PR HEAD
  `afabffb65df0e542897f65f5f2947090544ee268`와 병합 커밋의 Git tree는
  `473c2f1c8ffa018a713be06616c42d282887221b`로 같다.
- Windows 11 x64 빌드 26300, Node 24.13.0, Electron 45.5.0에서 실행했다.
  `npm run e2e`와 같은 빌드 및 화면 실행기를 사용했다. 세 차례 실행에서 각각 새로 통과한
  항목은 29개, 28개, 16개다. 재개할 때는 같은 tree에서 이미 종료 코드 0을 기록한 항목만
  제외했다. 기본 목록과 세 실행의 통과 목록이 중복 없이 73개로 일치했다.
- `delegated-chat-hidden-view.mjs`, `remote-host-write.mjs`, `chatgpt-shim-tool-call.mjs`가
  통과했다. Windows 터미널 시험은 실행기의 기본 정책에 따라 건너뛰었다.
- 같은 tree의 로컬 planner와 [Dev Gate](https://github.com/RefinedStone/akra-desktop/actions/runs/48458895346),
  [Dev After-Merge](https://github.com/RefinedStone/akra-desktop/actions/runs/48459211475)가 통과했다.

#3219의 자동 검증 조건을 충족했다. 실제 계정의 도구 승인 카드에서 허용과 거부를 각각 확인하는 조건이 남아 있다.

### 2026-12-11 실제 계정 권한 조회

Windows Tunnel의 앱별 권한은 `모두 허용`이었다. 이 설정에서는 도구 호출 전에 승인 카드가 생기지 않는다.
이번에는 권한 상태만 읽었다. 승인 카드가 표시되는 계정 구성에서 위 두 턴을 확인해야 한다.
