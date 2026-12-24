# 개발 및 전달 가이드

[English](../../reference/development.md)

이 문서는 저장소 지도, 코딩 규칙, 테스트, worktree 조정, GitHub 전달 workflow를 통합합니다.
`AGENTS.md`가 compact한 instruction entrypoint입니다.

## 저장소 지도

- `src/core/`: headless app command/effect/completion/snapshot runtime
- `crates/domain/src/domain/`: 순수 conversation, session, planning, parallel, terminal, review model (package `akra-domain`)
- `crates/platform/src/`: 설정, 진단, private 파일, 로컬 IPC, subprocess 와 공용 시험 도우미 (package `akra-platform`)
- `crates/services/src/application/service/`: use-case orchestration과 control-plane service (package `akra-services`)
- `src/application/service/`: outbound adapter나 composition이 필요한 service 시험만 둔다
- `crates/ports/src/application/port/`: adapter와 독립적인 application 경계 계약 (package `akra-ports`)
- `crates/ports/src/application/port/inbound/`: adapter-facing use-case interface와 request/response 계약
- `crates/ports/src/application/port/outbound/`: application 소유 integration capability 계약
- `src/adapter/inbound/{cli,gateway,admin_api,telegram_bot}/`: 운영 adapter
- `desktop/`: Gateway를 사용하는 Electron 앱
- `crates/outbound/src/adapter/outbound/{app_server,db,filesystem,git,github,telegram}/`: concrete boundary (package `akra-outbound`)
- `src/adapter/outbound/`: service나 composition이 필요한 outbound adapter 시험만 둔다
- `src/composition/`: production dependency wiring
- `schema/`: app-server protocol snapshot과 provenance. Codex를 올린 뒤
  `bash scripts/refresh_codex_app_server_schema.sh`로 다시 만듭니다
- `templates/admin/`, `assets/admin/`: Admin UI template과 packaged asset
- `npm/`: launcher, platform package, Node test
- `scripts/`: validation, packaging, GitHub identity, planning, cleanup helper
- `tests/`: cross-layer integration과 architecture gate
- `docs/`: 현재 reference, executable validation contract, 명시적 미래 계획, 근거, 최신 pin을
  유지하는 compact 경쟁 분석

## 코딩 규칙

- Spring Boot/Kotlin 개발자가 빠르게 읽을 수 있는 명시적인 Rust를 작성합니다.
- 작은 단일 목적 함수와 일관된 `Service`, `Port`, `Adapter`, `Request`, `Response`, `State` 이름을
  사용합니다.
- Macro 중심 또는 추측성 abstraction보다 단순한 struct와 method를 우선합니다.
- Mapping은 adapter, 순수 decision은 domain에 둡니다.
- Inbound adapter는 좁은 inbound port에 의존하고 service/use case가 해당 port를 구현하게 합니다.
- 실패 가능한 boundary는 `Result`를 반환하고 test 밖의 `panic!`은 피합니다.
- 실제 integration boundary가 있을 때만 outbound port를 추가합니다.
- Composition wiring은 entrypoint 가까이에 두고 feature code가 concrete leaf adapter를 직접
  import하지 않게 합니다.
- App runtime/controller/presentation/planning module은 명시적으로 import하며 parent wildcard
  import를 피합니다.

수정 전에 책임 계층을 선택합니다. Context-facing 새 module은 약 600 LOC에 가깝게
유지하고, 여러 책임이 섞인 file은 약 800 LOC를 넘기 전에 분리합니다.

## 명령과 테스트

로컬 검증은 변경 범위에 비례하는 사전 점검입니다. `dev`의 작은 개발 PR에는 `Dev Gate`,
`prerelease`의 고정 승격 PR에는 전체 `CI Gate`가 필요합니다. 단계별 검사와 브랜치 역할은
[브랜치 및 CI 운영 계약](../../reference/ci-branch-strategy.md)을 따릅니다.

