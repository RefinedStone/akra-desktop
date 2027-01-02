# 35. Akra Desktop 화면 증거 고리 (수집, 판정, 수정, 재확인)

상태: **제안**. 현재 제품 동작을 설명하지 않는다. · 기준일: 2026-12-03 (Asia/Seoul) ·
기준 커밋: `5b98f566` (`origin/dev`, §2 의 시험 실행) ·
관련: [plan 24 증거](24-akra-evidence-harness.md), [plan 26 Desktop 사용성](26-akra-desktop-usability.md),
[plan 33 사용자 흐름](33-akra-desktop-user-flows.md),
[R9 에이전트 브라우저](17-akra-desktop/roadmap/R9-agent-browser-and-screenshots.md),
[R10 블루프린트](17-akra-desktop/roadmap/R10-blueprint-port.md)

## 한 줄 요약

Akra Desktop 의 화면 시험은 요소가 있는지를 확인한다. 화면이 맞게 보이는지는 확인하지 않는다. 이 계획은 흐름을
걸으면서 상태가 바뀔 때만 화면을 모으고, 세 층(기계 검사, 변경 비교, LLM 판정)으로 결함을 찾고, 고친 뒤 같은 자리를
다시 모아서 닫는 고리를 만든다. 새 구동 도구는 넣지 않는다. 이미 있는 `playwright-core` 로 된다.

## 범위

- 대상은 `desktop/` 이다. TUI 와 Admin 은 다루지 않는다.
- 이 문서는 개발 절차와 시험 도구의 계획이다. 제품 기능이 아니다. kernel 계약을 바꾸지 않는다.
- 시험과 CI 는 모델을 부르지 않는다 (D-13). LLM 판정은 사용자가 시작한 에이전트 세션 안에서만 한다.
- 다른 제품과 skill 의 코드와 문구를 옮기지 않는다. 구조와 기준만 참고한다.

## 1. 지금 (근거)

`5b98f566` 의 `desktop/` 에서 세었다.

| 사실 | 값 | 근거 |
| --- | --- | --- |
| 화면 시험 | 67개 (기본 61, 수동 6) | `desktop/test/e2e/`, `scripts/e2e-specs.mjs` |
| 캡처하는 시험 | 30개. 대부분 환경 변수를 줘야 찍는다. 그 이름이 16개이다 (`AKRA_QA_SCREENSHOT`, `AKRA_TOPBAR_EVIDENCE`, …) | `page.screenshot`, `capturePage` 호출 |
| 숨긴 창 캡처 우회 | 14개 시험이 "`capturePage` 를 두 번 부른다"는 코드를 각자 가진다 | 예: `git-graph.mjs`, `issues-panel.mjs` |
| 배치 검사 | 7개 시험이 자기 화면만 손으로 잰다. `top-bar-layout.mjs` 는 위 막대만, 폭 1000 과 1600 에서 잰다 | `getBoundingClientRect` 호출 |
| 사용자 홈 격리 | 2개 시험만 `HOME` 을 바꾼다. runner (`scripts/run-e2e.mjs`) 는 바꾸지 않는다 | - |
| 캡처를 읽는 절차 | 없다. 기준 화면도, 실행 사이의 비교도 없다 | - |
| 최근 60일 커밋 | `fix(desktop)` 153개, `feat(desktop)` 106개 | `origin/dev` 의 제목 머리말. 원인은 가르지 않았다 |
| 흐름 계획의 근거 | plan 26 과 plan 33 은 문서와 소스로 썼다. 두 문서가 "화면 동작은 확인하지 않았다"고 적었다 | 두 문서의 §1 |

요약: 화면을 모으는 코드는 흩어져 있고, 모은 화면을 보는 단계가 없다. 그래서 눈에 보이는 결함이 시험을 통과한다.

## 2. 시험 실행 (2026-12-03)

이 계획의 방법이 실제 앱에서 되는지 먼저 돌려 보았다. 스크립트는 저장소 밖의 임시 폴더에 두었다. 저장소는 바꾸지 않았다.

방법:

- 빌드한 앱을 `playwright-core` 1.59.1 의 `_electron` 으로 숨긴 창(`AKRA_DESKTOP_HIDDEN=1`)에 띄웠다. Electron 은 45.2.3 이다.
- 가짜 Gateway 에 녹화 2개(`approval-thread-list`, `approval-turn`)를 물렸다.
- 길: 홈 → 명령 팔레트 → 스레드(승인 대기) → 승인 뒤 → 오른쪽 패널 7개 → 창 900×620 → 720×560 → 어두운 화면.
- 관측점마다 한 일: aria snapshot 과 창 크기, 테마로 상태 지문을 만든다. 지문이 새것이면 `webContents.capturePage()` 로
  찍는다. 그다음 DOM 의 자리 값으로 배치를 검사한다 (약 80줄).

결과:

