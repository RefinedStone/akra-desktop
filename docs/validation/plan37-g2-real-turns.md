# plan 37 게이트 2 실측: 실행 방법과 기록 양식

상위: plan 37 §11 의 게이트 2 (#3213). 이 문서는 실행 방법과 빈 기록 양식이다. 실제 결과는 실행 뒤에 아래 양식을
채워 plan 37 §11 에 적는다.

실제 계정 송신은 사용자의 허락 뒤에만 한다 (D-19). 결과에는 대화 내용, 대화 ID, URL, 계정 정보를 적지 않는다.

## 실행기

`desktop/scripts/chatgpt-g2-runner.mjs` 이다. 실행 중인 Gateway 의 `chatgpt-poc` host 에 JSON-RPC 로만 말한다.
B1 (#3236) 의 내부 코드에 기대지 않는다.

- 대화당 5턴으로 20턴을 보낸다. 대화마다 첫 턴은 새 대화이고 나머지는 이어 쓰기이다.
- 글은 실행기에 고정된 짧은 질문이다. 도구가 필요 없다.
- 모델과 effort 는 턴마다 바뀐다: 기본값, `chatgpt-thinking` 의 `low`/`medium`/`high`, `chatgpt-pro`.
- 턴은 차례로 한 번씩만 보낸다. 다시 보내지 않는다. 멈춘 턴은 `--turn-timeout-ms` 뒤에 `turn/interrupt` 만 보낸다.
- 한도 실패 (`rate_limited`, `usage_limit`, `retry after`) 가 나오면 멈춘다. 연속 실패 3번에도 멈춘다.
- Ctrl+C 는 지금 턴이 끝난 뒤에 멈춘다. 그때까지의 결과를 쓴다.
- 결과: `--out` 디렉터리의 `g2-result.json` 과 `g2-result.md`. 답은 길이와 SHA-256 앞 12자만 남긴다.

### 무엇을 어떻게 재는가

| 기준 | 측정 |
| --- | --- |
| 성공 18턴 이상 (20턴의 90%) | `turn/completed` 의 `status` 가 `completed` 이고, 같은 턴의 `item/completed` `agentMessage` 에 글이 있다 |
| 중복 송신 0 | 턴의 id 가 driver 요청 id 이다. 턴마다 `turn/started` 가 1번인지 본다. tunnel home 의 `chat-jobs-v1` 에서 요청 id 별 작업 기록 (`sha256(id).json`) 을 읽기만 한다. 실행 중에 생긴 다른 id 의 작업 기록은 중복으로 센다. tunnel home 이 없으면 이 기준은 통과하지 못한다 |
| 끊김 뒤 회수 1번 이상 | `--recover-turn` 턴에서 작업 기록이 송신 확인 (`host_acknowledged`, `message_observed`, `progress_observed`) 이 되면 실행기가 띄운 Desktop 을 끄고 3초 뒤에 다시 띄운다. 이 Desktop 에는 같은 `AKRA_TUNNEL_HOME` 을 넘긴다. 시간만 보고 끄는 길 (`--recover-after-ms`) 은 tunnel home 이 없을 때뿐이다. 송신 확인 뒤에 끊었고, 턴이 `completed` 로 끝나고, 같은 요청 id 의 작업 기록이 재시작 뒤에 갱신되고, 새 작업 기록이 없으면 회수 1번이다. 송신 전에 끝난 턴이면 재시작만 하고 회수로 세지 않는다 |
| B8 Work 넘기기 카드 | 턴 동안 작업 기록을 1초마다 읽는다. `reason=chat_work_handoff` 이거나 `stayClicked` 면 카드가 나온 턴이다. "Chat에 머무르기" 누름은 `stayClicked` 이다 (core 가 요청마다 1번으로 막는다) |
| B8 카드 없는 멈춤 | 시간 안에 끝나지 않았고 Work 카드와 승인 카드가 없던 턴 |
| 승인 카드 | 작업 기록의 `approvalHistory` 의 수와 `clicked` 의 수. 누름은 0 이어야 한다. 실행기는 승인 메서드를 부르지 않는다 |
| 답 출처 | `agentMessage.akraAnswerSource` (`conversationRecord` 또는 `dom`). `akraRecordError` 는 지운 글로 남긴다 |
| thread 상태 | 턴 동안 받은 `thread/status/changed` 의 차례 (예: `active → idle`, `active → systemError`) |

"Work에서 계속하기" 누름과 계정 경고는 실행기가 재지 않는다. core 에는 "Work에서 계속하기" 를 누르는 경로가 없다.
둘은 화면을 보고 손으로 적는다.

## 실제 실행 순서 (B1 #3236 merge 뒤)

1. 사용자의 허락을 받는다. 허락 날짜, 턴 수, 대화 범위를 적는다.
2. 사용자의 Akra Desktop 과 Gateway 가 돌고 있지 않은지 본다. Windows 의 Gateway pipe 는 사용자마다 하나이다.

   ```powershell
   $sid = ([System.Security.Principal.WindowsIdentity]::GetCurrent()).User.Value
   Test-Path "\\.\pipe\akra-gateway-$sid"   # False 여야 한다
   ```

3. `dev` 에서 `akra-gateway` 와 Desktop 을 만든다: `cargo build --bin akra-gateway`, `npm --prefix desktop run build`.
4. Gateway 를 숨김으로 띄운다: `AKRA_CHATGPT_SHIM=1`, 격리된 `AKRA_HOME`. 기록 읽기에만 실제 `~/.codex` 의
   bearer 를 쓴다 (`CODEX_HOME`). 첫 줄 `akra-gateway listening on <endpoint>` 의 endpoint 를 쓴다.
5. 실행기를 띄운다. `--desktop electron` 은 이 checkout 의 Desktop 을 보이는 창으로 띄운다. 사용자의 실제 userData
   (`%APPDATA%\Akra ADE`, 위임 로그인) 와 실제 tunnel home (`%APPDATA%\AkraTunnel`) 을 쓴다. 실행기는 이 Desktop 만
   끄고 다시 띄운다.

   ```powershell
   node desktop/scripts/chatgpt-g2-runner.mjs `
     --endpoint "\\.\pipe\akra-gateway-$sid" --approved-on <허락 날짜> `
     --tunnel-home "$env:APPDATA\AkraTunnel" --desktop electron --out <결과 디렉터리>
   ```

   선택: `--turns 20`, `--per-thread 5`, `--recover-turn 3`, `--recover-after-ms 20000`, `--turn-timeout-ms 900000`,
   `--gap-ms 5000`, `--max-consecutive-failures 3`, `--desktop-warmup-ms 30000`. 환경 변수 `AKRA_GATEWAY_ENDPOINT`,
   `AKRA_TUNNEL_HOME` 도 받는다.
6. 끝나면 Gateway 를 끈다. `g2-result.md` 를 아래 양식에 옮기고, 계정 경고와 화면에서 본 것을 손으로 적는다.

## 배선 시험

`desktop/test/e2e/chatgpt-shim-g2-plumbing.mjs` (수동, `MANUAL_E2E_SPECS`). B1 의 `akra-gateway` 를 격리된 home 으로
숨겨 띄운다. local driver 가 없으므로 턴마다 "no local Desktop connection" 으로 실패해야 한다. Desktop 대신 빈 node
프로세스로 끊김 경로를 돌린다.

```powershell
$env:AKRA_GATEWAY_BIN = "<B1 의 akra-gateway.exe>"
node desktop/test/e2e/chatgpt-shim-g2-plumbing.mjs
```

## 기록 양식

```markdown
### 게이트 2 결과 (YYYY-MM-DD)

- 판정: 통과 / 미통과
- 사용자 허락: YYYY-MM-DD, 20턴, 텍스트 대화만 (도구 없음)
- 구성: Gateway `dev@<sha>` (격리 AKRA_HOME, 기록 읽기용 CODEX_HOME), Desktop `dev@<sha>` (보이는 창, 실제 userData와
  tunnel home), core `<pin>`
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
