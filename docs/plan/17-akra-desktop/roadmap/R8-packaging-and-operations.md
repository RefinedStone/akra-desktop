# R8. 배포와 운영

상태: 계획 · 기준일: 2026-11-05 · 선행: P3 · 규모: 1~2주

## 목표

개발 환경 없이 Akra Desktop 과 Gateway 를 설치하고 매일 쓴다.

## 범위

| 항목 | 내용 |
| --- | --- |
| Gateway 상주 | 로그인 때 `akra-gateway` 를 시작한다. macOS 는 LaunchAgent, Windows 는 작업 스케줄러(로그온 트리거)를 쓴다. 비정상 종료 때 다시 시작한다 (Q-05) |
| 앱 패키징 | electron-builder 로 macOS 는 `.app` 과 `.dmg`, Windows 는 설치 파일을 만든다. `akra-gateway` 바이너리를 함께 넣는다 |
| 서명 | 개인 사용은 로컬 서명으로 시작한다. 배포가 필요하면 Developer ID 서명과 공증을 추가한다 |
| 업데이트 | 처음에는 수동 설치로 한다. 자동 업데이트는 필요할 때 추가한다 |
| 로그 | Gateway 와 앱의 로그 위치, 보존 기간, 크기 제한을 정한다 |
| codex 업그레이드 | [04](../04-target-architecture.md) §9 의 절차를 문서와 스크립트로 만든다 |

## 설계 메모

- Akra 의 기존 배포 문서([13 native packaging](../../13-native-packaging-and-operator-runbook.md))와
  npm 배포 경로를 먼저 확인한다. 같은 방식을 쓸 수 있으면 재사용한다.
- 앱이 포함한 `akra-gateway` 와 이미 실행 중인 Gateway 의 버전이 다를 수 있다. 앱은 `akra/gateway/info`
  로 버전을 확인하고, 다르면 재시작을 안내한다.

## Gateway와 Tunnel을 포함한 설치기

대상 Windows 또는 macOS 호스트에서 빌드한다. 같은 플랫폼과 아키텍처의 Gateway 바이너리와
Tunnel `Desktop Managed Runtime Package` 빌드에서 받은 `tunnel-runtime.json` 및 `runtime.tar.gz`를 준비한다.

```sh
cd desktop
npm ci
npm --prefix packaging ci
npm run package:tunnel -- <gateway> <tunnel-runtime.json> <new-output-directory>
```

패키징은 Gateway 실행 파일의 플랫폼과 아키텍처를 검사한다.
런타임 파일의 크기와 SHA-256을 확인하고 Gateway와 Tunnel 묶음을 앱 리소스에 넣는다.
Windows에서는 사용자별 NSIS 설치기를 만들고 macOS에서는 `.dmg`를 만든다. 앱 ID는 `kr.akra.ade`다.
명령은 로컬에 파일을 쓰고, 배포 파일을 업로드하지 않는다.