| 항목 | 값 |
| --- | --- |
| 걸린 시간 | 22.3초 (앱 시작 포함) |
| 관측점 | 17개. 캡처 15, 같은 상태라서 건너뜀 1, 대본 오류 1 (설정 창의 단축키는 메뉴 가속기라서 page 키 입력으로 열리지 않았다) |
| 모델 턴 요청 | 0 |
| console 오류 | 0 |
| 그림 | 15장, 합 2.8 MB (화면 배율 2, 2560×1600) |
| aria snapshot | 장마다 1.0 – 3.5천 자 |
| 블루프린트 | 같은 방법으로 찍힌다 (`AKRA_DESKTOP_BLUEPRINT=1`) |
| ref 로 조작 | `page.ariaSnapshot({ mode: "ai" })` 의 ref 를 `aria-ref=e35` 로 눌렀다. 스레드가 열렸다. snapshot 은 10 ms 가 걸렸다 |

찾은 것. 15장 가운데 5장과 블루프린트 1장을 LLM(이 문서를 쓴 세션)이 눈으로 보았다.

| ID | 조건 | 관측 | 찾은 층 |
| --- | --- | --- | --- |
| P1 | 720×560, 오른쪽 패널 열림 | 위 막대에서 폴더 이름의 글자 위에 단추 2개가 겹친다 | 눈. 기계 검사는 찾지 못했다: 단추끼리만 비교했다 |
| P2 | 900×620 과 720×560, 패널 열림 | 대화의 글이 패널 경계에서 잘린다. 대화 영역에 가로 스크롤 막대가 생긴다. 입력창이 좁아진다 | 눈. 기계 검사는 720 에서 "가려진 단추 1개"만 냈다 |
| P3 | 1280×800, 패널 열림 | 패널의 탭 줄이 넘친다. 끝 탭의 글자가 잘리고 탭 아래에 가로 스크롤 막대가 보인다 | 눈 |
| P4 | 900×620 | 위 막대의 스레드 제목이 79px 로 줄었다 (필요한 폭은 455px). 전체 제목을 볼 방법(`title`)이 없다 | 기계 검사 |
| P5 | 창 크기 | 본 창에 최소 크기가 없다. 그래서 사용자가 P1 과 P2 의 크기를 만들 수 있다 | 소스 (`src/main/index.ts`) |
| P6 | 모든 화면 | "타입을 다시 생성하세요"라는 개발자용 문구가 본문 위에 나온다 | 눈. fixture 의 버전 차이에서 나왔다. 실제로는 설치한 Codex 의 버전이 다르면 늘 나온다 (2026-12-25 확인: 0.177.1 과 0.171.0). 그날 고쳤다: 본문 위의 줄을 없애고 연결 진단에서 말한다 |
| P7 | 이슈 패널, 스킬 패널 | 가짜 Gateway 에 녹화가 없어서 패널이 내부 오류 글을 그대로 보였다. 패널 7개 중 2개가 의도한 상태가 아니다 | 수집의 한계 |
| P8 | 스킬 패널 | 실제 사용자 홈의 스킬 이름과 경로가 캡처에 들어갔다 | 격리의 구멍 (§1 의 "사용자 홈 격리") |
| P9 | 스레드 목록 | "392일" 같은 상대 시간이 날마다 바뀐다. 그림 비교가 날마다 달라진다 | 결정성 |

배운 것:

1. 숨긴 창 캡처, 상태 지문, ref 조작은 지금 있는 의존성만으로 된다.
2. 눈이 4건(P1, P2, P3, P6)을, 기계 검사가 1건(P4)과 P2 의 일부를 찾았다. 두 층이 모두 필요하다. P1 과 P3 은 규칙으로
   옮길 수 있다 (§6.1 의 L-08, L-09).
3. 상태 fixture 가 없으면 캡처는 오류 화면이 된다 (P7).
4. 홈 격리와 고정 시계는 수집기가 맡아야 한다 (P8, P9). 지금은 `skills.mjs` 처럼 시험이 각자 `HOME` 을 바꾼다.
5. 밖의 도구가 디버깅 포트(`--remote-debugging-port`)로 붙는 길은 이 실행에서 되지 않았다. 포트는 `/json/version` 에
   답했다. 그러나 page 대상 목록이 비어 있었고 연결이 끝나지 않았다. 원인은 찾지 않았다.

## 3. 조사 (2026-12-03 에 읽음)

같은 필요가 널리 있다. 구동 도구, 리뷰 skill, 비교 도구, 연구가 각각 있다. 한 벌로 묶인 것은 없었다. 출처는 §13 에 있다.

### 3.1 앱을 구동하고 모으는 도구

