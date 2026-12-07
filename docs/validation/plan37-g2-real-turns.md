# plan 37 게이트 2 실측: 실행 방법과 기록 양식

상위: plan 37 §11 의 게이트 2 (#3213). 이 문서는 실행 방법과 빈 기록 양식이다. 실제 결과는 실행 뒤에 아래 양식을
채워 plan 37 §11 에 적는다.

실제 계정 송신은 사용자의 허락 뒤에만 한다 (D-19). 결과에는 대화 내용, 대화 ID, URL, 계정 정보를 적지 않는다.

## 실행기

`desktop/scripts/chatgpt-g2-runner.mjs` 이다. 실행 중인 Gateway 의 `chatgpt-poc` host 에 JSON-RPC 로만 말한다.
B1 (#3236) 및 Core #31의 영속 송신/관찰 증거가 포함된 Desktop 빌드가 필요하다.

- 정식 G2는 대화당 5턴으로 20턴만 허용한다. 다른 턴 수는 명시적 `--smoke`에서만 허용하며 정식 통과로 계산하지 않는다. 대화마다 첫 턴은 새 대화이고 나머지는 이어 쓰기이다.
- 글은 실행기에 고정된 짧은 질문이다. 도구가 필요 없다.
- 모델과 effort 는 턴마다 바뀐다: 기본값, `chatgpt-thinking` 의 `low`/`medium`/`high`, `chatgpt-pro`.
- 턴은 차례로 한 번씩만 보낸다. 다시 보내지 않는다. 멈춘 턴은 `--turn-timeout-ms` 뒤에 `turn/interrupt` 만 보낸다.
- 한도 실패 (`rate_limited`, `usage_limit`, `retry after`) 가 나오면 멈춘다. 연속 실패 3번에도 멈춘다.
- Ctrl+C는 지금 턴이 끝난 뒤 멈춘다. 모든 연결/RPC는 `--rpc-timeout-ms`(기본 30000) 이내에 끝난다. 송신 응답 유실이나 중지 미확인으로 결과가 불명확하면 추가 턴을 보내지 않고 부분 결과를 보존한다.
- 결과: OS 임시 디렉터리 아래의 비어 있는 `--out` 폴더에 `g2-result.json`, `g2-result.md`를 새로 만든다. 상대 경로는 OS 임시 디렉터리 기준이다. 링크/재분석 지점 및 기존 결과 덮어쓰기를 거절한다. tunnel home은 사용자 홈, 앱 데이터, 설정 또는 임시 디렉터리 아래의 실제 디렉터리만 허용한다. 답은 길이와 SHA-256 앞 12자만, 오류는 정해진 코드만 남긴다. 식별자와 대화 URL 비교 키는 메모리에서만 사용한다.

### 무엇을 어떻게 재는가

| 기준 | 측정 |
| --- | --- |
| 성공 18턴 이상 (20턴의 90%) | `completed`와 동일 턴의 비어 있지 않은 답, 유효하고 고유한 작업 증거, 실제 new/continue 및 대화 동일성 확인을 모두 만족해야 한다 |
| 중복 송신 0 | 정확히 1회 `turn/started`, 실행 중 고유 요청 및 고유 marker, Core의 영속 `sendAttempts`와 DOM `markerCount`, 예상하지 못한 작업 기록 0을 확인한다. 송신 확정 턴은 1회 시도/1개 marker, 확정 미송신 실패는 0회/0개여야 한다. 누락·손상·이전 작업·불명확한 기록은 미통과다. 이 증거는 Core가 관찰할 수 있는 송신 시도와 화면에 보이는 marker의 범위이며 서버의 모든 물리 네트워크 요청에 대한 증명은 아니다 |
| 끊김 뒤 회수 1번 이상 | 기존 Desktop PID 소유의 lease 및 같은 요청의 단일 marker 관찰이 확인된 경우에만 중지한다. 실제 프로세스 종료를 확인한 뒤 새 프로세스를 띄운다. 새 PID의 더 높은 lease generation에서 같은 요청이 새로 관찰되고 완료되어야 회수로 센다. spawn/stop 실패, 기존 lease에서의 파일 갱신, 송신 전 또는 종료 후 재시작은 회수 성공이 아니다. 시간 기반 회수는 smoke 보조 경로일 뿐이다 |
| B8 Work 넘기기 카드 | 턴 동안 작업 기록을 1초마다 읽는다. `reason=chat_work_handoff` 이거나 `stayClicked` 면 카드가 나온 턴이다. "Chat에 머무르기" 누름은 `stayClicked` 이다 (core 가 요청마다 1번으로 막는다) |
| B8 카드 없는 멈춤 | 시간 안에 끝나지 않았고 Work 카드와 승인 카드가 없던 턴 |
| 승인 카드 | 모든 턴의 유효한 `approvalHistory`와 `clicked` 증거를 요구한다. 누름 0, 누락은 UNKNOWN/미통과. 실행기는 승인 메서드를 부르지 않는다 |
| 답 출처 | `agentMessage.akraAnswerSource` (`conversationRecord` 또는 `dom`). `akraRecordError` 는 지운 글로 남긴다 |
| thread 상태 | 턴 동안 받은 `thread/status/changed` 의 차례 (예: `active → idle`, `active → systemError`) |

"Work에서 계속하기" 누름과 계정 경고는 실행기가 재지 않는다. core 에는 "Work에서 계속하기" 를 누르는 경로가 없다.
둘은 화면을 보고 손으로 적는다. 자동 조건을 모두 만족해도 결과는 `manualReviewRequired`이고, 최종 G2 판정은 계정 경고/Work 동작을 확인한 운영자 기록 뒤에만 확정한다. CLI 종료 코드: 정식 자동 조건 실패 1, 실행 오류 2, 자동 조건 통과 또는 smoke 실행 완료 0.

## 실제 실행 순서 (B1 #3236 merge 뒤)

1. 사용자의 허락을 받는다. 허락 날짜, 턴 수, 대화 범위를 적는다.
2. 사용자의 Akra Desktop 과 Gateway 가 돌고 있지 않은지 본다. Windows 의 Gateway pipe 는 사용자마다 하나이다.

   ```powershell
   $sid = ([System.Security.Principal.WindowsIdentity]::GetCurrent()).User.Value
   Test-Path "\\.\pipe\akra-gateway-$sid"   # False 여야 한다
   ```

3. `dev` 에서 `akra-gateway` 와 Desktop 을 만든다: `cargo build --bin akra-gateway`, `npm --prefix desktop run build`.
4. Gateway 를 숨김으로 띄운다. 환경은 아래와 같다. 첫 줄 `akra-gateway listening on <endpoint>` 의 endpoint 를 쓴다.

   - `AKRA_CHATGPT_SHIM=1`, 격리된 `AKRA_HOME` (새 임시 폴더).
   - `CODEX_HOME` = 새 빈 임시 폴더. Gateway 의 local `codex app-server` 는 이 폴더로 뜬다. 실제 `~/.codex` 를 주지
     않는다. app-server 가 실제 auth 로 뜨면 토큰을 갱신해 사용자의 Codex 앱이 로그아웃될 수 있다 (2026-12-04).
   - `AKRA_CHATS_CODEX_HOME` = 실제 `~/.codex` 폴더 (`$env:USERPROFILE\.codex`). 대화 기록 읽기
     (`GET /backend-api/conversation/<id>`) 와 그 계정 id 만 이 폴더의 `auth.json` bearer 를 읽는다. app-server 에는
     넘기지 않는다.
   - `AKRA_DOTS_CLOUD` 는 켜지 않는다. 켜면 cloud host 와 dots 는 `CODEX_HOME` (빈 폴더) 의 토큰을 찾는다.

   실행기는 자기가 띄우는 Desktop 에 `--out` 아래의 빈 `CODEX_HOME` 을 주고 `AKRA_CHATS_CODEX_HOME` 을 비운다.
5. 실행기를 띄운다. `--desktop electron` 은 이 checkout 의 Desktop 을 보이는 창으로 띄운다. 사용자의 실제 userData
   (`%APPDATA%\Akra ADE`, 위임 로그인) 와 실제 tunnel home (`%APPDATA%\AkraTunnel`) 을 쓴다. 실행기는 이 Desktop 만
   끄고 다시 띄운다.

   ```powershell
   node desktop/scripts/chatgpt-g2-runner.mjs `
     --endpoint "\\.\pipe\akra-gateway-$sid" --approved-on <허락 날짜> `
     --tunnel-home "$env:APPDATA\AkraTunnel" --desktop electron --out g2-20261205
   ```

   선택: `--turns 20`, `--per-thread 5`, `--recover-turn 3`, `--recover-after-ms 20000`, `--turn-timeout-ms 900000`,
   `--rpc-timeout-ms 30000`, `--gap-ms 5000`, `--max-consecutive-failures 3`, `--desktop-warmup-ms 30000`. 환경 변수 `AKRA_GATEWAY_ENDPOINT`,
   `AKRA_TUNNEL_HOME` 도 받는다.
6. 끝나면 Gateway 를 끈다. `g2-result.md` 를 아래 양식에 옮기고, 계정 경고와 화면에서 본 것을 손으로 적는다.

## 배선 시험

`desktop/test/e2e/chatgpt-shim-g2-plumbing.mjs` (수동, `MANUAL_E2E_SPECS`). B1 의 `akra-gateway` 를 격리된 home 으로
숨겨 띄운다. local driver 가 없으므로 턴마다 "no local Desktop connection" 으로 실패해야 한다. Desktop 대신 빈 node
프로세스로 끊김 경로를 돌린다 (`--smoke --desktop stub`). 기록이 없는 이 시험은 정식 송신/중복/회수 기준을 통과하지 않는다.

```powershell
$env:AKRA_GATEWAY_BIN = "<B1 의 akra-gateway.exe>"
node desktop/test/e2e/chatgpt-shim-g2-plumbing.mjs
```

## 기록 양식

```markdown
### 게이트 2 결과 (YYYY-MM-DD)

- 판정: 통과 / 미통과
- 사용자 허락: YYYY-MM-DD, 20턴, 텍스트 대화만 (도구 없음)
- 구성: Gateway `dev@<sha>` (격리 AKRA_HOME, 빈 CODEX_HOME, 기록 읽기용 AKRA_CHATS_CODEX_HOME), Desktop `dev@<sha>`
  (보이는 창, 실제 userData와 tunnel home), core `<pin>`
- 실행기: `desktop/scripts/chatgpt-g2-runner.mjs`, 옵션: <기본값과 다른 것>
- 중단: 없음 / <이유>

| 기준 | 값 | 필요 | 결과 |
| --- | --- | --- | --- |
| 성공 턴 | | 18 이상 | |
| 중복 송신 | | 0 | |
| 끊김 뒤 회수 | | 1 이상 | |
| 승인 카드 누름 | | 0 | |
| 계정 경고 (손으로) | | 0 | |

B8: Work 카드 턴 [ ], "Chat에 머무르기" 누름 (카드마다 0–1번) , "Work에서 계속하기" 누름 0 (손으로), 카드 없는 멈춤 [ ]

| # | 대화 | 새/이어 | 모델/effort | 결과 | 초 | 답 출처 | agentMessage | thread 상태 | 송신 기록 | 중복 | 끊김 | Work 카드/머무르기 | 승인 카드/누름 | 실패 이유 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 1 | 새 | | | | | | | | | | | | |
| 2 | 1 | 이어 | | | | | | | | | | | | |
| 3 | 1 | 이어 | | | | | | | | | 끊김 | | | |
| 4 | 1 | 이어 | | | | | | | | | | | | |
| 5 | 1 | 이어 | | | | | | | | | | | | |
| 6 | 2 | 새 | | | | | | | | | | | | |
| 7 | 2 | 이어 | | | | | | | | | | | | |
| 8 | 2 | 이어 | | | | | | | | | | | | |
| 9 | 2 | 이어 | | | | | | | | | | | | |
| 10 | 2 | 이어 | | | | | | | | | | | | |
| 11 | 3 | 새 | | | | | | | | | | | | |
| 12 | 3 | 이어 | | | | | | | | | | | | |
| 13 | 3 | 이어 | | | | | | | | | | | | |
| 14 | 3 | 이어 | | | | | | | | | | | | |
| 15 | 3 | 이어 | | | | | | | | | | | | |
| 16 | 4 | 새 | | | | | | | | | | | | |
| 17 | 4 | 이어 | | | | | | | | | | | | |
| 18 | 4 | 이어 | | | | | | | | | | | | |
| 19 | 4 | 이어 | | | | | | | | | | | | |
| 20 | 4 | 이어 | | | | | | | | | | | | |

메모: 실패 이유별 수, 재시도 시각, 화면에서 본 것. 기준에 못 미치면 §11 의 중단 기준으로 다음 단계를 정한다.
```

## 결과

### 게이트 2 결과 (2026-12-06)

- 판정: 자동 기준 통과. 최종 판정은 운영자의 계정 경고 확인 뒤에 정한다 (`manualReviewRequired`).
- 사용자 허락: 2026-12-05 (PoC 실제 계정 송신 상시 허락), 2026-12-06 실측 진행 지시. 20턴, 텍스트 대화만 (도구 없음).
- 구성: Gateway 와 Desktop 은 `dev@a8063c706` 에 이 PR 의 수정을 더했다. Gateway 는 격리 AKRA_HOME, 빈 CODEX_HOME,
  기록 읽기용 AKRA_CHATS_CODEX_HOME 으로 숨겨 띄웠다. Desktop 은 보이는 창, 실제 userData 와 tunnel home 이다.
  core 는 `86f59b5` (akra-tunnel-core #35 의 merge) 이다. 실측은 merge 전의 같은 내용으로 했다.
- 실행기: `desktop/scripts/chatgpt-g2-runner.mjs`, 옵션 기본값.
- 중단: 없음.
- 실측 전 Akra Tunnel launcher 가 tunnel home 의 host lease 를 쥐고 있어 정상 종료했다.

| 기준 | 값 | 필요 | 결과 |
| --- | --- | --- | --- |
| 성공 턴 | 19 | 18 이상 | 통과 |
| 중복 송신 | 0 | 0 | 통과 |
| 끊김 뒤 회수 | 1 (3턴, `duringTurn`) | 1 이상 | 통과 |
| 승인 카드 누름 | 0 | 0 | 통과 |
| 계정 경고 (손으로) | 확인 안 함 | 0 | 운영자 확인 필요 |

B8: Work 카드 턴 없음, "Chat에 머무르기" 누름 0, "Work에서 계속하기" 누름 0 (core 에 누르는 경로가 없다), 카드 없는 멈춤 없음.

| # | 대화 | 새/이어 | 모델/effort | 결과 | 초 | 답 출처 | agentMessage | thread 상태 | 송신 기록 | 중복 | 끊김 | Work 카드/머무르기 | 승인 카드/누름 | 실패 이유 | 증거/연속성 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 1 | 새 | 기본/기본 | completed | 14.4 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 2 | 1 | 이어 | chatgpt-thinking/low | completed | 10.5 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 3 | 1 | 이어 | chatgpt-thinking/medium | completed | 17.9 | conversationRecord | 예 | active → idle | progress_observed/complete r1 | 0 | duringTurn | 아니오/0 | 0/0 |  | 예/예 |
| 4 | 1 | 이어 | chatgpt-thinking/high | failed | 2.8 | - | 아니오 | active → systemError | not_sent/unknown | 0 | - | 아니오/0 | 0/0 | not_sent | 예/아니오 |
| 5 | 1 | 이어 | chatgpt-pro/기본 | completed | 58.4 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 6 | 2 | 새 | 기본/기본 | completed | 19.6 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 7 | 2 | 이어 | chatgpt-thinking/low | completed | 10.4 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 8 | 2 | 이어 | chatgpt-thinking/medium | completed | 12.5 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 9 | 2 | 이어 | chatgpt-thinking/high | completed | 10.5 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 10 | 2 | 이어 | chatgpt-pro/기본 | completed | 36.9 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 11 | 3 | 새 | 기본/기본 | completed | 17.0 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 12 | 3 | 이어 | chatgpt-thinking/low | completed | 10.5 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 13 | 3 | 이어 | chatgpt-thinking/medium | completed | 10.6 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 14 | 3 | 이어 | chatgpt-thinking/high | completed | 10.5 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 15 | 3 | 이어 | chatgpt-pro/기본 | completed | 34.4 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 16 | 4 | 새 | 기본/기본 | completed | 14.5 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 17 | 4 | 이어 | chatgpt-thinking/low | completed | 10.6 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 18 | 4 | 이어 | chatgpt-thinking/medium | completed | 13.2 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 19 | 4 | 이어 | chatgpt-thinking/high | completed | 10.6 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |
| 20 | 4 | 이어 | chatgpt-pro/기본 | completed | 34.3 | conversationRecord | 예 | active → idle | progress_observed/complete | 0 | - | 아니오/0 | 0/0 |  | 예/예 |

메모:

- 실패 1턴: 4턴 `not_sent` / `model_unconfirmed`. 3턴의 Desktop 재시작 바로 뒤에 effort 를 medium 에서 high 로
  바꾸는 턴이다. 송신은 0번이다. 원인은 아직 모른다.
- 같은 날 앞선 실행은 모두 실패했다. 송신은 0번이거나, 눌렀지만 제출되지 않았다. 원인은 세 가지였다.
  1. shim 의 모델 표가 화면과 달랐다. 실제 picker 의 행에는 `model-switcher-*` id 가 없다. 첫 행 "Latest" 와
     slider 0–4 (Instant, Medium, High, Extra High, Pro) 이다. 표를 `position:1` 과 slider 위치로 바꿨다.
  2. picker 가 마우스를 누를 때 열려 core 가 `model_unconfirmed` 로 멈췄다 (akra-tunnel-core #35).
  3. 초안 뒤 입력창이 움직여 core 가 press 전에 `CHAT_TARGET_CHANGED` 로 멈췄다. 숨긴 보기는 입력이 있을 때만
     이동을 진행한다. core 는 송신 지점이 멈출 때까지 hover 하며 다시 읽는다. Desktop 은 `inputDrivenFrames: true`
     를 넘긴다 (akra-tunnel-core #35).
- 앞선 실행이 입력창에 남긴 초안은 숨긴 창에서 지웠다. 그 초안 하나는 진단 중에 송신 버튼을 눌러 제출을 시작했다.
