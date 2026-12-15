# Akra ADE

[English](../../README.md)

Akra ADE는 `codex app-server`를 사용하는 네이티브 Rust 운영 클라이언트입니다. Rust package와 배포
바이너리는 `akra-ade`, 운영 명령은 `akra`입니다. GitHub 저장소는
`RefinedStone/akra-desktop`입니다.
[명명 계약](../reference/naming.md)을 참고하세요.

Akra ADE는 대화, 코드 검토, 작업 완료 기준, 실행 증거와 전달 결과를 하나의 개발 작업공간에서
확인하게 합니다. Desktop은 소스 개발판이며 TUI, CLI, Admin, Telegram, 자동화 adapter도 같은
application service를 사용합니다. 코드 구현·UI 연결·실제 OS 검증·게시된 배포판의 차이는
[제품 상태와 배포 경계](reference/product-status.md)에서 확인하세요.

## 구현된 화면

| 화면 | 현재 역할 |
| --- | --- |
| 네이티브 TUI | Ratatui/Crossterm alternate-screen fullscreen shell. 앱 소유 transcript viewport, 세션, planning, queue, review, activity, parallel inspection을 제공합니다. |
| Gateway daemon | `akra-gateway`가 로컬 클라이언트를 Gateway 소유 `codex app-server`에 연결하고 저장소 kernel을 실행합니다. |
| Akra Desktop | `desktop/`의 Electron 클라이언트로 `akra-gateway`에 연결합니다. 개발판만 있습니다. 소스에서 실행합니다(`npm --prefix desktop ci` 후 `npm --prefix desktop run dev`). 설치 패키지는 아직 없습니다. |
| Core runtime | 시작, 세션, turn 제출, stream, 완료, post-turn 평가를 위한 headless command/effect/completion/snapshot 흐름입니다. |
| Planning | SQLite 권한 저장소와 `.akra/planning/` 아래의 staged planning 산출물을 사용합니다. |
| Parallel mode | 보호된 worktree 3개, worker lease, 공식 완료 갱신, 검토된 GitHub 전달, 통합, 정리를 관리합니다. |
| CLI/자동화 | planning 상태·queue·reset, 구조화 planning mutation, 수동 distributor tick을 제공합니다. |
| Admin/Telegram | 같은 application service 위에서 loopback Admin UI/API와 allowlist 기반 Telegram 제어를 제공합니다. |
| 배포 | 네이티브 archive, npm 플랫폼 패키지, 검증 캡처 도구, tag 기반 release workflow를 제공합니다. |

정확한 운영 계약은 [현재 제품 계약](reference/current-product.md), 전역·프로젝트 설정은
[설정 참조](reference/configuration.md), 구조와 상태 소유권은
[런타임 아키텍처](reference/architecture.md)를 참고하세요.

## 설치

사전 조건:

- 신뢰할 수 있는 절대 `PATH`에서 찾을 수 있는 공식 Codex CLI
- 완료된 `codex login`
- 대상 workspace 접근 권한
- Linux에서는 동작하는 Codex sandbox helper(Codex 설치본 또는 시스템의 `bwrap`)

게시된 TUI·CLI npm 패키지 설치(Desktop 설치는 아닙니다):

```bash
npm install -g @refinedstone/akra
cd /path/to/workspace
akra
```

현재 checkout한 소스 빌드:

```bash
. "$HOME/.cargo/env"
cargo build --release
cargo run -- tui
```

