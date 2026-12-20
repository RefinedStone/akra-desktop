# 네이티브 패키징과 배포

[English](../../plan/13-native-packaging-and-operator-runbook.md)

이 문서는 Rust client의 현재 operator, bundle, publication 계약입니다.

## Bundle 빌드

```bash
./scripts/package_native_release.sh
./scripts/package_native_release.sh --target aarch64-apple-darwin
./scripts/package_native_release.sh --profile debug
```

기본 profile은 `release`입니다. Windows bundle은 검증하지 않은 cross-link보다 native packaging을
사용합니다. `SOURCE_DATE_EPOCH`이 있으면 timestamp를 고정하고, 없으면 checkout한 `HEAD` timestamp를
사용합니다. 모든 target은 `.tar.gz` 형식을 유지합니다.

```text
dist/native/
  akra-ade-<version>-<target>/
  akra-ade-<version>-<target>.tar.gz
  akra-ade-<version>-<target>.tar.gz.sha256
```

Bundle에는 native binary, launcher, app-server skill, `scripts/gh-akra.sh`, `README.md`,
`OPERATOR.md`, font notice, `VERSION.txt`, 보호된 예제 prompt, `SHA256SUMS.txt`가 포함됩니다. 예제
prompt는 자동 실행하지 않습니다.

npm 배포는 `@refinedstone/akra`와 platform optional dependency를 사용합니다. JavaScript launcher는
Rust binary를 선택해 실행하기만 합니다.

### 배포 채널

| 채널 | 대상과 실행 명령 | 후보 파일 |
| --- | --- | --- |
| GitHub native archive | Linux x64, Windows x64, macOS Apple Silicon에서 `akra` 또는 `akra.cmd`를 실행합니다. | `akra-ade-<version>-<target>.tar.gz`와 `.sha256`입니다. `LICENSE`와 `THIRD_PARTY_NOTICES`를 포함합니다. |
| npm | `@refinedstone/akra`를 설치하고 `akra`를 실행합니다. | 선택 의존성은 `@refinedstone/akra@<version>-linux-x64`, `-win32-x64`, `-darwin-arm64`를 가리킵니다. 기본 패키지와 각 플랫폼 패키지에 프로젝트 이용조건과 제3자 고지를 포함합니다. |
| Desktop | [R8 설치기](../../plan/17-akra-desktop/roadmap/R8-packaging-and-operations.md)로 설치한 뒤 `Akra ADE`를 엽니다. | Windows NSIS 또는 macOS DMG에 Gateway, Tunnel과 고지를 포함합니다. 앱 ID는 `kr.akra.ade`입니다. 프로필 경로는 [명명 계약](../../reference/naming.md)을 따릅니다. |

