# Akra ADE

[English](../../README.md) · [Desktop 실행](#desktop-실행) · [재생 테스트](#재생-테스트) · [문서](docs-map.md) · [문제 신고](../../CONTRIBUTING.md)

**Codex와 나눈 대화 옆에서 Git 변경 사항을 검토하세요.** Akra Desktop은 대화와 코드 변경 내역,
연결된 PR을 한 작업 공간에 모읍니다. 작업자가 성공을 보고해도 병합 전에 실제로 어떤 검사를
실행했고 어떤 결과가 나왔는지 확인할 수 있습니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/desktop-review.png">
  <img alt="Akra Desktop에서 재시도 문제를 다룬 대화와 queue.ts의 수정 내역을 함께 검토하는 화면" src="../images/desktop-review-light.png">
</picture>

*Windows에서 실행한 Desktop입니다. 예제 Git 저장소와 모의 대화를 사용했습니다.*

## 변경 사항 검토

작업 일시 정지를 요청했는데 응답이 끊겼다고 가정해 보세요. 같은 요청을 다시 보내면 기존 작업이
나와야 합니다. 이 문제를 고친 코드를 다음 순서로 검토할 수 있습니다.

1. **작업을 분리합니다.** [별도 Git 작업 트리](../reference/conversation-workspace.md)에서 대화를 시작합니다. 원래 폴더에서는 다른 작업을 계속할 수 있습니다.
2. **수정한 줄을 확인합니다.** 대화 옆에서 **변경**을 엽니다. 현재 파일을 HEAD와 비교합니다. 필요한 부분만 골라 스테이지에 올릴 수 있습니다.
3. **결과를 확인합니다.** **Akra → 작업 편집**에서 작업을 고릅니다. **실행 · 검증 · PR 결과**를 펼칩니다. [결과 화면](../../desktop/test/e2e/task-results.mjs)은 작업자 보고, 호스트 검사, 사람의 면제 결정과 병합 기록을 구분합니다.

작업자가 성공을 보고해도 호스트 검사는 실패할 수 있습니다. 병렬 작업의 기본 설정인
`observe`는 이 차이를 기록합니다. [`enforce`](../reference/task-delivery-evidence.md)를 선택하면
필수 기준마다 유효한 호스트 검증 결과나 명시적인 면제가 있어야 코드를 전달할 수 있습니다.
공백 검사만으로는 재시도 동작을 검증할 수 없습니다.

## Desktop 실행

**Windows x64**에서는 [GitHub 릴리스](https://github.com/RefinedStone/akra-desktop/releases)에서
이름이 `win-x64.exe`로 끝나는 설치 파일을 찾으세요. 릴리스 안내에서 버전, SHA-256 해시와
서명 여부를 확인하세요. 설치 파일이 없거나 macOS 또는 Linux를 쓰면 아래 절차로 실행하세요.

네이티브 압축 파일과 [npm 패키지](https://www.npmjs.com/package/@refinedstone/akra)는 CLI용입니다.
버전 2에서 전체 화면 터미널 UI를 제거했습니다. `akra --help`로 현재 명령을 확인하세요.
대화와 코드 검토는 Desktop에서 할 수 있습니다.

### 소스에서 실행

Git, [저장소에 지정된 Rust](../../rust-toolchain.toml), Node.js 22.12 이상과 npm이 필요합니다.
[공식 Codex CLI](https://github.com/openai/codex)를 PATH에 등록하고 `codex login`을 실행하세요.
Linux에서는 Codex가 `bwrap`을 사용할 수 있어야 합니다.

```sh
git clone --branch main https://github.com/RefinedStone/akra-desktop.git
cd akra-desktop
npm --prefix desktop ci
npm --prefix desktop run dev
```

[시작 스크립트](../../desktop/scripts/prepare-dev.mjs)가 Electron을 준비하고 Rust Gateway와 CLI를
빌드합니다. 첫 빌드에는 몇 분이 걸릴 수 있습니다. Desktop에서 로컬 대화를 열고
**변경**을 선택하세요. 해당 대화의 작업 폴더에서 수정한 내용을 확인할 수 있습니다.

예제 데이터로 화면을 둘러보려면 `npm --prefix desktop ci`를 마친 뒤 저장소 루트에서
`npm --prefix desktop run scenario -- 43-dot-delegation`을 실행하세요.
[브라우저 데모](../../desktop/scenarios/43-dot-delegation/scenario.ts)는 작업을 맡기고 결과를 받는 과정을
모의 응답으로 보여 줍니다. Codex 로그인은 필요 없습니다.

`main`은 병합 후 검사를 통과한 개발 커밋을 가리킵니다. 기본 브랜치인 `prerelease`에는
[전체 검사를 거친 버전](../reference/ci-branch-strategy.md)을 반영합니다.
기존 작업 폴더를 열기 전에는 [이전 안내](../reference/naming.md)를 확인하세요.

## 재생 테스트

Rust를 설치한 뒤 저장소 루트에서 아래 명령을 실행하세요. Desktop 설치와 Codex 로그인은 생략해도 됩니다.

```sh
cargo test --locked --lib kernel_simulation_replay_fixture_or_file
```

실제 저장소 커널에 [미리 정해 둔 입력](../../src/composition/kernel_host/simulation/replay/fixtures/manual-turn-v1.json)을
순서대로 넣습니다. 시계와 작업자는 모의 환경을 사용합니다. 수동 요청이 끝난 뒤 자동 후속 작업이
멈추면 테스트 1개가 통과합니다. 모델을 호출하지 않습니다. [재생 가이드](../validation/kernel-scenario-replay.md)

## 동작 구조

로컬 `akra-gateway`가 `codex app-server`에 연결합니다. Gateway는 저장소마다 커널 하나를 실행합니다.
Desktop과 `akra` CLI는 이 커널의 결정을 공유합니다. 연결된 Git 작업 트리는 계획 상태를 함께 씁니다.
새로 복제한 저장소는 별도 상태를 갖습니다. 커널은 기본적으로 `~/.akra/projects/` 아래에 계획을 저장합니다.
`.akra/runtime/`의 로컬 로그와 잠금 파일은 커밋하지 마세요.

| 확인할 내용 | 시작점 |
| --- | --- |
| CLI 명령과 JSON 출력 | `cargo run --locked --bin akra -- --help` 또는 [명령 안내](reference/current-product.md) |
| 프로토콜과 상태 관리 | [커널 명세](../../schema/akra-kernel-spec.json) · [아키텍처](reference/architecture.md) |
| 설정과 진단 | [설정 안내](reference/configuration.md) · [보안 정책](../../SECURITY.md) |
| 개발과 검증 | [개발 가이드](../reference/development.md) · [검증 기록](../validation/README.md) · [Gemini 검토 지침](../../.gemini/styleguide.md) |

## 유지보수와 피드백

[병합된 변경](https://github.com/RefinedStone/akra-desktop/pulls?q=is%3Apr+is%3Amerged+base%3Adev) · [통합 검사](https://github.com/RefinedStone/akra-desktop/actions/workflows/dev-after-merge.yml) · [열린 이슈](https://github.com/RefinedStone/akra-desktop/issues)

[RefinedStone](https://github.com/RefinedStone)이 Akra ADE를 관리합니다. 실제 재시도 문제를
[이슈 #3737](https://github.com/RefinedStone/akra-desktop/issues/3737)에서 확인할 수 있습니다.
[Codex 검토와 수정 답변](https://github.com/RefinedStone/akra-desktop/pull/3753#discussion_r4930612264)에 이어
[두 클라이언트의 회귀 테스트](https://github.com/RefinedStone/akra-desktop/pull/3764)를 추가했습니다.
설치 프로그램의 [Windows 검증](https://github.com/RefinedStone/akra-desktop/pull/3354)과
[macOS 검증](https://github.com/RefinedStone/akra-desktop/pull/3432)을 기록했습니다.
[기존 버전의 업그레이드 검증](https://github.com/RefinedStone/akra-desktop/issues/2589)은 별도로 추적합니다.

[버그 신고와 개선 제안](https://github.com/RefinedStone/akra-desktop/issues/new/choose) ·
[질문](https://github.com/RefinedStone/akra-desktop/discussions) ·
[보안 취약점 비공개 신고](../../SECURITY.md)

## 이용 조건

Akra ADE는 [Akra ADE Source License](../../LICENSE)를 적용한 **소스 공개형** 소프트웨어입니다.
원본은 개인용과 업무용으로 실행할 수 있습니다. 자신의 비상업적 용도에 한해 수정할 수 있습니다.
수정본 배포와 수정본의 상업적 이용은 금지합니다. GitHub 포크 외의 원본 재배포에는 사전 서면 허락이 필요합니다.
라이선스 적용 전에 게시한 릴리스는 당시 조건을 유지합니다.
[기여 안내](../../CONTRIBUTING.md) · [제3자 고지](../../THIRD_PARTY_NOTICES/README.md)
