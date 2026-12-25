# R10. 블루프린트 화면으로 옮기기

상태: 진행 중 · 기준일: 2026-11-12 · 선행: P3, R1~R4 · 규모: 약 1~2주

## 목표

실제 앱(`desktop/src/renderer/`)을 UX 블루프린트(`desktop/src/renderer/blueprint/`)의 화면으로 옮긴다.
지금 데이터가 있는 기능만 옮긴다. 데이터나 서버 기능이 없는 것은 만들지 않고, 화면에도 넣지 않는다.

## 규칙

- 동작은 바꾸지 않는다. `DesktopSession`, `desktopStore`, `transcript`, main, preload 의 계약은 그대로 둔다.
  화면에 필요한 값만 더한다. 예외: 변경 패널의 파일별 동작은 사용자 결정으로 main 과 preload 에 git 쓰기 함수를 더했다
  (2026-11-12 기록).
- 블루프린트는 계속 mock 으로 둔다 (`session/`, `rpc/`, `window.akra` 를 읽지 않는다). 두 화면이 함께 쓰는
  것(CSS, 아이콘)은 `design/` 으로 옮긴다.
- 동작하지 않는 버튼은 넣지 않는다. 블루프린트의 `notConnected` 버튼은 실제 앱에 옮기지 않는다.
- `data-testid` 는 유지한다. 자리가 바뀐 것만 e2e 를 고친다.
- 턴을 만드는 요청은 사용자가 보낸 메시지에서만 나간다 (D-13). 시험은 가짜 Gateway 를 쓴다.
- S1~S5 는 PR 하나이다. 조각을 따로 넣으면 옛 모양과 새 모양의 CSS 가 섞인 화면이 중간에 생긴다. S6 의 항목은
  각각 PR 하나이다. PR 마다 `npm run check`, `npx vitest run`, `npm run e2e` 를 통과한다.

## 기능 대응표

| 블루프린트 | 실제 데이터 | 조각 |
| --- | --- | --- |
| 전체 틀 (사이드바, 위 막대, 본문, 오른쪽 패널) | 현재 `App.tsx` 의 구성요소 | S1 |
| 오른쪽 패널 탭: 변경, Akra, 브라우저, 업무, 문서 | `WorkingTreePanel`, `KernelPanel`, `BrowserPanel`, GitHub·Jira·Notion 패널, `DocumentsPanel` | S1 |
| 패널 너비 조절, 사이드바 접기, 밝은/어두운 화면, 단축키 목록, 알림 | 화면 상태만 필요 | S1 |
| 터미널 영역 (위 막대 버튼, `Ctrl/⌘+J`) | `TerminalDock` | S1 |
| 사이드바 상태 표시: 진행 중, 승인 대기 | `activeThreadIds`, `pendingApprovals` | S2 |
| 사이드바 상태 표시: 실패 | `Thread.status` 의 `systemError` | S2 |
| 사이드바 상태 표시: 읽지 않음 | 이 창이 본 진행 → 끝 변화 (창 메모리) | S2 |
| 스레드 줄의 브랜치, 지난 시간 | `Thread.gitInfo.branch`, `updatedAt` | S2 |
| 연결 상태와 codex 버전 | `connection`, `gateway` | S2 |
| 위 막대: 폴더 › 제목, 브랜치, 변경 줄 수 | 사이드바 목록, `gitStatus` | S2 |
| 대화: 사용자 메시지, 도구 호출 묶음, 생각, 변경 카드 | `ThreadItem`, `turnDiffFiles` | S3 |
| 대화: 계획 체크 목록 | `turn/plan/updated` | S3 |
| 대화: 진행 표시와 지난 시간, 턴 요약(걸린 시간), 복사, 맨 아래로 | `Turn.startedAt`, `Turn.durationMs` | S3 |
| 입력창: 모양, 높이 자동, 보내기/중단 버튼 | 현재 `Composer` | S4 |
| 입력창 위 승인 카드, `Ctrl/⌘+Enter` 허용, `Ctrl/⌘+Backspace` 거부 | 현재 `ApprovalPrompt` | S4 |
| 입력창 위 계획 진행 줄 | `turn/plan/updated` | S4 |
| 컨텍스트 사용량 표시 | `thread/tokenUsage/updated` | S4 |
| 새 스레드 화면 (폴더 선택, 첫 메시지, 최근 스레드) | `thread/start` 다음 `turn/start` | S5 |
| 현황판 | S2 의 상태 | S5 |
| 검색과 명령 (`Ctrl/⌘+K`) | 사이드바 목록, 화면 동작 | S5 |
| 대기 메시지, "지금 지시" | 창 메모리의 대기 목록, `turn/steer` | S6 |
| 모델, 추론 수준, 권한 선택 | `model/list`, `turn/start` 의 `model`·`effort`·`approvalPolicy` | S6 |
| `@` 파일 언급 | `fuzzyFileSearch` | S6 |
| 변경 줄에 메모, 다음 메시지에 첨부 | 화면 상태만 필요 | S6 |