[v1.3.5](https://github.com/RefinedStone/akra-desktop/releases/tag/v1.3.5)는 기존 `codex-exec-loop-native` 파일명을 사용합니다.
Windows x64 Desktop 개발용 설치기에서 내장 Gateway 시작과 임시 프로필의 Tunnel 설치를 확인했습니다.
Apple Silicon용 Tunnel 묶음을 별도로 빌드하고 검증했습니다. macOS Desktop 설치기, release 프로필 후보,
새 후보의 native 및 npm 업그레이드 검증은 남아 있습니다. [#3354](https://github.com/RefinedStone/akra-desktop/pull/3354) ·
[#2589](https://github.com/RefinedStone/akra-desktop/issues/2589)

## 무결성 검증

```bash
./scripts/verify_native_release.sh \
  --archive dist/native/akra-ade-<version>-<target>.tar.gz \
  --bundle-dir dist/native/akra-ade-<version>-<target> \
  --version <version> \
  --target <target> \
  --profile release
```

Node.js 18 이상이 필요하고 archive policy 검증은 `tar`도 필요합니다. Bundle manifest는 unpacked
file을, 옆의 `.sha256`은 archive를 hash합니다. 정렬된 `ustar` member, 정규화 metadata, 고정 epoch,
timestamp 없는 gzip header로 같은 source/binary 입력은 재현 가능해야 합니다.

## 운영 사전 조건과 실행

- 신뢰하는 `PATH`의 공식 Codex CLI와 완료된 `codex login`
- 대상 workspace 및 Codex session/history 접근
- Linux sandbox helper: Codex 설치본의 `codex-resources/bwrap` 또는 system `bwrap`
- Unix에서는 private `$CODEX_HOME`; Akra는 upstream auth/rollout file mode를 수정하지 않음

Bundle 빌드 후 운영 machine에는 Rust가 필요하지 않습니다.

```bash
cd /path/to/workspace
akra
```

Windows PowerShell에서도 workspace로 이동해 `akra`를 실행합니다. Bundle launcher는 `akra.cmd`이며
native binary를 직접 실행할 수도 있습니다. 전체 화면 제거 이후 후보에서 무인자 `akra`는 Gateway를
띄우지 않고 도움말 출력 후 0으로 끝납니다. 대화형 작업은 Desktop에서 하고 시작·종료 명령은
`akra gateway --help`에서 확인합니다. 이미 배포된 구형 버전은 다르게 동작할 수 있습니다.

주요 설정:

- `AKRA_GITHUB_PR=owner/repo#123`
- `AKRA_GITHUB_POLL_INTERVAL_SECS=60`
- `AKRA_GITHUB_LOGIN=<login>` 또는 repo-local `akra.githubLogin`
- 신뢰하는 `gh auth token`을 사용할 수 없을 때만 `AKRA_GITHUB_TOKEN=<token>`

GitHub 쓰기 전 `bash scripts/gh-akra.sh auth write-status`를 실행합니다. 제거된 legacy credential
scan은 지원하지 않으며 GitHub API helper는 repository credential helper나 credential file을 직접
읽지 않습니다.

## 빠른 인수 검사

아래는 배포 후보를 확인할 때 따를 절차이며 설치 검증 완료 기록이 아닙니다. 별도 테스트 Git 저장소와 새
`AKRA_HOME`·`CODEX_HOME`을 사용하세요. 상속된 `AKRA_GATEWAY_ENDPOINT`를 해제하고 실계정과
자격 증명은 사용하지 않습니다. 내장 데몬을 확인할 때는 별도 데몬을 두거나 `AKRA_GATEWAY_BIN`을 지정하지 않습니다.

1. Linux에서 필요하다면 테스트 저장소에서 `codex sandbox -C "$PWD" -P :read-only /usr/bin/true`로
   Codex sandbox를 확인합니다.
2. 후보의 `akra`, `akra --help`를 입력 없이 실행해 도움말·종료 코드 0·터미널 모드 유지와 설정·데몬 미생성을
   확인합니다. `akra describe --json`은 커널 명세, `akra gateway --help`는 데몬 명령을 표시합니다.
3. 격리된 로컬 테스트 제공자로 `akra gateway start --json`을 실행해 주소가 테스트 프로필 소유인지
   확인합니다. 다시 실행하면 `reused: true`여야 합니다. `akra-gateway`가 별도 바이너리로 제공된다면
   무인자 실행은 도움말이 아니라 포그라운드 데몬 시작입니다.
4. `akra doctor <workspace> --human`, `akra queue <workspace> --json`,
   `akra kernel query planning --workspace <workspace> --json`으로 같은 테스트 저장소만 조회합니다.
   `<workspace>`는 실제 절대 경로로 바꿉니다. 빈 저장소에 planning 기록이 없어도 되며,
   이 검사에서 초기화, 실제 대화 재개, 모델 턴, 게시를 하지 않습니다.
5. 같은 프로필에서 `akra gateway stop --json`으로 데몬이 종료됐는지 확인합니다. `gateway_busy`라면
   남아 있는 의존 작업을 기록하고 강제 종료하지 않습니다.

후보 SHA, 운영체제, 사용한 런처·바이너리, 관측 결과를 기록합니다. 소스·모의 시험을 설치본 업그레이드
검증으로 간주하지 않습니다. [터미널 CLI 검증](../../validation/tui-r6-removal.md)을 참고하세요.

## Publication 계약

Tag workflow는 `.github/workflows/release-native-assets.yml`입니다.

- Stable `vMAJOR.MINOR.PATCH` tag만 허용합니다.
- Resolve한 tag commit은 `GITHUB_SHA`와 같고 fetched `origin/prerelease`에 포함되며
  `Cargo.toml` version과 일치해야 합니다.
- Linux x64, Windows x64, macOS Apple Silicon을 배포합니다.
- 모든 upload는 archive와 checksum을 포함하며 mutation 전에 exact asset, 안전하고 제한된
  extraction, regular member type, archive identity를 검증합니다.
- 태그 보호 규칙과 `npm-release` 승인 정책을 확인합니다. GitHub 호스팅 러너에서
  [npm Trusted Publishing](https://docs.npmjs.com/trusted-publishers/)과 npm 11.21.3을 사용합니다.
  배포 전에 `@refinedstone/akra`의 GitHub Actions 설정을 확인합니다. 세 플랫폼 버전도 이 패키지에 포함됩니다.
  소유자는 `RefinedStone`, 저장소는 `akra-desktop`, 파일은 `release-native-assets.yml`,
  환경은 `npm-release`입니다. **Allow npm publish**와 **Allow npm dist-tag**를 모두 허용합니다.
  새 설정은 이틀 이내에 첫 게시를 완료해야 합니다.
- Platform package를 main package보다 먼저 publish합니다. Immutable version은 먼저
  `release-staging` dist-tag를 사용하고 이후 `latest`와 `platform`을 뒤로 이동하지 않게 수렴시킵니다.
- Package마다 검증한 `npm pack --json` tarball 하나, `--provenance`, 고정 npm registry route,
  lifecycle script 비활성화를 사용합니다. 먼저 OIDC 교환을 검사합니다.
  각 게시와 태그 변경 때 npm이 인증을 다시 받습니다. 교환 성공만으로 두 쓰기 권한을 확인할 수 없습니다.
- 같은 tag rerun은 이미 publish된 version과 같은 이름의 release asset을 byte-for-byte 확인하고
  빠진 mutation만 완료합니다.
- GitHub Release는 모든 npm package가 성공한 뒤 생성합니다. 일부 npm publish 후 실패했다면 외부
  원인을 해결하고 같은 tag를 다시 실행합니다.
- npm과 GitHub publication은 byte-atomic하지 않습니다. 대신 identity-pinned, immutable,
  retryable, convergent하게 설계합니다.

Pinned Rust toolchain의 clean checkout에서 package하고 exact source SHA와 archive checksum을
보존하며, publish된 asset을 한 번 내려받아 최종 검증합니다.

### Release 보호 상태와 사전 확인

2026-11-29 인증 조회에서 `prerelease` branch ruleset 하나, tag ruleset 0개, environment 0개가
반환됐습니다. Repository Actions secret 이름 목록에는 `NPM_TOKEN`이 있었습니다. 값과 npm 권한
범위는 확인하지 않았습니다. 세부 조회의 HTTP 404만으로 설정 부재를 단정할 수 없습니다.

**적용 상태(2026-12-03):** `npm-release` environment를 만들었습니다. branch 항목 없이 `v*` **Tag**
정책만 허용하고, reviewer RefinedStone의 승인이 필요하며, 관리자 우회를 금지합니다. 저장소 담당자가
한 명이라서 self-review는 허용합니다. self-review를 금지하면 아무도 배포를 승인할 수 없습니다.

**재확인(2026-12-10):** `refs/tags/v*`의 생성 제한 `29144732`과 변경·삭제 제한 `29144714`가
모두 활성입니다. 승인된 배포 담당자만 태그를 만들 수 있습니다. 기존 태그의 변경·삭제에는 우회 권한이 없습니다.
`npm-release`는 `v*`만 허용합니다. RefinedStone이 승인하며 자기 승인을 허용하고 관리자 우회는 금지합니다.
당시 저장소 비밀 목록에 있던 `NPM_TOKEN`을 현재 워크플로에서는 사용하지 않습니다.
두 번째 승인자가 생기면 별도 승인을 요구하도록 정책을 검토합니다. [#2870](https://github.com/RefinedStone/akra-desktop/issues/2870)

Tag 생성 전 [영문 runbook의 읽기 전용 사전 확인 및 rollback 검증](../../plan/13-native-packaging-and-operator-runbook.md#read-only-preflight)을
따릅니다. 권한, reviewer, npm 게시자 설정과 권한, 후보 SHA와 버전을 확인합니다. Rollback 뒤
같은 조회로 정책과 tag 및 publication 상태를 비교합니다. 검증 때문에 tag나 publication을 변경하지
않습니다.