| 도구 | 라이선스 | Electron | 판단 |
| --- | --- | --- | --- |
| Playwright `_electron` (`playwright-core`) | Apache-2.0 | 공식 API 이다 (문서는 "experimental"로 적는다). 창은 보통의 `Page` 이다 | **쓴다.** 이미 있다. main 접근, 숨긴 창, 가짜 Gateway 가 모두 된다 |
| Playwright trace | Apache-2.0 | `electronApp.context().tracing` 을 직접 불러야 한다 | V2 에서 확인한다. 나중에 DOM 을 다시 볼 수 있다 |
| playwright-mcp | Apache-2.0 | Electron 지원 요청을 받지 않았다 (#994, #1291) | 쓰지 않는다 |
| playwright-cli | Apache-2.0 | Electron 선택지가 없다. 관리자는 "`attach --cdp` 를 해 보라"고만 했다 (#384) | 쓰지 않는다 |
| chrome-devtools-mcp | Apache-2.0 | "공식 지원 계획이 없다" (#117). 사용자 보고로는 붙는다 | 쓰지 않는다 |
| agent-browser | Apache-2.0 | 문서가 있다: 디버깅 포트에 `connect` | 지금은 쓰지 않는다. §2 의 5번을 풀면 다시 본다 |
| Electron 전용 MCP 서버 4종 | ISC, MIT | 된다고 적는다 | 쓰지 않는다. 사용자가 적다 (별 12 – 100) |
| Midscene.js, Stagehand, browser-use, Skyvern | MIT, AGPL-3.0 | 시각 모델이 조작한다. 단계마다 모델을 부른다 | 쓰지 않는다. renderer 에 test id 가 568개 있다. DOM 조작이 싸고 결정적이다 |
| rrweb, Chromatic 과 Percy 의 DOM 보관 | MIT, SaaS | DOM 을 다른 브라우저에서 다시 그린다 | 쓰지 않는다. 실제 창의 배치와 다를 수 있다 |
| OS 화면 조작 (computer use) | - | 앱 메뉴, OS 대화상자에 쓴다 | 범위 밖 (§10) |

### 3.2 리뷰 skill 과 절차

| 항목 | 라이선스 | 무엇을 하는가 | 가져올 것 |
| --- | --- | --- | --- |
| OneRedOak design-review | MIT | Playwright MCP 로 찍는다. 7 단계. `[Blocker]` – `[Nitpick]` | "문제를 적고 처방은 적지 않는다" |
| gstack `/qa`, `/design-review` | MIT | 탐색 → 분류 → 수정 고리 → 최종 확인. 결함마다 전과 후의 캡처 | 수정 고리의 규칙: 전과 후의 캡처, 회귀이면 되돌린다, 수정 수의 상한. 설치하지 않는다 |
| impeccable `critique`, `polish` | Apache-2.0 | 결함 ID 가 고정이다. 다음 실행이 "고침, 일부, 열림, 미확인"을 표시한다. 판정자와 탐지기를 나눈다 | 고정 ID, "지난 실행 뒤" 표시, 다른 맥락의 판정자 |
| jezweb `ux-audit` | MIT | 흐름 감사. 결함마다 재현, 관측, 기대, 증거, 의심 위치를 적는다. 고친 부분만 다시 걷는다 | 결함 기록의 칸, 고친 부분만 다시 걷기 |
| openai/skills `playwright-interactive` | Apache-2.0 | Electron 을 직접 띄운다. 기능 QA 와 시각 QA 를 나눈다. 시작 창 크기를 확인한다 | 두 QA 를 나누는 것 |
| arla6ka `ui-review` | MIT | 상태마다 캡처와 접근성 트리를 남긴다. 수정을 "지금 빌드에서 실패하는 검사"로 쓴다 | 수정을 검사로 쓰기 |
| Nielsen 10 원칙, cognitive walkthrough skill | MIT | 단계마다 네 질문을 한다 | 흐름 질문 (§6.3) |
| Vercel `web-design-guidelines`, ui-ux-pro-max, rams | MIT | 코드만 읽는다. 화면을 찍지 않는다 | 주 수단으로 쓰지 않는다. 눈에 보이는 결함을 잡지 못한다 |
| Storybook MCP | MIT | 컴포넌트 단위 | 쓰지 않는다. story 가 없다. 블루프린트가 그 자리이다 |

이 항목들에서 되풀이되는 점검은 20개쯤이다: 주 행동 하나, 간격과 정렬, 넘침과 겹침, 대비, 창 크기별 배치, 상태(빈,
불러오는 중, 오류), 키보드 길, 이름, console 오류, 긴 글, 문구, 막다른 화면 등. §6 은 이것을 Akra 에 맞게 줄였다.

### 3.3 기계 검사와 비교 도구

| 도구 | 라이선스 | 판단 |
| --- | --- | --- |
| DOM 배치 검사 라이브러리 | - | 쓸 만한 것을 찾지 못했다 (찾은 것은 별 0 – 1). 직접 쓴다. §2 의 스크립트가 출발점이다 |
| axe-core | MPL-2.0 | 대비(`color-contrast`)와 대상 크기(`target-size`)에 쓴다. `@axe-core/playwright` 는 Electron 에서 `context.newPage()` 로 실패한다는 보고가 있다 (#1141). axe-core 원본을 `page.evaluate` 로 넣는 방법을 V1 에서 확인한다 |
| pixelmatch (ISC), odiff (MIT), looks-same (MIT) | - | 바뀐 화면의 차이 그림에 하나만 쓴다 (V2). looks-same 의 `diffClusters` 는 바뀐 영역의 상자를 준다 |
| Playwright `toHaveScreenshot` | Apache-2.0 | 쓰지 않는다. OS 마다 기준 그림이 필요하다. 이 저장소의 화면 시험은 runner 없는 스크립트이다 |
| reg-cli | MIT | 두 폴더를 비교한 HTML 을 만든다. 필요하면 V2 에서 쓴다 |
| Lost Pixel, BackstopJS, Galen | - | 쓰지 않는다: 보관됨, URL 전용, Selenium 기반 |
| Chromatic, Percy, Applitools, Argos | SaaS | 쓰지 않는다. 캡처를 밖에 올린다 |

### 3.4 LLM 판정의 한계 (연구)

| 출처 | 숫자 | 설계에 주는 뜻 |
| --- | --- | --- |
| Duan 외, CHI 2024 | UI 를 JSON 으로만 받은 GPT-4: 제안의 52% 가 정확했다. 겹침이 없는데 겹친다고 보고했다 | DOM 만 주면 없는 결함을 만든다. 그림을 함께 준다 |
| UICrit, UIST 2024 | 예시(few-shot)와 시각 프롬프트로 점수가 0.31 → 0.48 (사람은 0.75) | 실제 결함의 예를 함께 준다 |
| Guerino 외, 2025 | 전문가 결함 66건 중 14건(21.2%)만 찾았다. 보고의 24.3% 가 거짓이다 | 기준 없는 비평은 놓치고 지어낸다. 게이트로 쓰지 않는다 |
| WebDevJudge, ICLR 2026 | 가장 좋은 판정의 일치는 70.34% (사람 84.56%). 코드와 그림을 함께 주면 그림만보다 좋다. 예/아니오 기준이 점수보다 좋다 | 그림과 DOM 을 함께 준다. 예/아니오로 묻는다 |
| Macklon, Bezemer, 2025 | 정상 기준 화면을 함께 주면 정밀도 중앙값이 34 – 50% → 100%. 배치 결함의 재현율은 20% | 전후 짝이나 블루프린트 짝을 준다. 배치는 기계가 본다 |
| ScreenProof, 2026 | 기준 없이 그림만 주면 정상 화면의 18 – 62% 를 결함이라고 한다 | 기준 없는 LLM 게이트는 정상 빌드를 막는다 |
| WebGen-V, 2025 | 전체 화면 F1 0.46, 구역 그림과 글 F1 0.78 | 구역으로 잘라서 준다 |
| Anthropic vision 문서 | 그림 토큰 = ⌈폭/28⌉ × ⌈높이/28⌉. 1280×800 은 1,334 | 배율 1 의 그림을 보낸다 |
| Claude Code 모범 사례, OpenAI frontend 지침 | 에이전트가 캡처로 스스로 확인하라고 적는다 | 절차를 `AGENTS.md` 에 넣는다 |

결론: LLM 은 "한눈에 보이는 결함"을 찾는다 (§2). 그러나 기준 없이 혼자 쓰면 놓치고 지어낸다. 그래서 배치는 기계가 먼저
보고, LLM 에게는 짝과 예/아니오 기준을 준다.

## 4. 결정 (제안)

- **VE-1 구동 도구:** `playwright-core` 의 `_electron` 만 쓴다. 새 구동 도구, MCP 서버, SaaS 를 넣지 않는다. §2 의 실행이
  이 도구만으로 됐다. R9 의 D-17 과 같은 방향이다.
- **VE-2 수집 단위:** 관측점이다. 대본이 `observe("이름")` 을 부른다. 상태 지문은 창 크기, 테마, 영역별 확대 값, aria
  snapshot 의 SHA-256 이다. 같은 지문은 찍지 않는다. 지문은 한 실행 안의 중복만 거른다. 실행 사이의 비교는 그림으로
  한다. 영역별 확대는 CSS `zoom` 이라 aria snapshot 을 바꾸지 않는다. 그래서 확대 값을 지문에 넣는다. §6.2 의 필수
  관측점은 `observe("이름", { required: true })` 로 부르고, 지문이 같아도 찍는다.
- **VE-3 세 층:** 1층 기계 검사는 결정적이다. 게이트가 될 수 있다. 2층 변경 비교는 "무엇이 바뀌었는가"만 낸다. 3층
  LLM 판정은 제안이다. 게이트가 아니다.
- **VE-4 모델 호출의 자리:** 3층은 사용자가 시작한 에이전트 세션(Claude Code, Codex)이 run 폴더를 읽어서 한다. CI 와
  `npm run e2e` 는 모델을 부르지 않는다. 앱의 턴도 쓰지 않는다 (D-13).
- **VE-5 증거의 자리:** `desktop/test-results/visual/<run>/` 이다. git 이 이미 무시한다. 캡처와 기준 그림을 저장소에 넣지
  않는다. 비교는 같은 기계에서 base 와 head 를 찍어서 한다. PR 에 붙이는 그림은 격리한 홈과 fixture 로만 만든다.
- **VE-6 판정에는 기준이 있다:** LLM 에게 그림만 주지 않는다. 묶음은 그림(배율 1), aria snapshot, 1층 결과, 짝, 예/아니오
  점검표이다. 짝은 이전 실행의 같은 관측점이거나 블루프린트의 같은 화면이다.
- **VE-7 결함은 자리를 가리킨다:** 결함마다 관측점, 규칙 ID, 영역(좌표)이나 요소(test id, ref)가 있다. 가리키지 못하는
  결함은 버린다.
- **VE-8 닫는 것은 재수집이다:** 수정 뒤 같은 관측점을 다시 모은다. 1층 결함은 규칙이 통과해야 닫힌다. 3층 결함은 사람이
  전과 후의 그림을 보고 닫는다. 3층 결함을 규칙으로 옮길 수 있으면 1층 규칙을 더한다 (P1 → L-08).
- **VE-9 판정자는 만든 쪽이 아니다:** 화면을 고친 세션은 그 화면을 판정하지 않는다. 새 맥락의 읽기 전용 에이전트가
  묶음만 받아서 판정한다 (plan 24 §4.5 의 게이트 리뷰어와 같은 생각이다).
- **VE-10 절차의 자리:** `docs/reference/desktop-visual-review.md` 한 파일과 `desktop/AGENTS.md` 의 두세 줄이다. Claude
  Code 와 Codex 가 같은 글을 읽는다. skill 로 포장하지 않는다. 필요가 생기면 한다.

## 5. 구조

```text
흐름 대본 (desktop/test/visual/flows/*.mjs)   가짜 Gateway · 격리한 홈 · 고정 시계 · 숨긴 창
   | observe("이름")
   v
수집기 (desktop/test/visual/observe.mjs)
   +- 상태 지문      창 크기 + 테마 + 영역별 확대 + aria snapshot -> SHA-256. 같으면 건너뛴다 (필수 관측점은 찍는다)
   +- 캡처           webContents.capturePage() 두 번 (숨긴 창). 배율 1 로 줄인다
   +- aria snapshot  mode: "ai". ref 가 있다
   +- 1층 기계 검사   §6.1 의 규칙
   +- 관찰           console 오류, pageerror, 실패한 요청
   v
run 폴더 (desktop/test-results/visual/<run>/)
   |
   +- 2층 비교        두 run -> 새것, 바뀜, 없어짐, 같음. 바뀐 것만 차이 그림
   +- 3층 판정 묶음    바뀐 관측점마다 [그림, aria, 1층 결과, 짝, 점검표]
   v
findings.md -> 수정 -> 같은 관측점 재수집 -> 닫기
```

run 폴더:

```text
manifest.json        관측점: 이름, 지문, 창 크기, 테마, 파일, 건너뜀
<번호>-<이름>.png      배율 1
<번호>-<이름>.aria.yml aria snapshot
machine.json         1층 결과: 규칙 ID, 요소, 숫자
console.json         console 오류, pageerror, 실패한 요청
findings.md          3층 결과와 상태 (V3)
```

두 가지 쓰는 방법:

- **나중에 보기:** run 폴더만 읽는다. 앱이 필요 없다. 3층 판정의 기본이다.
- **띄운 채로 조작:** 작은 구동 스크립트가 같은 `_electron` 실행을 잡고 있고, 로컬 명령을 받는다: `snapshot`,
  `click <ref>`, `type`, `press`, `resize`, `theme`, `observe`. ref 조작은 §2 에서 확인했다 (V6).
- 실제 Gateway 에 물릴 때는 임시 `AKRA_HOME` 을 쓴다. 턴이 필요한 흐름은 사용자가 허락한 때만 한다.

## 6. 판정 기준

### 6.1 1층 규칙 (초안)

규칙마다 일부러 깨뜨린 fixture 가 있고, 단위 시험이 그 fixture 를 잡는지 확인한다.

| ID | 결함 | §2 의 실행 |
| --- | --- | --- |
| L-01 | 같은 부모의 조작 요소 둘이 2px 넘게 겹친다 | 0건 |
| L-02 | 글이 말줄임 없이 잘린다 (`scrollWidth > clientWidth`, `overflow: hidden`) | 0건 |
| L-03 | 말줄임이 있는데 전체 글을 볼 방법(`title`)이 없다 | P4 |
| L-04 | 조작 요소가 창 밖에 있고 스크롤하는 부모가 없다 | 0건 |
| L-05 | 조작 요소의 가운데를 다른 요소가 덮는다 (hit test) | P2 |
| L-06 | 조작 요소에 이름이 없다 | 0건 |
| L-07 | 조작 요소가 24px 보다 작다 (WCAG 2.2 의 target size) | 16px 기준으로 0건 |
| L-08 | 글 상자와 조작 요소가 겹친다 | 새 규칙. P1 을 잡는다 |
| L-09 | 탭 줄, 도구 줄 같은 한 줄 영역이 넘친다 | 새 규칙. P3 을 잡는다 |
| L-10 | 문서 전체가 창보다 크다 | 0건 |
| L-11 | console 오류, pageerror, 실패한 요청이 있다 | 0건 |
| L-12 | 대비가 WCAG AA 보다 낮다 (axe-core) | 하지 않았다 |

### 6.2 창 크기와 테마

| 이름 | 크기 | 이유 |
| --- | --- | --- |
| 기본 | 1200×800 | 본 창의 시작 크기 (`src/main/index.ts`) |
| 좁음 | 900×620 | 노트북 화면의 절반쯤 |
| 최소 | 정할 것 (§11 의 1번) | 지금은 최소 크기가 없다 (P5) |
| 큼 | 1600×1000 | 기존 시험이 쓰는 값 |

밝은 화면과 어두운 화면을 모두 모은다. 영역별 확대(plan 26 U-3)는 본문 150% 를 한 번 모은다. 이 관측점은 필수다 (VE-2).

### 6.3 3층 점검표 (예/아니오)

화면마다:

| ID | 질문 |
| --- | --- |
| J-01 | 이 화면의 주 행동이 하나로 보이는가 |
| J-02 | 같은 종류의 요소가 같은 간격과 정렬을 쓰는가 |
| J-03 | 글이 잘리거나 겹치는가, 뜻 없는 스크롤 막대가 있는가 (1층이 놓친 것) |
| J-04 | 빈 상태, 불러오는 상태, 오류 상태가 다음 행동을 말하는가 |
| J-05 | 화면의 말이 사용자의 말인가 (개발자용 문구, 내부 오류 글, 영어와 한국어의 섞임) |
| J-06 | 아이콘만 있는 단추의 뜻을 알 수 있는가 |
| J-07 | 블루프린트의 같은 화면과 무엇이 다른가 (없음, 있음, 다름) |
| J-08 | 밝은 화면과 어두운 화면에서 같은 것이 보이는가 |

흐름마다 (plan 33 의 일곱 단계. 앞의 네 질문은 cognitive walkthrough 의 질문이다):

| ID | 질문 |
| --- | --- |
| F-01 | 사용자가 지금 할 일을 아는가 |
| F-02 | 그 행동의 단추가 보이는가 |
| F-03 | 단추의 말이 그 일과 이어지는가 |
| F-04 | 누른 뒤에 진행된 것이 보이는가 |
| F-05 | 막다른 화면이 있는가 (돌아갈 길과 다음 길) |
| F-06 | 단계를 끝내는 데 몇 번 누르는가 (대본이 센다) |

### 6.4 결함 기록의 형식

```text
VF-<run>-<번호>
관측점: thread-completed @ 720x560 light
규칙:   L-08 (1층) 또는 J-03 (3층)
심각도: S1 쓸 수 없다 · S2 한눈에 보인다 · S3 다듬기
증거:   그림 파일, 영역 [x, y, 폭, 높이], 요소 (test id 또는 ref), 1층의 숫자
관측:   무엇이 보이는가. 처방은 적지 않는다
기대:   무엇이 보여야 하는가. 근거는 블루프린트 화면, plan 33 의 항목, 규칙 가운데 하나이다
확신:   높음 · 중간 · 낮음 (3층만)
상태:   열림 -> 수정 (커밋) -> 재수집 통과 -> 닫힘. 또는 버림 (이유)
```

## 7. 고리 (절차)

1. **수집.** `npm run visual` 을 돌린다 (V1). 가짜 Gateway, 격리한 홈, 고정 시계를 쓴다.
2. **1층.** 같은 실행이 `machine.json` 을 쓴다.
3. **2층.** 이전 run 과 비교한다. "같음"은 판정에 보내지 않는다.
4. **3층.** 새 맥락의 읽기 전용 에이전트가 바뀐 관측점의 묶음을 읽고 `findings.md` 를 쓴다.
5. **분류.** 사람이 S1 과 S2 를 확인한다. 거짓 결함은 "버림"과 이유로 남긴다. 버린 것은 다음 판정의 반례로 쓴다.
6. **수정.** 결함 하나에 커밋 하나이다. 3층 결함을 규칙으로 옮길 수 있으면, 규칙과 깨뜨린 fixture 를 먼저 더한다.
7. **재수집.** 고친 관측점만 다시 모은다. 전과 후의 그림을 run 폴더에 둔다.
8. **닫기.** 1층 결함은 규칙이 통과하면 닫는다. 3층 결함은 사람이 본 뒤 닫는다. 같은 결함이 3번 남으면 사람에게
   넘긴다 (plan 24 §4.4 와 같은 규칙).

## 8. 순서

조각 하나가 PR 하나이다. 완료 기준의 "확인하는 곳"은 plan 24 의 channel 이름을 쓴다.

| 조각 | 내용 | 완료 기준 (증거) |
| --- | --- | --- |
| V1 수집기와 1층 | `desktop/test/visual/`: 실행 도우미(격리한 홈, 고정 시계, 숨긴 창 캡처), `observe()`, 상태 지문, 규칙 L-01 – L-11, 중심 흐름 대본 1개 (§2 의 길 × §6.2), `npm run visual` | `command`: 규칙마다 깨뜨린 fixture 를 잡는 단위 시험. 코드를 바꾸지 않고 두 번 돌리면 지문이 모두 같다. 같은 aria·창 크기·테마에서 본문 100% 와 150% 를 연속 관측하면 그림이 2장 남는다. P1 – P4 가 `machine.json` 에 나온다. 턴 요청 0 |
| V2 비교와 보기 | 두 run 의 비교, 바뀐 관측점의 차이 그림, 전과 후를 나란히 놓은 HTML 한 장 (로컬 파일) | `command`: CSS 한 줄을 일부러 바꾼 실행에서 그 관측점만 "바뀜"이다 |
| V3 판정 절차 | `docs/reference/desktop-visual-review.md` (§6.3, §6.4, §7), `desktop/AGENTS.md` 의 안내. 판정기를 잰다: 결함 10개를 일부러 심고, 1층과 3층이 몇 개를 잡고 몇 개를 지어내는지 적는다 | `docs/validation/` 의 기록: 심은 결함의 재현율, 거짓 결함의 수, 첫 전체 판정의 결함 목록 |
| V4 상태 fixture | 상태 목록: 빈 목록, 불러오는 중, 오류, 긴 한국어 제목, 스레드 많음, 승인, 실패, 끊김. 패널마다 녹화나 합성 응답. 실제 화면과 블루프린트의 짝 표 | `screen`: 패널 7개가 의도한 상태로 찍힌다 (P7 이 없다). 짝이 5개 이상이다 |
| V5 게이트 | 1층을 `Desktop Screen Tests` 에 넣는다. 처음은 `observe` (기록만) 이다. 한 규칙의 결함이 0 이 되면 그 규칙을 막는 것으로 바꾼다 | `command`: CI 산출물에 `machine.json` 이 있다. 막는 규칙의 목록이 문서에 있다 |
| V6 흐름 판정과 조작 | plan 33 의 일곱 단계 대본, F-01 – F-06, 띄운 채로 조작하는 구동 스크립트 | `screen`: 단계마다 누른 횟수와 막다른 화면의 목록. plan 33 §4 의 표를 화면 증거로 다시 쓴다 |
| V7 기존 시험 옮기기 | 캡처하는 30개 시험의 캡처 코드를 `observe()` 로 바꾼다. 환경 변수 16개를 없앤다 | `command`: 캡처 우회 코드가 한 곳에만 있다 |

- V1 → V2 → V3 순서이다. V4 는 V1 뒤에 따로 갈 수 있다. V5 는 V1 의 결함을 고친 뒤이다. V7 은 조금씩 한다.
- V7 이 끝나면 기존 시험 61개가 모두 수집원이 된다. 새 흐름 대본을 많이 쓰지 않아도 관측점이 늘어난다. 같은 상태는
  지문이 거른다.
- §2 의 결함은 이 계획과 따로 작은 PR 로 고친다: P1, P2, P5 (좁은 창), P3 (탭 줄), P4 (제목의 `title`), P8 (runner 의
  홈 격리).

## 9. 비용

| 항목 | 값 | 근거 |
| --- | --- | --- |
| 수집 1회 | 약 22초, 15장 | §2 |
| 그림 1장의 토큰 | 1,334 (1280×800) | ⌈1280/28⌉ × ⌈800/28⌉ = 46 × 29 |
| aria snapshot 1개 | 약 0.3 – 1.2천 토큰 | 1.0 – 3.5천 자. 자 수 ÷ 3 으로 어림했다 |
| 전체 판정 (15장) | 입력 약 3 – 4만 토큰 | 위의 합 |
| 바뀐 것만 판정 | 보통 1 – 5장 | 어림 |
| 디스크 | 15장에 2.8 MB (배율 2). 배율 1 이면 더 작다 | §2 |

## 10. 하지 않는 것

- 시각 모델이 앱을 조작하는 도구, SaaS 시각 시험, Storybook. 이유는 §3 에 있다.
- CI 의 LLM 판정과 사람 없는 자동 수정. 사람 없이 턴을 시작하는 일은 Desktop 의 일이 아니다 (plan 33 UF-4).
- 기준 그림의 커밋. OS 마다 글꼴이 다르게 그려진다. 저장소도 커진다.
- 사용자용 기능. 이 계획은 개발 절차이다. plan 24 의 `screen` channel (E6)은 이 run 폴더를 증거로 받을 수 있다. 그 연결은
  E6 에서 정한다.
- 앱 메뉴와 OS 대화상자의 자동 조작. [수동 점검표](../validation/desktop-manual-os-checklist.md)가 맡는다.
- 다른 skill 의 설치. 기준과 형식만 참고한다.

## 11. 미결정

1. **좁은 창.** 본 창에 최소 크기를 두는가 (예: 900×600), 좁은 폭의 배치를 고치는가, 둘 다 하는가 (P1, P2, P5).
2. **글 기준.** aria snapshot 을 저장소에 커밋해서 PR 의 diff 에 화면 구조의 변화가 보이게 하는가. 흔들리는 값이 있으면
   소음이 된다.
3. **3층을 돌리는 쪽.** Claude Code 세션, Codex 세션, 또는 둘 다. 둘 다이면 결과를 어떻게 합치는가.
4. **막는 규칙.** V5 에서 처음 막을 규칙의 목록.
5. **실제 흐름.** 실제 Gateway 와 턴이 있는 흐름을 판정하는가. 턴마다 사용자의 허락이 필요하다.

## 12. 확인하지 않은 것

- 시험 실행은 Mac 한 대, 흐름 하나, 녹화 둘이다. Linux 의 xvfb 와 Windows 에서는 돌리지 않았다.
- 15장 가운데 5장과 블루프린트 1장만 눈으로 보았다.
- P3 의 스크롤 막대는 OS 의 설정에 따라 보이지 않을 수 있다.
- 디버깅 포트 접속이 되지 않은 원인 (§2 의 5번).
- trace 가 Electron 에서 되는지. axe-core 가 renderer 에서 도는지.
- 조사한 도구와 skill 은 문서와 파일만 읽었다. 실행하지 않았다. 조사는 하위 에이전트가 했고, 주소를 하나씩 다시 열어
  보지는 않았다.
- 논문의 숫자는 초록과 본문을 도구로 읽은 값이다. 원문과 한 줄씩 맞춰 보지 않았다.
- 3층 판정의 정확도는 이 앱에서 재지 않았다. V3 에서 잰다.
- 60일의 커밋 수는 제목의 머리말만 센 값이다. 화면 결함의 수가 아니다.

## 13. 출처

도구:

- Playwright: <https://github.com/microsoft/playwright>, <https://playwright.dev/docs/api/class-electron>,
  <https://playwright.dev/docs/aria-snapshots>
- playwright-mcp: <https://github.com/microsoft/playwright-mcp> · playwright-cli: <https://github.com/microsoft/playwright-cli>
- chrome-devtools-mcp: <https://github.com/ChromeDevTools/chrome-devtools-mcp>
- agent-browser: <https://github.com/vercel-labs/agent-browser>
- Midscene.js: <https://github.com/web-infra-dev/midscene> · Stagehand: <https://github.com/browserbase/stagehand>
- axe-core: <https://github.com/dequelabs/axe-core-npm> (issue #1141)
- pixelmatch: <https://github.com/mapbox/pixelmatch> · odiff: <https://github.com/dmtrKovalenko/odiff> ·
  looks-same: <https://github.com/gemini-testing/looks-same> · reg-cli: <https://github.com/reg-viz/reg-cli>

skill 과 절차:

- <https://github.com/OneRedOak/claude-code-workflows> (design-review)
- <https://github.com/garrytan/gstack> (`qa`, `design-review`)
- <https://github.com/pbakaus/impeccable>
- <https://github.com/jezweb/claude-skills> (`ux-audit`)
- <https://github.com/openai/skills> (`playwright-interactive`)
- <https://github.com/arla6ka/design.how> (`ui-review`)
- <https://github.com/vercel-labs/agent-skills> (`web-design-guidelines`) · <https://github.com/anthropics/skills> (`webapp-testing`)
- <https://github.com/storybookjs/mcp>

연구와 지침:

- Duan 외, CHI 2024: <https://arxiv.org/abs/2403.13139> · UICrit, UIST 2024: <https://arxiv.org/abs/2407.08850>
- Guerino 외, 2025: <https://arxiv.org/abs/2506.16345> · WebDevJudge: <https://arxiv.org/abs/2510.18560>
- Macklon, Bezemer, 2025: <https://arxiv.org/abs/2501.09236> · ScreenProof: <https://arxiv.org/abs/2611.10234>
- WebGen-V: <https://arxiv.org/abs/2510.15306>
- Anthropic vision: <https://platform.claude.com/docs/en/build-with-claude/vision>
- Claude Code 모범 사례: <https://code.claude.com/docs/en/best-practices>
- OpenAI frontend 지침: <https://developers.openai.com/api/docs/guides/frontend-prompt>