## 옮기지 않는 것 (데이터나 서버 기능이 없음)

| 블루프린트 | 없는 것 |
| --- | --- |
| 고정, 완료로 정리, 미루기 | 스레드별 저장 값. Gateway 장부가 필요하다 |
| Worktree 에서 실행 선택 | 스레드용 worktree 를 만드는 서비스 |
| 홈의 제안, 커널 제안의 수락/무시 | 관찰-제안 (plan 20) |
| 스레드별 PR 배지, PR 만들기, 커밋 | 스레드와 PR 의 연결, 커밋과 push 를 하는 서비스 (2026-11-12 와 2026-12-26 에 옮겼다) |
| 변경 범위 (마지막 턴, 스테이지 전, 브랜치 전체) | 만들지 않는다 (2026-11-12 결정). 파일 목록과 파일별 동작으로 대신한다 |
| 여기로 되돌리기 | 되돌리기 요청의 검증 |
| `/` 명령, 파일 첨부 | 명령 목록, 첨부 경로 |
| 브라우저 요소 선택 | R9 |
| 주의 묶음과 이유, 현황판에서 답하기, 전달 띠, "봄" 표시, "새 내용" 구분선, 정리 제안 (2026-11-26 추가) | [plan 33](../../33-akra-desktop-user-flows.md) §8 의 조각이 옮긴다 |

이 항목은 각 기능의 계획이 승인된 뒤에 따로 옮긴다.

## 조각

### S1. 전체 틀

- `blueprint/blueprint.css` 와 `blueprint/icons.tsx` 를 `design/` 으로 옮긴다. 블루프린트와 실제 앱이 함께 읽는다.
- `styles.css` 에서 블루프린트와 이름이 겹치는 규칙을 지운다. 아직 옮기지 않은 구성요소의 규칙은 둔다.
- 화면 상태 저장소 `session/uiStore.ts` 를 만든다: 보기, 사이드바, 패널, 터미널, 팔레트, 단축키 목록, 화면 색, 알림.
- `App.tsx` 를 블루프린트의 틀로 바꾼다. `GatewayBar` 는 위 막대가 된다. 버전 경고와 세션 오류는 위 막대 아래 줄에 둔다.
- 오른쪽 패널은 탭 다섯 개이다. `업무` 탭은 GitHub, Jira, Notion 을 구분 버튼으로 바꾼다. `변경` 탭은
  `WorkingTreePanel` 의 내용을 항상 펼쳐서 보여 준다.
- `TerminalDock` 은 열림 상태를 저장소에서 받는다. `Ctrl+\`` 는 유지하고 `Ctrl/⌘+J` 를 더한다.
- e2e: 패널 여는 단계가 바뀐 시험만 고친다 (Notion, GitHub, Jira 는 `업무` 탭을 먼저 연다).

### S2. 사이드바와 위 막대

- `WorkspaceThread` 에 `branch`, `failed` 를 더한다. 저장소에 `unreadThreadIds` 를 더한다.
- 순수 함수 `threadMark(thread, source)` 를 만들고 단위 시험을 둔다 (`sidebar/threadStatus.ts`). 우선순위는
  승인 대기 › 진행 중 › 실패 › 읽지 않음 › 없음이다.
