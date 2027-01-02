# 57. 처음 쓰는 사람이 준비할 것을 알고 첫 부탁을 보내기

상태: **완료** (2026-12-25). 시안을 비교하고 추천안 A (준비 목록) 를 구현했다 · 기준일: 2026-12-25 (Asia/Seoul) · 기준 커밋: `cf5a49e1e` (origin/dev) ·
관련: [plan 26 Desktop 사용성](26-akra-desktop-usability.md) 의 S5, H3, U6, [plan 44 화면 시나리오](44-plan-screen-scenarios.md)

## 1. 문제

처음 앱을 열면 무엇이 준비돼야 하는지 알 수 없다. 2026-12-25 에 빈 `userData` 로 숨긴 창에서 보고, 코드에서 까닭을 확인했다.

- 스레드도 폴더도 없을 때 화면은 "무엇을 할까요?", 작은 "폴더 고르기…", 입력창이다. 무엇을 먼저 할지 말하지 않는다.
- Gateway 가 없으면 "연결이 끊겨 입력할 수 없습니다" 와 "끊김 · 8초 뒤 다시 연결" 만 보인다. 까닭과 할 일이 없다.
- Codex 를 실행하지 못하면 Gateway 는 닫힘 코드 1013 과 "codex app-server upstream is unavailable" 를 보낸다
  (`src/adapter/inbound/gateway/session.rs`). Desktop 은 `closed 1013` 으로만 적고 아무 데도 보이지 않는다. 사람은 끝없는 "끊김" 을 본다.
- 그 뒤에 Codex 를 설치해도 붙지 않는다. Gateway 는 시작할 때 Codex 를 한 번만 찾고 멈춘다 (`gateway_upstream.rs`).
- Desktop 은 Codex 로그인 여부를 묻지 않는다 (`account/read` 를 부르는 곳이 없다). 로그인하지 않은 사람은 첫 부탁을 보낸 뒤에야 실패를 본다.

## 2. 목표와 범위

- 첫 부탁을 보내기 전에 필요한 것 넷(Gateway, Codex, 로그인, 작업 폴더)의 지금 상태가 보인다.
- 막힌 것마다 까닭이 있고, 사람이 할 일이 있으면 단추나 명령이 하나 있다. 풀리면 화면이 스스로 바뀐다.
- 준비가 끝났고 스레드가 있으면 아무것도 보이지 않는다.
- 범위 밖: 패널을 소개하는 안내, 새 기능 화면(H6), API 키 로그인, Codex 를 대신 설치하는 일.

## 3. 결정할 것

- Q-57-1 시안: A 를 추천한다. 답은 아래 `고른 시안` 에 적는다.
- Q-57-2 로그인: 공식 `account/login/start` 를 쓴다. 사람이 "로그인" 을 누를 때만 보내고, 받은 주소를 기본 브라우저로 연다. Desktop 은 토큰을
  받지도 저장하지도 않는다.
- Q-57-3 plan 26 의 U-6 은 안내를 끝냈는지를 앱 설정에 저장한다. A 와 C 는 지금 상태로만 정하므로 저장할 값이 없다.

## 4. 구현 순서

1. main 이 끊긴 까닭을 `ConnectionState.cause` 로 준다: `gateway` (이어서 세 번 붙지 못함) 또는 `codex` (닫힘 코드 1013). 다시 연결하는
   동안에도 남고, Codex 가 처음 답하면 없어진다. Gateway 는 Codex 를 찾을 때까지 다시 찾는다. 닫는 까닭은 클라이언트가 읽은 뒤에 닫는다:
   Windows 의 진짜 Gateway 에서는 1013 이 1006 으로 도착했다.
2. 연결되면 `account/read` 를 읽는다 (`refreshToken: false`). `account/login/completed` 와 `account/updated` 가 오면 다시 읽는다. 로그인의
   결과는 `loginId` 로 맞춘다: 다시 누르면 앞 로그인의 취소가 실패로 온다.
3. 새 스레드 화면의 제목 아래(`home-start`)에 고른 시안을 둔다.
4. 화면 시험을 더하고 [current product](../reference/current-product.md) 와 plan 26 의 표를 고친다.

## 5. 사용자 화면

사용자의 질문:

- 시작하려면 무엇이 필요한가? 무엇이 이미 됐는가?
- 왜 보낼 수 없는가? 내가 할 수 있는 일은 무엇인가?

시나리오: `desktop/scenarios/57-first-run/scenario.ts`. 자리 `home-start` 의 제품 화면을 그대로 보인다. 단계는 `folder` (폴더만 고르면 될 때), `login` (로그인하지 않았을 때), `codex` (Codex 가 없을 때)이다.

### 시안

| id | 사용자가 보는 것 | 답하는 질문 | core 가 지원할 것 |
| --- | --- | --- | --- |
| A · 준비 목록 | 제목 아래에 넷의 상태가 한 목록으로 있다. 할 일에만 단추나 명령이 있다 | 된 것과 남은 것이 함께 보인다. 입력창이 아래로 밀린다 | 없음 |
| B · 안내 창 | 처음 한 번 창이 뜬다. 세 단계를 넘긴다 | 한 번에 하나만 본다. 화면을 가리고, 건너뛰면 다시 볼 길이 필요하다. 본 적이 있는지 저장해야 한다 | 없음 |
| C · 막힌 것 한 줄 | 지금 막힌 것 하나만 한 줄로 있다 | 자리를 가장 적게 쓴다. 몇 가지가 남았는지는 모른다 | 없음 |

구현한 화면의 그림이다: 폴더만 고르면 될 때, 로그인하지 않았을 때, Codex 가 없을 때. B 와 C 의 그림과 코드는 지웠다. 비교한 그림은 고른 근거의 PR 본문에
남아 있다.

![시안 A: 넷의 상태가 한 목록으로 있고 할 일에만 단추가 있다](screens/57-first-run-A.png)

고른 시안: A

고른 근거: [PR #3998 의 선택 댓글](https://github.com/RefinedStone/akra-desktop/pull/3998#issuecomment-8039232245). 사용자가 맡긴 대로 추천안을 골랐다. 된 것과 남은 것을 함께 보이고, 안내를 보았는지 저장할 필요가 없다.

### core 범위

| 화면 요소 | core 가 줄 값이나 동작 | 조각 |
| --- | --- | --- |
| Gateway 와 Codex 의 상태 | 지금의 연결 상태와 닫힘 코드 그대로이다. Gateway 가 Codex 를 다시 찾는다. 새 core 칸은 없다 | - |
| 로그인 | 공식 app-server 의 `account/read` 와 `account/login/start`. Gateway 는 지금처럼 전달만 한다 | - |

걸어 보기: `cd desktop && npm run scenario -- 57-first-run`.