Rust 또는 Node 소스를 바꿨다면 먼저 변경과 관련된 시험 (바뀐 모듈, 층이나 공개 API 가 움직이면 경계 검사, 바뀐 스크립트의
`node --test`) 을 실행합니다. 변경 계획기가 선택한 전체 로컬 검사는 사용자가 원할 때 실행하고, 모든 PR 은 `Dev Gate` 가
검사합니다. 문서·workflow·설정만
바꿨다면 `git diff --check`를 실행하고 해당 단계의 CI로 검증합니다. 커밋 전에는 항상 diff를
점검하고 Rust를 수정한 경우 `cargo fmt --all`도 실행합니다.

```text
node scripts/agent-plan.mjs --explain
node scripts/agent-plan.mjs --run
```

일반 개발 명령:

```bash
. "$HOME/.cargo/env"
cargo run --bin akra -- --help
cargo build
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
```

Unit test는 module 옆에, integration test는 `tests/` 아래에 둡니다. 시작 진단, app-server parsing,
stream reduction, session mapping, planning authority mutation, parallel recovery boundary를 우선합니다.

전체 Rust 시험과 POSIX 검증은 계획기가 지시하거나 사용자가 요청한 경우에 실행합니다.

```bash
bash scripts/check_native_pr.sh
```

이 gate는 실제 CLI 진입, headless 경계, Node surface, rustfmt, Rust test, clippy를 실행합니다. Windows에서는
POSIX script 대신 `powershell -File scripts/check_native_pr.ps1 -Mode Full`을 사용합니다.
터미널 CLI를 수정했다면 [R6 검증](../../validation/tui-r6-removal.md)에 따라 실제 바이너리에서
열린 파이프와 터미널의 종료·출력·설정 생성 여부를 확인합니다.

## Cargo 빌드 용량과 반복 개발 속도

일반 `cargo build`, `cargo run`, `cargo test`는 증분 컴파일을 유지하면서 Akra 코드에는 줄 정보만,
의존성에는 디버그 정보를 생성하지 않습니다. Test 프로필은 dev를 상속합니다. Akra의 panic
백트레이스에는 파일명과 줄 번호가 남지만, 디버거에서 지역 변수와 함수 인자를 확인할 수 없고
의존성 프레임의 소스 위치는 표시되지 않을 수 있습니다. 최적화, debug assertion, overflow 검사,
release 설정은 Cargo 기본값을 유지합니다.

변수 확인이나 의존성 내부 디버깅이 필요하면 상세 디버깅 프로필을 명시합니다.

```text
cargo build --locked --profile debugging
cargo test --locked --profile debugging --no-run
```

`debugging` 프로필은 Akra와 의존성 모두의 상세 디버그 정보를 복원합니다. 산출물은
`target/debugging/`에 저장되며, `CARGO_TARGET_DIR`이 있으면 그 아래에 저장됩니다. 일반 명령으로
돌아오면 기존 `target/debug/`를 재사용합니다. 첫 실행은 별도 산출물을 컴파일하므로 시간과 공간이
추가로 필요합니다. 필요한 디버깅 세션에서만 사용합니다.

진행 중인 lane의 target은 수정, 테스트, clippy 실행 사이에 유지합니다. 가능하면 toolchain,
feature 조합, `RUSTFLAGS`도 일정하게 유지합니다. 빌드 조건이 달라지면 별도 산출물이 생깁니다.
기존 `CARGO_TARGET_DIR`을 존중하고 병렬 worktree를 단일 target으로 강제하지 않습니다. Cargo의
빌드 lock이 병렬 작업을 직렬화할 수 있고 소스 경로에 따른 산출물 차이도 남기 때문입니다.
CI는 일회성 runner를 위한 기존 `CARGO_INCREMENTAL=0`을 유지하고, 로컬은 증분 컴파일을 유지합니다.
CI target 캐시 키에는 manifest, lockfile, toolchain을 포함해 프로필 변경 후의 캐시도 저장하고
재사용합니다.