- 읽지 않음: 대화가 화면에 없는 스레드가 진행에서 끝으로 바뀌면 표시한다 (다른 스레드를 보거나, 새 스레드 화면이나 현황판을 보는 동안).
  그 대화를 보면 지운다. 창을 닫으면 없어진다.
- 사이드바 아래에 연결 상태, codex 버전, 단축키 버튼, 화면 색 버튼을 둔다.
- 위 막대에 폴더 › 제목, 브랜치, 변경 줄 수를 둔다. 변경 줄 수는 턴이 끝날 때와 스레드를 열 때 `gitStatus` 로 읽는다.

### S3. 대화

- 순수 함수 `turnBlocks(items)` 를 만든다: 사용자 메시지, 생각, 작업 묶음(명령·파일 변경·도구 호출이 이어진 것),
  답, 그 밖의 아이템. 단위 시험을 둔다.
- `transcript` 가 `turn/plan/updated` 를 턴의 `plan` 에 넣는다. 계획 카드는 이 값을 그린다.
- 진행 표시는 `Turn.startedAt` 부터 센다. 끝난 턴은 `durationMs` 를 보여 준다. 토큰 수는 턴별 값이 없으므로 넣지 않는다.
- 가상 스크롤, "이전 턴 더 보기", 맨 아래 따라가기는 유지한다. "맨 아래로" 버튼을 더한다.
- 주의: `fix/review-followups-desktop-2` 가 `ConversationView.tsx`, `desktopSession.ts` 를 고친다. 그 PR 이 먼저 들어가면 rebase 한다.

### S4. 입력창

- 승인 카드, 계획 진행 줄, 입력창을 한 영역으로 묶는다. 승인의 세 가지 답과 파일 변경 diff 는 유지한다.
- `transcript` 가 `thread/tokenUsage/updated` 를 받는다. 컨텍스트 사용량은 `last.totalTokens / modelContextWindow` 이다.
  창 크기 값이 없으면 표시하지 않는다.

### S5. 새 스레드 화면, 현황판, 검색과 명령

- 새 스레드 화면에서 보내면 `thread/start` 다음에 `turn/start` 를 보낸다. 사이드바의 `+` 는 그 폴더를 고른 새 스레드 화면을 연다.
  빈 스레드는 만들지 않는다.
- 업무 패널의 "넘기기"는 새 스레드 화면의 입력창을 채운다. 지금의 `composerDraft` 를 대신한다.
- 현황판은 S2 의 상태로 스레드를 네 열에 놓는다.

### S6. 창 안에서 새로 만드는 동작

각 항목은 따로 PR 이다. 시작 전에 동작을 이 문서에 적는다.

- 대기 메시지: 턴이 진행 중이면 대기 목록에 넣고, 턴이 끝나면 차례로 보낸다. "지금 지시"는 `turn/steer` 이다.
  대기 목록은 창 메모리에 둔다 (창을 닫으면 없어진다). 커널이 대기 목록을 갖게 되면 그쪽으로 옮긴다.
- 모델, 추론 수준, 권한 선택: `model/list` 로 읽고 다음 `turn/start` 에 넣는다.
- `@` 파일 언급: `fuzzyFileSearch`.
- 변경 줄 메모: 다음 메시지 끝에 `경로:줄 메모` 로 붙인다.

## 검증

- 조각마다: `cd desktop && npm run check && npx vitest run && npm run e2e`, `git diff --check`.
- 화면 확인은 숨김 창(`AKRA_DESKTOP_HIDDEN=1`)의 스크린샷으로 한다. 사용자 화면에 창을 띄우지 않는다.

## 진행 기록

### 2026-11-12: 계획

- 블루프린트 화면과 실제 앱을 비교해서 위 대응표를 만들었다.

### 2026-11-12: S1~S5