Desktop은 [소스 설치와 Gateway 시작 경로](reference/product-status.md#소스-desktop-설치와-시작)를 따릅니다.
네이티브 패키징과 배포 계약은 [네이티브 패키징과 배포](reference/release.md)에 있습니다.

## 운영 빠른 시작

현재 소스의 `akra`는 도움말을 표시합니다. 터미널 화면은 작업할 저장소에서 `akra tui`로 여세요. 시작 진단은 즉시 실행됩니다. 진단 중에도 입력을 작성할 수
있지만 실제 제출은 준비 상태가 된 뒤 진행됩니다.

주요 shell 명령:

| 명령 | 용도 |
| --- | --- |
| `:sessions` | Codex 세션 검색과 재개 |
| `:queue` / `:q` | 승인된 작업과 제안 작업 확인 |
| `:planning` | planning 작성 시작 또는 재개 |
| `:directions` | planning 방향과 idle 정책 관리 |
| `:reviews` | review center 확인 |
| `:activity [all\|diff\|output\|command\|…]` | progressive activity 카드 목록과 선택 상세 확인 |
| `:parallel` / `:pa` | parallel board 활성화 또는 갱신 |
| `:parallel off` | worktree를 삭제하지 않고 로컬 병렬 자동화 중지 |
| `:turns <positive\|infinite\|off>` | 단일 세션 auto-follow 제어 |
| `:model`, `:think ...`, `:view`, `:language` | 모델, 추론, transcript 상세도, TUI 언어 선택 |
| `:doctor`, `:diag`, `:help` | planning 상태, 시작 진단, 명령 도움말 확인 |

전체 명령은 `:help`로 확인할 수 있습니다. 키, planning 규칙, 복구 동작, 병렬 전달 불변식은
[현재 제품 계약](reference/current-product.md)에 정리되어 있습니다.

## CLI

```text
akra doctor [workspace_dir]
akra status [workspace_dir]
akra queue [workspace_dir]
akra reset <queue|directions|all> [workspace_dir] [--confirm]
akra planning-tool <contract|run> [workspace_dir]
akra parallel-tick [workspace_dir]
akra config <list|get|set|unset|path|doctor> [options]
akra admin [--port <port>]
akra telegram [options]
```

`planning-tool run`은 stdin에서 JSON 요청 하나를 읽습니다. `admin`은 `127.0.0.1`에만 bind하며
capability 기반 login/CSRF 경계를 사용합니다. Telegram은 bot token과 명시적인 chat allowlist가
필요하고, group 명령은 허용된 발신자도 필요합니다.

## 상태와 설정

- Planning 권한은 `${AKRA_HOME:-~/.akra}/projects/<project>/runtime/` 아래에 저장됩니다.
- Git 저장소는 canonical Git common directory의 owner-private incarnation marker로 식별됩니다.
  따라서 linked worktree는 권한을 공유하고 새 clone은 분리됩니다.
- `.akra/planning/`에는 운영자가 작성한 상세 문서, prompt, staged draft, 거부 기록이
  들어갑니다. task 권한 DB는 아닙니다. `.akra/runtime/`에는 비공개 잠금과 로그가 있으며 커밋하지 않습니다.
- #2588 이전 작업 폴더는 `.codex-exec-loop/`를 썼습니다. 저장소 커널 잠금을 잡은 프로세스가
  `planning/`, `runtime/`, `followups/`를 `.akra/`로 옮기고 저장된 경로를 한 번 바꿉니다. 옮겨진 파일은
  커밋하십시오. 두 디렉터리에 같은 항목이 있으면 Akra는 두 경로를 알리고 멈춥니다. 하나만 남기고 다시 시작하십시오.
- `AKRA_APP_SERVER_PROMPT_LOG=1`은 제한된 prompt/response 진단을 활성화합니다. Trace JSONL은
  별도 opt-in이며 body를 기록하지 않습니다.
- 전역 설정은 `${AKRA_HOME:-~/.akra}/config.toml`, Git worktree 설정은
  `.akra/config.toml`입니다. 우선순위, 허용 키, 안전한 변경 방법은 [설정 참조](reference/configuration.md)를
  따릅니다.
- GitHub 쓰기는 설정된 login과 API credential, 대상 저장소가 일치해야 합니다.
  `bash scripts/gh-akra.sh auth write-status`로 검증합니다.

보안과 영속성 상세는 중복된 명령 문서가 아니라 [런타임 아키텍처](reference/architecture.md)에
유지합니다.

## 개발

```bash
. "$HOME/.cargo/env"
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets --all-features -- -D warnings
```

범위가 넓은 native/TUI 변경은 다음을 실행합니다.

```bash
bash scripts/check_native_pr.sh
```

저장소 구조, architecture gate, worktree 규칙, GitHub 전달 순서는
[개발 및 전달 가이드](reference/development.md)에 있습니다.

## 이용조건

Akra ADE는 소스 공개형(source-available)입니다. 소스는 공개되어 있지만 무단 수정, 재배포, 수익 활동은
엄격하게 제한됩니다.
[Akra ADE Source License](../../LICENSE)에 따라 수정하지 않은 원본은 개인·업무용으로 빌드하고
실행할 수 있고, 자기 비상업적 목적으로 수정할 수 있습니다. 수정본을 배포하거나 상업적으로 이용할 수
없습니다. 재배포에는 akra dev studio의 서면 허락이 필요합니다. 제3자 구성요소는 각자의 라이선스를
따릅니다([THIRD_PARTY_NOTICES](../../THIRD_PARTY_NOTICES/README.md)). 이용조건을 추가하기 전에
게시된 릴리스는 이전 조건을 유지합니다. 이슈와 허락 요청은 [CONTRIBUTING.md](../../CONTRIBUTING.md)를
참고하세요.

## 문서

- [문서 지도](docs-map.md)
- [현재 제품 및 운영 계약](reference/current-product.md)
- [구현·UI·검증·배포 상태](reference/product-status.md)
- [설정 참조](reference/configuration.md)
- [런타임 아키텍처](reference/architecture.md)
- [개발 및 전달 가이드](reference/development.md)
- [TUI 시각 계약](reference/tui-contract.md)
- [검증 가이드](reference/validation.md)
- [경쟁 앱 조사](competitive/README.md) · [canonical 원문](../competitive/README.md)

현재 구현 참조 문서는 compact하게 유지하고 `docs/ko/`에서 한국어 번역을 관리합니다. 미래 계획은
상태를 명시하며, 경쟁 앱 조사는 제품별 최신 canonical 원문과 compact 한국어 index만 유지합니다.
