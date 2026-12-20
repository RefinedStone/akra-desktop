# 39. 외부 에이전트와 Desktop 연결

상태: **제안**. v1 범위를 확정했다. 제안 기준일 2026-12-10 (Asia/Seoul). 기준 커밋 `3eb19807f`.
[#3381](https://github.com/RefinedStone/akra-desktop/issues/3381) · [plan 36](36-akra-agent-interactive-desktop.md)

## 1. 사용 사례

외부 에이전트나 로컬 CLI는 사용자가 연결한 Desktop 창의 상태를 읽고, 허용된 패널이나 검토 위치를 연다.
스레드 전환과 설정 적용은 Desktop 창에 준비한다. CLI는 결과와 실패 이유를 타입 있는 값으로 받는다.

macOS 수동 시험에서는 외부 에이전트가 좌표 입력과 화면 캡처로 Desktop을 조작했다. 패널·스레드·검토 위치를
타입 있는 결과로 확인하면 이 단계의 좌표 의존을 줄일 수 있다. 파일 선택 창, 한국어 IME, OS 승인, 잠금과 절전은
수동 검증표에서 실제 OS 동작으로 인수한다.
[수동 검증표](../validation/desktop-manual-os-checklist.md) · [macOS 실측 #3378](https://github.com/RefinedStone/akra-desktop/pull/3378)

## 2. 호출과 적용 범위

| 요청 | v1 범위 | 호출 결과 |
| --- | --- | --- |
| 화면 상태 읽기 | 현재 화면 종류, 표시 중인 허용 패널, 준비된 동작의 상태 | `done`과 필드가 정해진 화면 상태 |
| 설정 읽기·변경 | 테마 `light`와 `dark`. 변경은 현재 값과 원하는 값을 Desktop에 표시 | 읽기는 `done`. 변경 준비는 `awaiting_user`. 사람이 적용하고 실제 상태에서 새 값을 읽음 |
| 패널 열기 | 요청이나 편집 손실 없이 열리는 현재 창의 검토 패널 | `done`과 열린 패널 ID. 편집이나 확인 창이 열려 있으면 `needs_user` |
| 스레드 열기 | 현재 로컬 프로필에서 사용자가 참조로 준 스레드. 창에 열기 항목을 준비 | `awaiting_user`. 사람이 열면 새 화면을 확인하고, 이전 연결은 종료 |
| 검토 패널 동작 | 현재 열린 검토의 변경 항목 선택·펼치기·줄 이동. 창에서 이미 읽은 같은 검토에 한함 | `done`과 현재 항목 ID·줄 번호. 검토 버전이 바뀌면 `stale` |

- v1은 기존 Desktop의 밝은 화면·어두운 화면 설정을 사용한다. 설정 적용은 사용자의 확인을 거쳐 기존 설정 동작으로 처리한다.
  이후 설정 항목을 추가할 때는 항목별 읽기 범위와 적용 효과를 검토한다. [현재 Desktop 테마 설정](../../desktop/src/renderer/session/uiStore.ts)
- 패널과 검토 대상은 Desktop이 타입과 ID를 발급한다. 호출은 현재 창에 발급된 대상 ID를 받는다. 검토 ID에는
  스냅샷 버전을 묶는다. 대상이 없거나 다시 읽어야 하는 경우 `needs_user` 또는 `stale`로 답한다.
- 승인·확인·권한 정책·자격 증명·Vault와 설정 파일 쓰기는 사용자 UI에 한정한다. 창 안의 조작이 Git, 모델 턴,
  브라우저 이동, 외부 연동 호출 또는 미저장 내용 삭제를 일으키면 사람에게 넘긴다.
- v1의 읽기 결과는 허용한 구조 필드만 보낸다. 대화 본문, 브라우저 URL·쿠키, 검토 파일 내용, 클립보드,
  로컬 경로, OS 창 상태는 결과 스키마에서 제외한다.

## 3. 기기 내 연결과 인증

1. Desktop은 외부 연결을 기본 끔으로 시작한다. 사용자가 대상 창에서 외부 연결을 열면 짧은 시간 동안 짝짓기를 받는다.
   첫 요청은 작업을 수행할 수 없다. Desktop이 생성한 일회용 확인 번호와 요청 권한을 CLI와 창에 보여 준다.
   사용자가 두 화면을 확인하고 Desktop에서 승인하면 같은 로컬 연결에 세션 권한을 부여한다.
2. CLI와 Desktop은 같은 기기의 비공개 IPC를 사용한다. Windows named pipe는 현재 Windows 사용자만 허용하고 원격
   클라이언트를 거절한다. macOS Unix socket은 사용자 전용 디렉터리에 두고 socket 소유자와 연결한 UID를 확인한다.
   OS 경계 확인은 전송 계층이 맡는다. 같은 UID 또는 SID만으로는 Desktop 작업 권한을 부여하지 않는다.
3. Desktop main은 연결을 프로필, 창 ID, renderer 세대, 표시 중인 로컬 작업공간과 허용된 메서드에 묶는다.
   활성 창을 따라 연결 대상을 옮기는 동작은 거절한다. 창이 닫히거나 reload, 프로필·작업공간·스레드 전환,
   화면 잠금 또는 명시적 취소가 발생하면 연결과 준비 항목을 회수한다. 끊긴 연결은 다시 짝짓기한다.
4. CLI는 연결을 유지하는 동안 타입 있는 요청과 응답을 입출력한다. 짝짓기 권한은 해당 연결에서만 쓰고 명령행 인자,
   출력, 환경 변수, 파일 및 감사 로그에 남기지 않는다. 확인 번호는 승인 또는 시간 초과 시 폐기한다.
5. 같은 창의 미완료 호출은 하나로 제한한다. 앱이 정한 프레임 크기와 기한을 넘기면 `too_large` 또는
   `timeout`을 반환한다. 사용자가 작업하는 중에는 `user_editing`으로 답한다. 권한과 대상은 비동기 처리 뒤에도 다시 확인한다.

실행 시 CLI는 `request_id`, `method`, 타입 있는 `params`를 보낸다. 응답은 같은 `request_id`,
`done | awaiting_user | needs_user | denied | stale | user_editing | busy | timeout | too_large`,
메서드별 `result`를 사용한다. 대기 중인 적용에는 준비 ID와 만료 시간을 알려 준다. 준비에는 현재 값과
사용자가 볼 값을 고정한다. 실제 적용 직전에 설정 버전 또는 대상 버전을 다시 대조한다. 달라졌으면 준비를 취소한다.
감사에는 외부 조작임을 나타내는 행위자 종류, 메서드, 시각, 처리 상태를 남긴다.

## 4. plan 36과의 관계

plan 36의 스레드별 `akra_desktop` 등록은 해당 스레드에 계속 묶인다. 외부 연결은 자체 권한을 쓴다.
Desktop main이 서로 다른 신원을 확인한 뒤 대상 창에 요청한다. 창 조회와 UI 동작에서 같은 앱 핸들러를 쓰고,
허용 목록과 민감 입력 검사를 적용한다. 기존 UI 도구의 스레드 토큰을 외부 CLI에 발급하지 않는다.
[plan 36의 권한·호출 규칙](36-akra-agent-interactive-desktop.md#5-설계) · [Desktop UI 응답의 창 검사](../../desktop/src/main/agentUiRelay.ts)

외부 조작이 커널 상태를 식별해야 하면 기존 읽기 경계를 사용한다. 창과 패널 상태는 Desktop이 소유한다.
스레드의 대화·설정 적용·Git 작업 등은 사람의 확인 뒤 제품이 이미 쓰는 경로를 따른다. 외부 세션의 결과는
원래 대화의 MCP 도구 호출로 기록하지 않는다. Tunnel과 원격 Gateway의 API 목록에 외부 세션 메서드를 추가하지 않는다.

## 5. 구현 조각과 인수 기준

2026-12-11에 로컬 짝짓기부터 검토 탐색까지 네 조각을 v1에 포함했다. 각 조각의 구현과 인수 결과는 아래 이슈에서 추적한다. 표의 순서로 진행한다.

| 순서와 이슈 | 전달 결과 | 짧은 인수 기준 |
| --- | --- | --- |
| 1. [로컬 세션과 권한 #3449](https://github.com/RefinedStone/akra-desktop/issues/3449) | Windows/macOS의 짝짓기, 타입이 있는 CLI 응답, 취소 | 승인 전 호출, 다른 사용자·창·프로필, 끊긴 세션과 늦은 응답이 거절된다. 번호나 권한이 로그에 남지 않는다 |
| 2. [화면 읽기와 패널 열기 #3450](https://github.com/RefinedStone/akra-desktop/issues/3450) | 현재 창의 허용된 화면 상태와 패널 조작 | 다른 창이나 숨긴 창이 대상이 되지 않는다. 파일 선택기·승인·민감 입력값은 스냅샷에 나오지 않는다 |
| 3. [테마와 스레드 열기 준비 #3451](https://github.com/RefinedStone/akra-desktop/issues/3451) | 테마 변경과 로컬 스레드 열기의 확인 UI | 사람이 누르기 전에는 값과 스레드가 그대로이다. 대상이나 버전이 바뀌면 예전 확인을 거절한다 |
| 4. [검토 위치와 화면 검증 #3452](https://github.com/RefinedStone/akra-desktop/issues/3452) | 기존 검토 안의 항목 선택·펼치기·줄 이동과 사용 가이드 | 다른 저장소나 다른 검토 버전의 참조를 거절한다. 읽기·열기에서 가짜 Gateway에 모델 턴, Git 쓰기, 외부 연동 요청이 도착한 횟수는 0이다 |

검증은 임시 프로필, 가짜 Gateway, 기존 Desktop 화면 시험으로 한다. Windows와 macOS의 실제 로컬 연결을
각각 확인한다. 이 결과는 #2846의 앱 단계에만 연결하고, 실제 OS 입력과 OS 확인 창은 원래 검증표에서 추적한다.
[Desktop 외부 CLI 사용](../reference/desktop-external-cli.md)

## 6. 로컬 세션 인수 기록

2026-12-11에 dev `765625ac5e9d1bc7dae67918ab6044592f841442`의 로컬 세션 경계를 확인했다.
첫 Windows 시험에서 사용한 `c42e52fea869541bf03d2fec6540194695fce6ee`와 이 커밋의 IPC 소스는 같다.

| 조건 | 결과와 근거 |
| --- | --- |
| Windows 수송 계층 | 실제 별도 Windows 계정 토큰은 이름 있는 파이프에 연결할 때 오류 5를 받았다. 소유 계정으로 연결했을 때 양쪽이 소유자를 확인했다. 로컬 사용자의 SMB 루프백 경로도 거절됐다. [별도 계정 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48612827686/job/149389535041) · [원격 경로 시험](https://github.com/RefinedStone/akra-desktop/pull/3454#issuecomment-7592723028) |
| macOS 수송 계층 | 제품의 사용자 전용 디렉터리 0700과 소켓 0600을 확인했다. 별도 UID는 제품 소켓에 연결하지 못했다. 독립 시험 소켓에서는 실제 다른 피어 UID를 제품의 소유권 검사에 전달했고 거절을 확인했다. [macOS 시험 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48614172651/job/149394335041) |
| 승인과 창 범위 | 브리지는 사용자가 메뉴를 열 때 시작했다. 승인 전 요청 및 승인 뒤 짝짓기 재호출을 거절했다. 창·프로필·작업공간을 지정하는 임의 필드를 거절했고, 두 번째 창을 열어도 승인한 첫 창을 대상으로 유지했다. [Windows 범위 확인](https://github.com/RefinedStone/akra-desktop/issues/3449#issuecomment-7596204808) |
| 연결 회수와 요청 제한 | 창 닫기, 다시 불러오기, 스레드 전환과 사용자 해제에서 연결이 종료됐다. Windows는 실제 화면 잠금을 감지한 뒤 연결과 대기 중인 테마 변경을 회수했다. Windows 시험에서 큰 프레임에 `too_large`, 응답 기한 초과에 `timeout`, 적용 준비 중에 `busy`를 반환했다. [Windows 잠금 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48614519553/job/149395590924) · [제한 및 늦은 확인 검증](https://github.com/RefinedStone/akra-desktop/issues/3449#issuecomment-7596204808) |
| CLI 번호 및 로컬 기록 | Windows 실제 터미널에서 Desktop의 확인 번호와 CLI 번호를 대조했다. 승인 뒤 JSON 결과가 요청 ID를 반환했다. 임시 프로필과 앱 감사 항목 및 브리지 실행 환경에 번호가 남지 않았다. [Windows 실제 CLI](https://github.com/RefinedStone/akra-desktop/pull/3454#issuecomment-7592871804) · [기록 확인](https://github.com/RefinedStone/akra-desktop/issues/3449#issuecomment-7596204808) |
| macOS 터미널과 화면 잠금 | macOS 15.8.2 (24H232, arm64)에서 Desktop 번호와 터미널 번호가 일치했다. 승인 뒤 실제 Unix 소켓에서 요청 ID와 상태를 담은 JSON을 받았다. JSON에 번호가 없었다. 실제 OS 잠금으로 CLI가 종료됐고, 대기하던 테마 변경은 늦은 확인 뒤에도 적용되지 않았다. [macOS 실행 2차 시도](https://github.com/RefinedStone/akra-desktop/actions/runs/48624401700/attempts/2) |

macOS 터미널 시험은 소스 `6c5aa47811648fefc9148cba8e69f7c3b91e08ca`의 Electron 앱과 원본 브리지·Unix 소켓 코드를 넣은
시험 실행기를 연결했다. 승인 응답은 하네스에서 전달했고 화면 잠금은 운영체제가 발생시켰다.
두 OS가 공유하는 CLI는 번호를 소켓에서 받은 뒤 터미널에 표시한다. 공통 Desktop 코드는 연결 권한을 메모리에 유지하고,
감사에 행위자 종류·메서드·상태·시각을 남긴다. 임시 프로필 파일과 실제 브리지 실행 환경은 Windows에서 대조했다.
[CLI 짝짓기 코드](../../src/adapter/inbound/desktop_agent_bridge.rs) · [Desktop 연결과 감사 코드](../../desktop/src/main/desktopAgentPairing.ts)

시험에서는 임시 프로필과 시험용 Gateway를 사용했다. OS 잠금을 확인하는 Windows 러너에는 실제 서비스 계정을 연결하지 않았다.
Tunnel 연결을 실제 잠금 해제와 절전 뒤에 복구하는 인수는 [#3196](https://github.com/RefinedStone/akra-desktop/issues/3196)에서 추적한다.