- 공용 파일: `design/app.css`(이전 `blueprint/blueprint.css`), `design/icons.tsx`, `design/Picker.tsx`. `styles.css` 에는
  블루프린트에 없는 부분(파일 변경 목록, 터미널, 패널 내용)만 남겼다.
- 화면 상태는 `session/uiStore.ts` 에 있다. 처음 화면은 새 스레드 화면이다.
- 사이드바: 상태 계산은 `sidebar/threadStatus.ts` 이다. `desktopStore` 에 `unreadThreadIds` 와 스레드의 `branch`, `failed` 를 더했다.
- 대화: 묶기는 `conversation/turnBlocks.ts` 이다. 명령의 `commandActions` 가 읽기나 검색 하나이면 그 종류로 보여 준다.
  `transcript` 는 `turn/plan/updated`, `thread/tokenUsage/updated`, 턴의 `startedAt`·`durationMs` 를 받는다.
- 입력창: 승인 카드와 계획 진행 줄이 입력창 위에 붙는다. `Ctrl/⌘+Backspace` 거부는 입력창에 글이 있으면 동작하지 않는다
  (낱말 지우기와 겹친다).
- 새 스레드: 보낼 때 `thread/start` 다음 `turn/start` 를 보낸다. 업무 패널의 넘기기는 새 스레드 화면의 입력창을 채운다.
  스레드별 초안 값(`composerDraft`)은 지웠다.
- 변경 패널: 작업 트리 목록을 스레드를 열 때와 턴이 끝날 때 읽는다 (이전: 영역을 펼쳤을 때만). 위 막대의 줄 수에 쓴다.
- 단축키: `Ctrl/⌘+N` 은 새 스레드이다. 새 창은 `Ctrl/⌘+Shift+N` 으로 옮겼다. 터미널 안의 `Ctrl` 조합은 셸에 준다 (`Ctrl+\`` 제외).
- 목록 응답에 `status` 가 없는 스레드도 읽는다 (시험 녹화가 그렇다. 이전에는 세션 오류가 보였다).
- e2e 변경: Notion 은 `work-toggle` 다음 `notion-toggle`, 보내기 버튼은 `title`, 명령 카드는 접힌 작업 묶음(`item-activity`)으로 확인한다.
- 검증 (Windows): `npm run check`, `npx vitest run` (134 중 3 건너뜀), `npm run e2e` (PASS 40, 터미널 시험은 Windows 에서 건너뜀).
  숨김 창 스크린샷으로 새 스레드 화면, 승인 카드, 업무 패널, 검색과 명령, 어두운 화면을 확인했다.

### 2026-11-12: 리뷰 반영

리뷰 3개(정확성, 표준, 명세)의 결과를 반영했다.

- 승인 단축키: 누르고 있는 반복과, 터미널 · 오른쪽 패널 · 검색과 명령에서 누른 키는 받지 않는다.
- 이미 열린 스레드를 다시 고르면 기록을 다시 읽지 않는다. 다시 읽으면 실시간으로만 오는 턴 diff, 계획, 사용량을 잃었다.
- 읽지 않음: 새 스레드 화면이나 현황판을 보는 동안 끝난 열린 스레드도 표시한다 (`threadVisible`).
- 입력창 초안은 `uiStore.drafts` 에 둔다. 보기를 바꿔도 남는다. 첫 메시지가 실패하면 글을 새 스레드의 입력창에 되돌린다.
  이때 빈 스레드는 남는다 (`thread/start` 는 되돌릴 수 없다).
- 실패 표시는 `thread/status/changed` 로도 바뀐다.
- 전역 단축키는 글쇠 자리(`event.code`)로 찾는다. 한글 입력 상태에서도 동작한다.
- 대화의 덩어리는 원본 아이템이 같으면 다시 그리지 않는다.
- 오른쪽 패널의 크기 조절은 pointer capture 를 쓴다.
- 반려: 터미널 높이와 diff 줄의 `styles.css` 덮어쓰기 (블루프린트의 mock 값과 실제 값이 다르다), 새 창 단축키 이동과 `status` 없는
  스레드 허용 (위 기록대로 필요했다), 파일 나누기와 이름 바꾸기 (블루프린트의 파일 구성을 따른다), 홈에서 보낸 글이 다른 스레드로
  가는 경합 (`startThread` 가 새 스레드를 연 바로 다음에 보내므로 생기지 않는다).