설치한 앱은 내장 Gateway를 기본으로 사용한다. Tunnel 패널의 `Tunnel 설치`에서 내장 Tunnel 묶음을 설치한다.
설치와 운영 절차는 [plan 29](../../29-akra-delegated-execution.md#desktop-관리-설치-3196)를 따른다.

### Windows 패키지 검증 (2026-12-10)

Windows 11 Pro x64 빌드 26300에서 `win-unpacked/Akra ADE.exe`를 실행했다. 이 앱은 Windows NSIS 설치 파일과 같은 패키징 출력이다. 설치 파일의 SHA-256은 `3008753797c9a4b114e5d093f00daeaf45847dacad699046a3fdf3331140be67`이었다. Electron 45.5.0의 `app.isPackaged`는 `true`였다. 앱은 임시 Desktop 프로필을 사용했다. [#3365 패키징 기록](https://github.com/RefinedStone/akra-desktop/issues/3196#issuecomment-7572672848)

- 새 Tunnel 홈에서 패널의 `Tunnel 설치`를 눌렀다. 설치 후 패널에 `Desktop에서 설치`가 표시됐고 설치 버튼이 사라졌다. 동봉된 묶음의 Launcher 커밋은 `d7a635a7fa395d4e38d799e2165897e1dbf51cf1`이었다. 앱 리소스의 런타임 SHA-256은 영수증의 `33ee6dbb38dd1d041cda78f09d3b1333f145943f039115c6cbba1892f5685310`과 일치했다.
- 같은 패키지에서 자격 증명 없는 임시 홈의 관리 IPC를 확인했다. 설정 조회는 `configured: false`를 반환했고 시작은 실패했다. 중지는 성공 응답을 반환했다.
- 별도 실행에서 기존 Tunnel 홈의 상태를 조회했다. 패널에는 `연결됨`과 마지막 poll 29초 전이 표시됐다. 같은 시점의 관리 관측은 `connected`와 poll 30초 전을 반환했다. 기존 `tunnel-client`의 PID와 시작 시각은 유지됐다.

같은 압축 파일에서 꺼낸 Node와 관리 CLI로 동시 작업도 확인했다. 한 프로세스에서 실제 Tunnel 서비스의 중지 작업을
런타임 잠금을 얻은 직후 멈췄다. 잠금 동안 다른 프로세스의 `desktop-control`은 같은 홈의 설정 유무를 읽을 수 있었다.
같은 홈의 시작·중지·설정 저장은 `busy`를 반환했고 `config.json`은 생기지 않았다.
별도 홈의 중지는 성공했다. 잠금을 해제한 뒤 같은 홈의 중지를 다시 요청하자 성공했다.
두 홈에 자격 증명을 넣지 않았다.

### Windows 실계정 시작·중지 (2026-12-10)

같은 Windows 패키지를 새 Desktop 프로필로 열었다. Tunnel은 기존 Windows 계정의 사용자 홈을 사용했다.
시험 전에 실행 중인 원격 작업이 없는 것을 확인했다. 동봉된 `tunnel-client`는 0.0.12였다.
동봉된 호스트 런타임과 기존 Launcher가 쓰던 호스트 런타임의 커밋은
`2cd63cca64a2af6d934929d4a5a5b4009e8b931a`로 같았다.

| 확인 시각 (UTC) | Desktop Tunnel 패널 | 별도 Launcher 상태 조회 |
| --- | --- | --- |
| 07:30:03 | `connected`, 마지막 poll 11초 전 | 기존 클라이언트가 준비 상태이며 poll 정상 |
| 07:30:06 | `Tunnel 중지` 뒤 `offline`, `runtime_stopped` | `processRunning: false` |
| 07:30:44 | `Tunnel 시작` 뒤 `connected`, 새 poll 5초 전 | `processRunning: true`, `healthy: true`, `ready: true` |

시험 뒤 기존 Launcher에서 연결을 다시 시작했다. 기존 설치 경로의 클라이언트와 새 poll을 확인했고 MCP 상태 도구가 응답했다.

### macOS arm64 동봉 런타임 실행 (2026-12-10)

GitHub Actions의 macOS 15 arm64 러너에서 Launcher `5fe1540146c4b7916208903d1b460f9f39567e17`로 런타임 묶음을 만들었다.
압축을 다시 풀고 동봉 Node로 관리 프로세스를 실행했다. 빈 프로필에서 `configuration` 요청은 `configured: false`를
반환했고 프로세스는 종료 코드 0으로 끝났다. 패키징 작업은 45초 걸렸다.
내려받은 압축 파일은 82,137,818바이트였으며 SHA-256 `4c76342faf158c367fbea5ef0e9cc7bda351c2bceae1ace7c4eeba827dbe030d`와
크기가 생산 영수증과 일치했다.
[패키징 실행](https://github.com/akra-devs/akra-tunnel/actions/runs/48516459803/job/149047713675)

macOS Desktop DMG 설치와 설치한 앱에서의 Tunnel 실행, Windows 물리적 화면 잠금·절전 뒤 연결 복구가 남아 있다.
[#3196](https://github.com/RefinedStone/akra-desktop/issues/3196)

## 미결

- Q-05: 데몬 시작 방식 (LaunchAgent, 작업 스케줄러, 앱이 시작)
- Q-06: Linux 지원 여부 (Windows 는 D-15 로 결정)
- Q-08: 앱 이름과 아이콘