기본 프로필 변경 직후에는 영향을 받는 산출물을 한 번 다시 빌드합니다. 과거 산출물을 자동으로
삭제하거나 디스크 상한을 설정하는 변경은 아닙니다. 빌드·테스트·시작 hook에 `cargo clean`,
기간 기준 삭제, 용량 기준 일괄 삭제를 넣지 않습니다. 활성 캐시는 보존하고 통합 후 아래의 기존
merged-worktree 정리 절차를 사용합니다. 오래된 target은 해당 lane이나 toolchain을 더 사용하지
않을 때 명시적으로 정리합니다. 전체 clean 다음 빌드는 처음부터 수행합니다.

추가 용량 개선을 검토할 때는 동일 소스, toolchain, feature 조건에서 측정 전용 target을 나눠
`cargo test --locked --no-run`을 비교합니다. 최초 빌드, 변경 없는 재실행, 소스 한 파일 변경 후
증분 재빌드의 시간과 target 크기를 기록합니다. 측정용 target은 실제 개발 캐시와 분리합니다.

근거: Cargo [빌드 성능 가이드](https://doc.rust-lang.org/cargo/guide/build-performance.html),
[프로필 문서](https://doc.rust-lang.org/cargo/reference/profiles.html).

## Worktree lane

읽기 전용 진단·리뷰·설계는 현재 checkout에서 진행합니다. 첫 tracked 수정 전에 진행 중인
작업을 확인하고 최신 `origin/dev`에서 전용 worktree를 만듭니다.

```bash
git fetch origin
git worktree add ../codex-exec-loop-worktrees/docs-native-platform-reference \
  -b codex/docs-native-platform-reference origin/dev
```

사용자가 확인할 결과 하나에 worktree 하나, branch 하나, 작은 PR 하나를 유지합니다. 한 PR에는
여러 작은 커밋을 담을 수 있습니다. Lane을 고르기 전에 `git worktree list`, local branch, open PR을
확인하고 Codex 작성 branch는 `codex/<outcome-name>`으로 만듭니다. 서로 다른 파일을 맡고 의도적인
중복 작업은 충돌 파일을 정확히 기록합니다.

Node 의존성은 worktree 마다 따로 설치합니다 (`cd desktop && npm ci`). `node_modules` 를 다른 checkout 으로
링크하지 않습니다. `scripts/check_node_surfaces.sh` 의 `npm ci` 가 링크 너머 다른 checkout 의 폴더를 비웁니다.

Integration checkout은 `dev`를 따릅니다. Feature worktree는 `origin/dev`에서 시작하며 명시된
의존성이 없는 한 진행 중인 feature branch에서 새 branch를 만들지 않습니다. `main`은 자동 확인
지점이고 `prerelease`는 고정 승격 PR을 받는 곳이므로 일반 기능 개발의 기준 branch로 쓰지 않습니다.

## 에이전트 hook

`scripts/agent/guard-tool-use.mjs` 는 Claude Code (`.claude/settings.json`) 와 Codex (`.codex/hooks.json`) 의 셸 명령과 파일
편집 전에 돈다. `git config --get akra.githubLogin` 과 다른 `gh` 로그인의 GitHub 쓰기, `main`·`prerelease`·`dev` 로의 push
(`git push --all`·`--mirror` 포함), 생성 파일의 편집을 막고, 고치는 방법을 말한다. 실수를 막는 장치이고 보안 경계가 아니다. Codex 는 프로젝트 hook 을 `/hooks` 에서
한 번 승인해야 돌리고, 파일이 바뀌면 다시 승인해야 한다.

## GitHub identity

이 저장소는 repo-local `RefinedStone` 전달 identity를 사용합니다. 첫 remote write 전:

```text
git config --get akra.githubLogin
```

POSIX에서는 `bash scripts/gh-akra.sh auth write-status`로 확인합니다. Windows에서 Git Bash가
credential helper에 연결하지 못하면 native `gh api user --jq .login`으로 확인합니다. 실제 write 전
저장소 설정과 API의 identity가 모두 `RefinedStone`인지 확인합니다.

Global `GITHUB_TOKEN`, connector identity, `gh auth status`가 다르다는 이유만으로 중단하지 않습니다.
먼저 repo-local login과 credential helper를 확인하고 credential 값은 출력하지 않습니다.

Repository-scoped Git credential은 `git push`용입니다. GitHub API write는 wrapper를 통해 명시적
token 변수 또는 신뢰하는 `gh auth token`을 사용합니다. 제거된 legacy credential scan은 지원하지
않으며 fail-closed입니다. Intended login, repository, token identity를 검증할 수 없으면 remote write를
하지 않습니다.

## Review와 통합

작은 개발 PR의 기본 흐름:

```text
commit -> push -> dev 대상 작은 PR -> 리뷰 대응 + Dev Gate -> squash/rebase merge -> cleanup
```

`dev`는 PR, 해결된 리뷰 대화, `Dev Gate`를 요구합니다. 같은 PR에 수정 push가 오면 이전 실행을
취소하고 다른 PR의 실행은 유지합니다. 관련 없는 dev 전진 때문에 열린 모든 PR을 재검사하지는
않습니다. default branch는 `prerelease`로 유지하므로 기능 PR은 `--base dev`를 명시합니다.

머지 후 `Dev After-Merge`는 최신 dev HEAD만 검사합니다. 마지막으로 호환되는 성공 조상부터
현재 HEAD까지의 누적 변경을 사용하므로 취소된 실행의 변경분도 검사에 남습니다. 전체 필수 검사가
성공하면 `Post-Merge Gate`와 증거를 발행합니다. 이는 dev 통합 단계의 확인이며 prerelease의 전체
플랫폼 시험을 통과했다는 의미는 아닙니다.

`Confirm Main`은 검증된 dev SHA 그대로 `main`을 전진시킵니다. main에는 기능 PR이나 별도 코드
수정을 받지 않고 push마다 전체 CI를 반복하지 않습니다. 게시 전용 키도 독립적인 이력·성공 상태
규칙은 지켜야 합니다. 일반 운영에서 영구 branch를 force-push하지 않습니다.

`Promote Prerelease`는 확인된 main 소스와 현재 prerelease base를 결합한 후보를 `promote/*`에
고정합니다. 후보 PR에서 전체 Rust workspace, 세 OS, Desktop E2E와 Linux validator를 검사합니다.
집계된 변경을 리뷰하고 전체 `CI Gate`가 통과하면 일반 merge commit으로 ancestry를 보존합니다.
dev나 main이 전진해도 진행 중인 고정 후보는 자동 갱신하거나 취소하지 않습니다. 이후 prerelease
push는 시험을 반복하는 대신 전체 CI용 build-only 캐시를 준비합니다.

검사 기준선, 실패 복구, 자동 게시 권한, 승격 후보와 초기 전환 예외는
[브랜치 및 CI 운영 계약](../../reference/ci-branch-strategy.md)에 기록합니다. 일반 코드 변경으로
bypass actor를 추가하거나 보호 규칙을 약화하지 않습니다.

Review thread를 확인하고 올바르며 범위에 맞는 feedback만 반영합니다. 실제 conflict, base refresh
요청, 필요한 dependency가 있을 때만 기존 PR branch를 rebase하며 그 경우에만
`--force-with-lease`를 사용합니다. 관련 없는 사용자 작업을 reset하지 않습니다.

## 정리

Branch 통합 후 integration checkout에서 실행합니다.

```bash
bash scripts/cleanup_merged_worktrees.sh --apply \
  --branch codex/docs-native-platform-reference
```

Helper는 clean하고 merge된 non-root worktree만 제거합니다. `--branch`나 `--path`가 없으면 모든 worktree를
검사하며, 자기 commit이 없는 branch와 `.env`, `artifacts/`처럼 build 결과가 아닌 ignored 파일이 있는 worktree도
남깁니다. 원격 branch는 실제 원격 tip이 정리한
local tip과 같거나 base에 merge된 경우에만 그 tip을 lease로 걸고 삭제합니다. 디렉터리가 사라진
worktree는 branch 삭제 전에 prune하고, lock된 것은 건너뜁니다. `--force-dirty`는 남은 churn을 버려도 되는
완료 branch 하나에만 명시적으로 사용합니다. `akra-agent/slot-*`에는 사용하지 않습니다. 해당
worktree, lease, session detail은 parallel runtime이 소유합니다.