### 2026-11-12: 변경 패널의 파일별 동작

결정 (사용자): 변경 범위 버튼은 만들지 않는다. 파일 목록에서 스테이지, 스테이지 취소, 변경 버리기, 편집기로 열기를 한다.
지금은 파일 단위이다. hunk 단위와 앱 안 편집(P-12)은 다음 단계이다.

- main: `gitStatus.ts` 의 `runGitFileAction` 이 git 을 실행한다. 경로는 저장소 안으로 확인한다 (`resolveInside`).
  - 스테이지: `git add -A`. 스테이지 취소: `git restore --staged`.
  - 변경 버리기: 새 파일은 `git clean -fd`, 더한 파일은 `git rm -f`, 이름을 바꾼 파일은 새 경로를 지우고 이전 경로를 되살린다.
    나머지는 `git restore --staged --worktree --source=HEAD` 이다.
  - 변경 버리기 전에 main 이 확인 창을 띄운다. renderer 는 확인을 건너뛸 수 없다.
  - `filter` 속성이 있는 파일(LFS)의 스테이지와 버리기는 거절한다. 이 모듈은 git 이 필터 프로그램을 띄우지 않게 하므로,
    그대로 하면 포인터 대신 원본이 스테이지된다.
- 편집기로 열기: `vscode://file/…` 주소로 연다. 실패하면 파일이 있는 폴더를 연다. `shell.openPath` 는 쓰지 않는다
  (Windows 에서 `.js`, `.bat` 파일을 실행한다).
- 시험: `test/gitStatus.test.ts` 가 실제 저장소에서 네 동작, 거절하는 경우(필터, 저장소 밖 경로, 모르는 동작)를 확인한다.
- 확인하지 않은 것: 버튼이 있는 화면의 모양 (시험 녹화의 폴더가 git 저장소가 아니다), 충돌 상태(`UU`) 파일의 버리기,
  VS Code 가 없는 PC 에서의 동작.

### 2026-11-12: 파일별 동작의 리뷰 반영

리뷰 3개(정확성과 보안, 표준, 명세)의 결과를 반영했다. 데이터 손실 4건과 신뢰 경계 1건을 재현했다.

- main 은 화면이 보낸 상태를 쓰지 않는다. 화면은 경로만 보낸다. main 이 `git status` 를 다시 읽고 그 상태로 명령을 고른다
  (`planGitFileAction`). 이전에는 화면이 보낸 `status` 와 `originalPath` 로 골랐다. 오래된 목록이나 꾸민 값으로 다른 파일을
  되돌리거나 지울 수 있었다.
- 확인 창은 확인을 통과한 뒤에 뜬다. 창에 되살리는 이전 경로도 보여 준다.
- 거절하는 경우: 목록에 없는 파일, 충돌 상태(`UU`, `AA` 등)의 모든 동작, 폴더 버리기, 이전 경로에 다른 파일이 있는
  이름 바꾸기 버리기, 파일이 200개보다 많은 폴더의 스테이지.
- 폴더를 스테이지할 때 안의 파일마다 `filter` 속성을 본다. 이름을 바꾼 파일은 이전 경로도 본다.
- 첫 커밋 전의 스테이지 취소는 `git rm --cached` 로 한다.
- 편집기 열기: 드라이브 문자를 인코딩하지 않는다. `vscode://` 처리기가 없으면 바로 폴더를 연다.
- 동작 하나가 끝날 때까지 패널의 모든 동작 버튼을 막는다.
- 상태 두 글자의 해석은 `shared/gitChange.ts` 한 곳에 있다. 블루프린트에서 변경 범위 버튼을 지웠다.
- 반려: 화면 시험 추가 (시험 녹화의 폴더가 git 저장소가 아니다. 녹화를 새로 만들 때 더한다), 이름 바꾸기와 파일 나누기,
  git 쓰기를 커널로 옮기기 (커널에 작업 폴더 git 서비스가 생기면 옮긴다).

### 2026-11-12: 커밋 목록과 PR 상태 (읽기)

에이전트가 커밋까지 하면 작업 트리 목록이 비어 보인다. `변경` 패널의 작업 트리 목록 아래에 브랜치의 커밋과 PR 을 보여 준다.
이 단계는 읽기만 한다. push 와 PR 만들기 버튼은 다음 단계이다.

- main: `gitBranch.ts` 의 `readBranchSummary`, `readCommitDiff`.
  - 기준 브랜치는 처음 찾은 것이다: PR 의 대상 브랜치(`origin/<대상>`), 이 브랜치를 만든 원격 브랜치(upstream 이 다른
    브랜치일 때), `origin/HEAD`, `origin/main`, `origin/master`. 하나도 없으면 커밋 목록을 비우고 "기준 브랜치를 찾지
    못했습니다" 를 보여 준다.
  - 이 브랜치의 원격 브랜치는 `origin/<브랜치 이름>` 이다. upstream 은 쓰지 않는다. `git worktree add -b x <path> origin/main`
    으로 만든 브랜치의 upstream 은 `origin/main` 이다.
  - 커밋: `git log <기준>..HEAD`, 최근 100개까지. push 여부는 `git rev-list <원격 브랜치>..HEAD` 로 본다. 원격 브랜치가 없으면
    모두 push 전이다. 머지한 뒤 지운 브랜치와 브랜치 없이 보는 커밋은 표시하지 않는다.
  - PR: `gh pr list --repo <owner/name> --head=<브랜치> --state all`. gh 는 저장소 밖에서 실행한다. 저장소는 `origin` 주소에서
    읽는다. GitHub 가 아니면 PR 을 찾지 않는다. fork 에서 같은 이름으로 올린 PR 은 뺀다. gh 가 실패하면 이유를 보여 주고
    커밋 목록은 그대로 보여 준다. 성공한 결과는 60초 저장한다. 턴이 끝날 때와 새로 고침은 다시 묻는다.
  - CI 상태는 `statusCheckRollup` 을 통과, 실패, 진행 중 하나로 줄인다.
- 화면: `conversation/BranchCommits.tsx`. 커밋을 펼치면 그 커밋의 변경을 읽는다. 위 막대에 `PR #번호` 를 보여 준다.
  PR 줄의 "GitHub 에서 열기" 는 기본 브라우저로 연다.
- 읽는 때: 작업 트리 목록과 같다 (스레드를 열 때, 턴이 끝날 때, 새로 고침, 파일 동작 뒤).
- 시험: `test/gitBranch.test.ts` 가 실제 저장소와 가짜 gh 로 확인한다.
- 리뷰 반영 (머지 전, 리뷰 3개): 위의 원격 브랜치와 기준 브랜치 규칙, PR 저장, fork PR 제외, `git log -z` 읽기 (제목의 제어
    문자로 커밋이 빠지지 않게), ref 앞의 `--end-of-options`. 반려: PR 타입 두 개 합치기, 오류 문구 함수 모으기.
- 알려진 한계: push 는 했고 PR 은 없는 브랜치는 `origin/HEAD` 와 비교한다. 이 저장소는 `origin/HEAD` 가 `main` 이고 작업은
  `prerelease` 에서 갈라지므로, 그때는 커밋이 100개 넘게 나온다. PR 을 만들면 맞는 기준이 된다.
- 확인하지 않은 것: 실제 gh 호출과 화면 모양. fork 에서 이 저장소로 올린 내 PR 은 찾지 못한다.

### 2026-11-12: push 와 PR 만들기 버튼

`변경` 패널의 커밋 목록 위에 push 버튼과 PR 만들기 양식을 둔다. 둘 다 저장소 밖에 쓰는 동작이다.

- main: `gitPublish.ts`. 확인(`planPush`, `planPullRequest`)과 실행(`executePush`, `executePullRequest`)을 나눈다. IPC 처리기가
  그 사이에 확인 창을 띄운다. renderer 는 확인을 건너뛸 수 없다.
  - push: `git push --set-upstream origin refs/heads/<브랜치>:refs/heads/<브랜치>`. 같은 이름의 원격 브랜치로만 간다
    (upstream 이 기준 브랜치여도 그렇다). 강제 push 는 하지 않는다. 원격이 앞서 있으면 git 이 거절한다. 제한 시간은 120초이다.
    암호를 묻는 창을 띄우지 않는다 (`GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`). 확인 창에 브랜치와 원격 주소를 보여 준다.
  - PR 만들기: `gh pr create --repo … --head=… --base=… --title=… --body=… [--draft]`. gh 는 저장소 밖에서 실행한다.
    GitHub 저장소이고, 브랜치가 `origin` 에 있고, push 하지 않은 커밋이 없을 때만 한다. 확인 창에 저장소, 브랜치, 대상 브랜치,
    제목, gh 계정(`gh api user`)을 보여 준다.
- 화면: push 버튼은 push 전인 커밋이 있을 때 보인다. PR 만들기는 모두 push 했고 열린 PR 이 없을 때 보인다
  (`conversation/branchPublish.ts`). 양식의 처음 값은 첫 커밋 제목, 커밋 제목 목록, 기준 브랜치이다. 사용자가 고친다.
  제목과 본문을 에이전트가 쓰게 하지 않는다 (턴을 만드는 요청이다).
- 주의: push 는 git 의 자격 증명을, PR 만들기는 gh 의 계정을 쓴다. 저장소별 계정 규칙이 있는 곳에서는 두 계정이 다를 수 있다.
  확인 창이 gh 계정을 보여 준다. git 쪽 계정은 보여 주지 못한다.
- 시험: `test/gitPublish.test.ts` 가 로컬 bare 원격과 가짜 gh 로 확인한다.
- 리뷰 보완: 확인 창은 fetch 주소가 아니라 실제 push 주소를 보여 준다. push 주소가 여러 개이면 거절한다.
  확인 중 브랜치, 커밋, push 주소가 바뀌면 다시 확인하도록 거절한다.
- 화면 시험: `npm run e2e:publish` 는 실제 Electron 에서 push 뒤 목록 갱신, PR 양식의 초깃값과 초안 제출,
  생성된 PR 표시를 확인한다. 원격 쓰기는 가짜 IPC 응답으로 막는다. Windows 에서 양식 화면도 캡처해 확인했다.
- 확인하지 않은 것: 실제 원격으로의 push, 실제 `gh pr create`, 네이티브 확인 창.

### 2026-12-26: 커밋 칸

스테이지, push, PR 만들기는 앱에서 하고 커밋만 터미널에서 했다. 전달 단계의 "커밋" 이 터미널을 여는 단추였다.

- 시안: A 파일 목록과 push 사이에 메시지 칸과 단추 (고른 안), B "커밋…" 단추가 여는 양식, C 파일을 고르는 별도 창.
  A 는 한 번 덜 누르고, 검토한 목록을 보면서 쓴다. 무엇을 커밋하는지는 단추의 글이 말한다 ("스테이지한 3개 커밋").
- main: `gitCommit.ts`. 목록을 읽을 때의 브랜치, HEAD, 스테이지한 내용의 지문이 지금과 다르면 거절한다. 에이전트가 같은 폴더에서 일할 수 있다.
  확인 창은 없다. 이 PC 의 저장소만 바꾸고, 메시지를 쓰고 누르는 것이 확인이다. push 는 지금처럼 확인 창을 거친다.
- hook 은 실행한다. 거절하면 그 출력을 칸 아래에 보이고 메시지를 남긴다. 커밋은 읽기와 달리 사용자의 git 설정을 그대로 쓴다.
  필터를 끄는 설정은 hook 안의 git 도 물려받아서, hook 이 LFS 파일의 원본을 스테이지한다.
- "모두 스테이지" 는 파일이 200개보다 많은 새 폴더와 다른 저장소를 뺀다. 필터(LFS)가 있는 파일이 있으면 거절한다. 같은 단추로 취소한다.
- 메시지를 에이전트가 쓰게 하지 않는다 (턴을 만드는 요청이다). amend 와 되돌리기는 넣지 않는다.
- 실측 (Windows, Electron 45.6.0): hook 이 부른 콘솔 프로그램은 숨은 콘솔을 물려받는다. 창이 뜨지 않는다.

### hunk 단위 스테이지와 버리기

- 화면은 기존 변경 패널을 유지한다. 파일을 펼치면 스테이지 전 변경을 덩어리별로 보여 준다.
  각 덩어리에는 "이 부분 스테이지", "이 부분 버리기" 버튼이 있다. 전체 파일 동작도 그대로 쓴다.
- 표시 순서: 파일 경로, 스테이지 전 변경, 해당 부분의 동작이다. 스테이지된 내용을 포함한 기존 diff 는
  "전체 변경 (스테이지 포함)"에서 따로 펼친다. 새 편집기, 줄 선택, 부분 스테이지 취소는 넣지 않는다.
- Layout: 기존 오른쪽 변경 패널의 스크롤을 유지한다. 각 hunk 는 동작 줄과 diff 줄로 이어지며 별도 카드나
  새 스크롤 영역을 만들지 않는다. 기존 버튼과 diff 스타일을 쓴다.
- renderer 는 patch 를 만들거나 보내지 않는다. main 이 실제 git diff 를 읽고 만든 식별자만 보낸다.
  main 은 실행 전에 다시 읽어서 오래된 선택을 거절한다. 버리기는 main 의 확인 창을 거친다.
- stage 는 index 에 선택한 patch 만 적용한다. discard 는 작업 파일의 선택한 변경만 되돌린다.
  이미 스테이지한 변경과 다른 hunk 는 유지한다.
- 추적하지 않는 파일, 충돌, 바이너리, 이름 변경, 필터(LFS), 심볼릭 링크, submodule, 모드 변경과
  1 MB를 넘는 파일이나 잘린 diff 는 부분 동작을 거절하고 이유를 표시한다. 기존 파일 전체 동작의 허용 범위는 바꾸지 않는다.
- 부분 버리기는 실제 파일의 LF 또는 CRLF를 유지한다. 줄바꿈이 섞였거나 명시적인 `eol` 속성과 다르면
  다른 줄까지 바꾸지 않도록 버리기를 거절한다. 줄바꿈만 달라진 오래된 선택도 거절한다.
- Codex 리뷰 반영 (2026-11-13, #2254 와 #2255 의 미해결 댓글):
  - UTF-8 이 아닌 내용이 있는 파일은 부분 동작을 거절한다. 이전에는 diff 를 UTF-8 문자열로 바꿨다가 적용해서
    Latin-1 같은 파일의 바이트가 깨졌다 (`caf\xe9` 가 `caf\xef\xbf\xbd` 가 됨).
  - PR 본문은 `gh pr create --body-file -` 의 표준 입력으로 준다. 이전에는 명령행 인자였고, Windows 의 명령행 한도
    (32,767자)를 넘는 본문은 gh 실행이 실패했다.
- 화면 검증: `npm run e2e:hunks`. 실제 임시 git 저장소와 Electron IPC 를 사용한다.
  기존 staged 변경 유지, hunk 하나만 stage, discard 취소, 확인 후 discard 를 확인한다.

남은 것과 알려진 한계:

- macOS 실기 확인, 터미널 e2e (`AKRA_E2E_TERMINAL=1`), 실제 턴에서의 계획 카드와 컨텍스트 표시 확인.
- 브라우저 패널이 열려 있으면 검색과 명령, 단축키 목록이 페이지 뒤에 가려진다 (페이지는 main 의 WebContentsView 이다).
- 현황판은 열마다 최근 30개까지, 검색과 명령은 50개까지 그린다.
- S6 은 시작하지 않았다.
