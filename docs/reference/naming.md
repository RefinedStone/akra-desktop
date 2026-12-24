# Akra ADE 명명 계약

- 관련: [N1 #2587](https://github.com/RefinedStone/akra-desktop/issues/2587),
  상위 [#2584](https://github.com/RefinedStone/akra-desktop/issues/2584)
- 기준: N1 이후 변경과 2026-11-27 `prerelease@fa72e69a8` 대조
- 이 문서는 자체 식별자의 현재 값과 남은 과거 명칭의 이유를 기록한다. N2·R1 코드 이전과
  실제 설치·자격 증명·산출물 검증은 구분한다. 아래 N2 근거표와 [제품 상태표](product-status.md)를
  따른다. 현재 저장소 이름은 `RefinedStone/akra-desktop`이며 아래 2026-12-07 G1 결정을 따른다.

## 현재 값

| 대상 | 값 | 상태 |
| --- | --- | --- |
| 제품명, Desktop 창 제목 | Akra ADE | N1에서 변경 |
| Rust package | `akra-ade` | N1에서 변경 (이전 `codex-exec-loop-native`) |
| Rust library / import 경로 | `akra_ade` | N1에서 변경 (이전 `codex_exec_loop_native`) |
| `cargo run` 기본 대상 | `akra` | N1에서 변경. 이전 기본 binary와 같은 `akra_ade::run()`을 실행한다 |
| 배포 binary, archive, npm launcher 대상 | `akra-ade`, `akra-ade-<version>-<target>.tar.gz` | R1에서 변경 (이전 `codex-exec-loop-native`) |
| Release 제목 | `Akra ADE <tag>` | R1에서 변경 |
| protocol snapshot URN | `urn:akra-ade:app-server-protocol:*` | R1에서 변경 |
| 운영 명령 | `akra`, `akra-gateway`, `akra-admin`, `akra-telegram` | 유지 |
| 로그 target 접두사 | `akra_ade::...` | N1에서 변경. `AKRA_TRACE`·`RUST_LOG`의 `codex_exec_loop_native` 값은 `akra_ade`로 바꿔 적용한다. 계층 crate로 옮긴 모듈의 접두사는 그 crate 이름이다: `akra_outbound::adapter::outbound::...`, `akra_services::application::service::...` (plan 50) |
| GitHub API User-Agent | `akra-ade/<version>` | N1에서 변경 |
| 루트 npm manifest 이름 | `akra-ade` | N1에서 변경. npm 배포 package는 `npm/`의 `@refinedstone/akra`이며 이름을 바꾸지 않았다 |

## 남긴 과거 명칭과 이유

| 값 | 위치 | 이유 | 담당 |
| --- | --- | --- | --- |
| `.codex-exec-loop/planning/`, `.codex-exec-loop/runtime/` | 이전 코드·호환 fixture·`.gitignore` | 새 경로는 `.akra/`. 커널 잠금 아래에서 이전하며 충돌·복구 확인용 구 경로를 유지한다 | N2 #2588 |
| `CODEX_EXEC_LOOP_*` 환경 변수 | 제거 변수 검사·호환 fixture | 새 변수는 `AKRA_*`. 구 변수는 사용하지 않으며 남아 있으면 시작을 거부하고 대체 이름을 알린다 | N2 #2588 |
| app-server `clientInfo.name`의 과거 값 `codex-exec-loop-native` | 과거 기록·fixture | 현재 네이티브 adapter는 `akra-native`를 보낸다 | N2 #2588 |
| Electron package `@refinedstone/akra-desktop` | `desktop/package.json`, ready 전 앱 정체성 | 표시명은 `Akra ADE`, userData는 `appData/Akra ADE`. ready 전 구 이름은 기존 safeStorage 키 정체성을 보존한다 | N2 #2588, R1 #2589 |
| `RefinedStone/codex-exec-loop` URL | 기존 경로·역사적 근거 링크 | 현재 canonical 이름은 `RefinedStone/akra-desktop`이다. 활성 manifest와 운영 예제는 canonical 이름을 쓰며 이전 경로는 redirect 호환성 검증을 위해 남긴다 | G1 #2591 |
| 시험 fixture의 저장소 이름, 임시 디렉터리 접두사 | `src/**/tests*`, `tests/` | 시험 입력 값이다. 실행 동작에 영향이 없다 | 유지 |
| `docs/validation/` | 과거 기록 | 당시 사실을 기록한 문서다 | 유지 |

## 외부 고유명

`codex app-server`, Codex protocol 타입, 사용자 Codex 홈은 외부 제품 이름이다. 자체 명칭 정비
대상이 아니다.

## G1 저장소 이름 결정 (2026-12-07)

저장소 이름은 `RefinedStone/akra-desktop`으로 유지한다(ID `1201646585`).
아래 2026-11-26 기록의 rename 계획은 이 결정으로 대체됐다. 현재 G1은 canonical 참조 정렬과
확인된 연결의 검증을 다룬다. 당시 관측한 호환성·실행·릴리스 근거는 날짜와 함께 보존한다.

### G1 연결 검증 (2026-12-10)

- `RefinedStone/akra-desktop`과 `RefinedStone/codex-exec-loop`의 GitHub API 조회는 같은 저장소 ID
  `1201646585`, 이슈 #2591, PR #3432, `v1.3.5` 릴리스와 에셋 ID 6개를 반환했다.
  HTTPS와 기존 SSH 키로 양쪽 주소의 `dev`, `main`, `prerelease` ref가 일치하는 것을 확인했다.
  [API·HTTPS 확인](https://github.com/RefinedStone/akra-desktop/issues/2591#issuecomment-7570371224) · [SSH 확인](https://github.com/RefinedStone/akra-desktop/issues/2591#issuecomment-7571746552)
- #3432의 대상은 `dev`다. GitHub 규칙은 `dev`에 `Dev Gate`, 기본 브랜치 `prerelease`에 `CI Gate`를 요구한다.
  [Dev Gate](https://github.com/RefinedStone/akra-desktop/actions/runs/48551090977) · [병합 후 검증](https://github.com/RefinedStone/akra-desktop/actions/runs/48551291588)
- `dev`의 `npm/package.json`과 패키징 스크립트는 현재 저장소 URL을 쓴다. 배포된 npm `@refinedstone/akra@1.3.5`의
  `repository`, `homepage`, `bugs`는 배포 당시 주소를 담고 있다. 기존 주소의 GitHub 리다이렉트가 이 링크를 연결한다.
  [npm 1.3.5](https://www.npmjs.com/package/@refinedstone/akra/v/1.3.5) · [릴리스 에셋](https://github.com/RefinedStone/akra-desktop/releases/tag/v1.3.5)
- 통합 checkout의 `origin`은 현재 주소를 사용한다. 다른 checkout의 `origin`이 이전 주소를 쓰면
  `git remote set-url origin https://github.com/RefinedStone/akra-desktop.git`으로 바꾼 뒤 `git ls-remote origin`으로 확인한다.
  SSH를 쓰는 checkout은 같은 호스트와 인증 방식을 유지한다. 독립 clone과 외부 서비스의 갱신은 각 소비자에서 확인한다.

릴리스 후보에서의 기존 설정·인증·프로젝트 보존은 #2588에서, 설치 및 배포물 검증은 #2589에서 추적한다.
배포 메타데이터가 현재 주소를 담는지는 다음 실제 배포에서 확인한다. [G1 #2591](https://github.com/RefinedStone/akra-desktop/issues/2591)

## N2 호환 확인 (2026-11-26)

- 관련: N2 [#2588](https://github.com/RefinedStone/akra-desktop/issues/2588).
  macOS에서 임시 HOME·`AKRA_HOME`·git 저장소와 가짜 자격 증명만 썼다. 실제 사용자 데이터와 OS 키
  저장소 항목은 읽거나 바꾸지 않았다.
- 위 표의 N2 행 중 다음은 이전을 마쳤다: `.codex-exec-loop/`는 `.akra/`로 옮긴다.
  `CODEX_EXEC_LOOP_*`는 제거했고, 남아 있으면 모든 진입점이 시작을 멈춘다. app-server
  `clientInfo.name`은 `akra-native`이다. Desktop userData는 `appData/Akra ADE`로 옮긴다.
- 바꾸지 않은 것: `AKRA_HOME`과 `~/.akra`, 저장소 incarnation marker, authority DB 위치, Gateway
  주소, OS 키 저장소 이름(`akra-evidence-vault`/`device-key-v1`, `akra-provider-credentials-v1`),
  운영 명령 `akra`.

| 경우 | 확인 방법 | 결과 | 확인하지 않은 것 |
| --- | --- | --- | --- |
| Vault 키와 provider 자격 증명이 이름 변경 뒤에도 같은 OS 키 저장소 항목을 쓴다 | 단위 시험 `key_store_names_stay_the_same_across_the_product_rename`, `key_store_service_stays_the_same_across_the_product_rename`. 기존 키 재사용은 기존 시험 `initialization_reuses_the_durable_key_without_persisting_key_bytes`(가짜 키 저장소) | 통과. N1·R1·N2가 이 이름을 바꾸지 않았다 | 실제 OS 키 저장소 |
| Desktop의 기존 safeStorage 암호문(이전 Jira·Linear 토큰, 브라우저 쿠키)을 계속 푼다 | Electron 45.2.3 소스에서 macOS는 `<이름> Safe Storage`, Linux는 libsecret application 이름을 ready 전에 정한다. 수정 후 `keepCredentialIdentity`는 ready 전에는 `@refinedstone/akra-desktop`을 쓰고 그 뒤에 표시 이름을 `Akra ADE`로 바꾼다 | 단위 시험과 Windows DPAPI, Linux GNOME Keyring, macOS Keychain에서 합성 토큰 복호화와 쿠키·설정 보존을 확인했다. 수정 전 버전(`dddf125b`~)이 새 이름으로 저장한 쿠키는 다시 로그인해야 한다 | 실제 계정 로그인과 릴리스 설치판 |
| `.codex-exec-loop`와 `.akra`에 같은 항목이 함께 있다 | 단위 시험 `layout_migration_refuses_both_layouts_without_changes` | 아무것도 옮기지 않고 두 경로를 오류에 적는다. 사용자가 하나를 남긴다 | |
| 이전이 중간에 멈춘 뒤 다시 시작한다 | 단위 시험 `layout_migration_failure_keeps_the_original_and_resumes`. DB 경로는 `authority_schema_v21_path_conflict_rolls_back_the_whole_migration` | 옮기지 못한 항목은 원래 자리에 남고, 다음 시작이 나머지를 옮긴다. DB는 transaction 전체를 되돌린다 | 프로세스 강제 종료 |
| 두 프로세스가 같은 저장소에서 동시에 시작한다 | 단위 시험 `workspace_layout_moves_once_per_worktree_under_the_repository_lock` | 저장소 커널 잠금을 쥔 쪽만 옮긴다. 기다리는 쪽은 `RepositoryKernelLockHeld`로 멈추고 아무것도 옮기지 않는다 | |
| linked worktree와 별칭 경로 | 같은 시험. 본 checkout과 linked worktree에 각각 이전 폴더를 두고, worktree를 가리키는 symlink로도 연다 | 각 worktree는 자기 폴더만 옮긴다. 별칭으로 다시 열어도 두 번 옮기지 않는다. 같은 저장소 신원과 잠금을 쓴다 | Windows junction |
| 이전 뒤 이전 버전을 다시 실행한다 | 이전 버전의 schema 범위 검사(같은 코드의 시험 `authority_schema_migrates_v7_through_v17_additively_and_rejects_unsupported_versions`, 현재보다 높은 22를 거절) | 이전 버전은 schema 21 DB를 거절한다(다운그레이드 불가). 이전 버전이 `.codex-exec-loop/` 항목을 다시 만들면 새 버전은 병합하지 않고 위 충돌 오류로 멈춘다 | 실제 이전 버전 binary 실행 |
| 원격 URL 변경(저장소 rename)과 checkout 이동 뒤 같은 project ID | 시험 `repository_incarnation_is_stable_across_restart_and_move_but_not_clone`에 `git remote set-url`을 더했다 | 신원과 authority DB 경로가 같다. 신원은 git common dir의 marker로 정하고 원격 URL을 읽지 않는다 | 실제 GitHub rename |
| 설치한 binary를 저장소 밖에서 실행한다 | debug `akra-ade`를 임시 설치 폴더에 복사하고 release launcher와 같은 `akra` script로 실행했다. `env -i`, 임시 HOME, 저장소 밖 작업 폴더. `config set/get`, `queue`, `status`, `doctor`, `reset queue --confirm` | 모두 exit 0. 데이터는 임시 `~/.akra`에만 생긴다 | release profile binary, Linux·Windows |
| 이전 설치 구성(`codex-exec-loop-native`)에서 올린다 | 같은 시험에서 `codex-exec-loop-native-<v>-<target>/` 구성으로 설정과 저장소 DB를 만들고, 그 폴더를 지운 뒤 `akra-ade-<v>-<target>/` 구성으로 다시 실행했다. 저장소에는 이전 `.codex-exec-loop/planning/`을 두었다 | 설정 값, `projects/<namespace>/runtime/planning-authority.db`가 그대로이다. 잠금을 잡는 `reset`이 `.codex-exec-loop/planning/`을 `.akra/planning/`으로 내용 그대로 옮겼다. 데이터는 설치 폴더가 아니라 `AKRA_HOME`과 작업 폴더에 있다. npm은 launcher와 platform package의 버전을 고정하므로 함께 바뀐다 | 실제 이전 버전 binary. 두 구성 모두 새 binary 내용이다 |
| Desktop userData 신·구 폴더가 함께 있다 | 기존 시험 `never overwrites an existing new folder` | 새 폴더를 쓰고 이전 폴더를 그대로 둔다. 경고는 console에만 남는다 | |

남은 일:

- 현재 저장소 URL과 기존 주소의 호환성은 위 G1 연결 검증에서 기록한다.
- 외부 기여 조건은 이 작업과 별개인 열린 결정이다.
- 읽기만 하는 명령(`queue`, `status`, `doctor`)은 잠금을 잡지 않으므로 `.codex-exec-loop/`를 옮기지
  않는다. 처음 옮기기 전에는 이전 폴더의 planning 파일을 보이지 않는다. 데이터는 바뀌지 않고, 잠금을
  잡는 다음 시작(TUI, Gateway 커널, 쓰기 명령)이 옮긴다.
- `akra mcp skill install`이 적은 binary 경로 안내는 설치 폴더를 바꾸면 이전 경로로 남는다. 다시
  설치하면 고쳐진다.
- `AKRA_HOME=""`(빈 값)은 설정·Gateway·Desktop이 없음으로 보고 `~/.akra`를 쓰지만, authority store는
  오류로 멈췄다. 아래 후속 호환성 검사에서 이 불일치를 제거했다.


### N2 후속 프로필 경계 (#2588)

- 명시적 AKRA_HOME은 Rust 설정/authority/Gateway 클라이언트와 Desktop 접속 주소에서 공통 의미를 갖는다. 빈 값, 상대 경로, 상위 경로 이동은 오류다. 기본값을 쓰려면 변수를 제거한다. 명시된 오류를 다른 프로필로 조용히 fallback하지 않는다.
- 변수가 없으면 Unix HOME 또는 Windows USERPROFILE의 .akra를 사용한다. Windows USERPROFILE이 없는 특수 실행 환경에서는 기존 HOME/LocalAppData 두 fallback의 서로 다른 저장소를 자동 선택하지 않고, 사용자가 기존 프로필의 절대 AKRA_HOME을 지정하도록 한다. 기존 OS-account 기준 보안 조정 경로와 credential namespace는 변경하지 않는다. Windows Gateway pipe는 아래 프로필별 접속 계약을 사용한다. 테스트 전용 AKRA_GATEWAY_ENDPOINT의 명시적 우회 계약은 유지한다.
- Windows Electron 45.2.3의 폐기 가능한 appData에서 실제 safeStorage/DPAPI 암호문, 지속 쿠키, 설정을 생성하고 제품의 keepCredentialIdentity와 prepareUserData로 구 profile을 새 이름에 옮겼다. 세 개의 독립 Electron 프로세스(seed/upgrade/reopen)에서 복호화 및 쿠키·설정 보존을 확인했다. 명령: desktop에서 node test/e2e/userdata-dpapi.mjs. 실사용 계정 자격 증명 또는 실제 외부 서비스는 이용하지 않았다.
- Linux GNOME Keyring과 macOS Keychain 실측은 아래에 기록했다. 다른 Linux 키 저장소, 실제 구버전 바이너리로의 다운그레이드, 구버전 프로세스와의 동시 사용은 별도 검증이다.

- Windows Gateway pipe는 사용자 SID 뒤에 기존 provider authority profile ID 64자리를 붙인다. 기본 프로필도 같은 규칙을 사용한다. 서로 다른 유효한 AKRA_HOME은 서로 다른 접속 주소를 가지며, 기존 SID-only pipe로 fallback하지 않는다. provider identity 해시와 보안 저장소의 credential 이름은 그대로 사용한다.
- akra-gateway --print-endpoint는 프로필을 생성하지 않고 주소 한 줄만 출력한다. Desktop은 이 helper와 실제 daemon에 같은 실행 파일·환경·작업 디렉터리를 사용하며, 일반 접속·위임 대화·확인 창에도 이 실행 문맥을 공유한다. 잘못된 출력이나 구버전 helper, 시간 초과는 연결 전에 차단한다. Browser·Vault 등 다른 native helper도 선택한 같은 절대 실행 파일을 사용하고, 작업공간을 다루는 helper의 cwd는 그 작업공간을 유지한다.
- 기존 identity 해석 규칙을 유지한다. 이미 존재하는 경로의 대소문자 별칭과 허용되는 조상 junction 경유 하위 디렉터리는 같은 ID를 갖는다. 미생성 경로를 임의로 소문자화하지 않으며, profile root 자체의 junction/symlink는 기존처럼 거절한다.
- Windows Desktop과 Gateway를 함께 업데이트한다. 구버전 daemon이 같은 프로필의 잠금을 보유한 경우에는 진행 중 작업을 마친 뒤 사용자가 해당 프로세스를 종료하고 재시작한다. 지원되는 종료 경로와 복구 순서는 [현재 Gateway 계약](current-product.md#gateway-daemon)에 설명되어 있다.

- Desktop의 dots cloud 플래그와 사용자 issue automation 정책 열기도 공통 profile root 해석을 사용한다. 잘못된 명시 경로나 Windows USERPROFILE 부재를 다른 홈으로 대체하지 않는다. 정책 편집기의 기존 엄격한 경로 검증은 유지한다. Gateway는 위의 프로필별 pipe를 사용한다.

#### Windows 실측 (2026-12-10)

로컬 x64 디버그 Gateway를 같은 Windows 사용자 아래의 두 임시 `AKRA_HOME`과 `CODEX_HOME`에서 실행했다.
각 프로필에서 `akra-gateway --print-endpoint`로 독립된 pipe 주소를 얻었다. A만 실행하면 A 주소만 열렸다.
B를 함께 실행하면 두 주소가 열렸다. A를 종료한 뒤에는 A 주소가 닫혔고 B 주소는 연결을 받았다.
시험은 실제 pipe에 연결해 확인했다. 모델 턴을 실행하지 않았다. 시험 프로세스와 임시 프로필을 정리했다.

실행 파일의 SHA-256은 `661b23eb7a9ee46ff69c294da7e4af3b0191599e309ab8ca4b1e9f240b0b2c8b`다.
[Desktop 설치 후보](https://github.com/RefinedStone/akra-desktop/pull/3354)에서는 별도 프로필로 내장 Gateway의 자동 시작과 연결을 확인했다.
두 프로필 동시 실행 시험의 범위는 Windows x64 디버그 Gateway다.

#### 같은 프로필의 linked worktree 실측 (2026-12-10, #2588)

Windows 11 x64 빌드 26300에서 위와 동일한 SHA-256의
[설치 후보 내장 Gateway](https://github.com/RefinedStone/akra-desktop/issues/3196#issuecomment-7572672848)를 사용했다.
격리된 `AKRA_HOME`과 `CODEX_HOME`에서 임시 Git 저장소의 기본 checkout과 linked worktree를 열었다.

- 두 디렉터리에서 `--print-endpoint`가 같은 pipe 주소를 반환했다. 기본 checkout에서 Gateway를 켜 둔 상태로
  linked worktree에서 두 번째 Gateway를 시작했다. 두 번째 프로세스는 프로필 잠금 오류로 종료 코드 1을 반환했다.
- 기본 checkout의 Kernel에 대기 상태의 작업을 저장했다. 두 checkout의 클라이언트에서 같은 Kernel ID,
  같은 작업 ID와 planning revision을 읽었다. 두 번째 프로세스와 클라이언트를 시험한 뒤에도
  해당 프로필의 `planning-authority.db`는 동일한 파일 한 개였다.
- 이 시험은 동일 후보 실행 파일 간의 잠금을 확인했다. 게시된
  [v1.3.5 Windows CLI 번들](https://github.com/RefinedStone/akra-desktop/releases/tag/v1.3.5)에는
  `akra-gateway.exe`가 없다. 이전 Gateway와 후보 Gateway가 같은 프로필에서 경쟁하는 경우는 미검증이다.

#### Windows에서 작업 폴더 이전 실패 후 재실행 (2026-12-10, #2588)

Windows 11 Pro x64 빌드 26300의 NTFS에서 로컬 디버그 `akra.exe`를 실행했다. 실행 파일 SHA-256은
`893bd89c8a86b3856a60d3f3db68b58b31ec25579a729f4d9856a559ad1c3abe`다. 임시 `AKRA_HOME`, 임시 `CODEX_HOME`과
세 개의 임시 Git 저장소를 사용했다. 각 저장소에는 합성 파일과 작업만 넣었다. 모델 턴은 0회였다.

| 경우 | 실제 결과 |
| --- | --- |
| 새 작업공간 | `akra doctor` 뒤 `planning-tool run`의 `list_tasks`가 빈 배열을 반환했다. 구형 폴더는 생기지 않았다. |
| 신·구 `planning` 공존 | `akra reset queue <임시 저장소> --confirm`이 종료 코드 1과 충돌 경로를 반환했다. 두 파일과 아직 옮기지 않은 `runtime` 원본이 보존됐다. |
| 구형 폴더 이전 중 Windows 공유 위반 | 위 명령은 `planning`을 옮겼다. 그 뒤 `runtime` 이름 변경이 Windows 오류 32로 실패했다. `runtime`과 `followups`는 구 경로에 남았고 두 새 경로는 생기지 않았다. |
| 공유 핸들을 닫은 뒤 재실행 | 같은 명령을 두 번 실행해 모두 종료 코드 0을 확인했다. 세 경로의 합성 파일은 새 경로에서 원본과 바이트가 같았다. 알 수 없는 구형 파일은 원래 위치에 남았다. 별도 CLI 프로세스에서 새 작업 하나와 같은 작업 ID를 읽었다. |

재현할 때 임시 저장소에 planning을 초기화하고 작업 하나를 만든다. 기존 `.akra`의 이전 대상 하위 폴더를
`.codex-exec-loop` 아래로 옮겨 구형 레이아웃을 만든다. Win32 `CreateFileW`의 `FILE_FLAG_BACKUP_SEMANTICS`로
구형 `runtime` 디렉터리를 열고 `FILE_SHARE_READ`와 `FILE_SHARE_WRITE`만 허용한 상태에서 큐 초기화 명령을 실행한다.
핸들을 닫고 같은 임시 저장소에서 다시 실행한다.

이 결과는 Windows 개발 바이너리에서 실제 파일 이전 중 공유 위반과 재실행을 확인한 것이다.
릴리스 프로필과 실제 외부 인증은 [#2588](https://github.com/RefinedStone/akra-desktop/issues/2588)에서 계속 추적한다.

#### Linux GNOME Keyring에서 기존 Desktop 자격 증명 복호화 (2026-12-10, #2588)

Ubuntu 24.04 x64 WSL2에서 Electron `45.5.0`, GNOME Keyring `46.1-2ubuntu0.2`와 libsecret `0.21.4-1build3`을 사용했다.
Linux Electron 배포 ZIP의 SHA-256은 `36b44cd0c3d355ee74557bea2353e4539f96e1a09733a52a052bd093134a6142`다.
기준 `41d4b4bab206814ddd5ef5d2ff9034cc1d89afee`의 `keepCredentialIdentity`와 `prepareUserData`를 직접 불렀다.
[Electron의 Linux 저장소 계약](https://www.electronjs.org/docs/latest/api/safe-storage)

Windows용 프로필 시험의 복사본에서 플랫폼을 `linux`로 바꾸고 `getSelectedStorageBackend() === "gnome_libsecret"`을 추가했다.
임시 `HOME`, XDG 디렉터리, Electron 프로필을 사용했다. 매 단계에서 새 `dbus-run-session`으로 실제 `gnome-keyring-daemon`을 실행하고
같은 임시 로그인 키링을 열었다. Electron은 `--password-store=gnome-libsecret`을 사용했다. D-Bus 조회는 키링 항목의 존재만 확인했다.

- 구 앱 이름과 구 경로에서 합성 토큰을 암호화하고 지속 쿠키와 설정을 저장했다.
- 두 번째 프로세스에서 새 경로로 이전했다. 앱 표시명은 `Akra ADE`였다. 합성 토큰 복호화와 지속 쿠키·설정 읽기가 성공했다.
- Electron과 키링 프로세스를 다시 시작했다. 새 경로를 다시 열고 같은 토큰·쿠키·설정을 읽었다. 세 단계 모두 GNOME Keyring 항목이 남았다.

시험은 개발용 고정 Electron과 합성 사용자 데이터로 수행했다. 실제 계정 로그인, KDE Wallet 및 릴리스 설치판은
후속 인수 범위다. [#2588](https://github.com/RefinedStone/akra-desktop/issues/2588)

#### macOS Keychain에서 기존 Desktop 자격 증명 복호화 (2026-12-10, #2588)

macOS `26.7.2` (25G332) arm64 호스팅 러너에서 Electron `45.5.0`과 `dev@92de8fd85d8fa0ba48206617e85b846ab34d371b`의
`keepCredentialIdentity`, `prepareUserData`를 사용했다. 임시 Keychain 하나를 기본 및 검색 대상으로 삼고, 임시 사용자 데이터에
합성 Jira 토큰과 지속 쿠키 및 설정을 저장했다. [실행 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48548341283/job/149158366095)

| 독립 Electron 실행 | 확인 결과 |
| --- | --- |
| 구 프로필 생성 | `@refinedstone/akra-desktop` 경로에서 토큰을 암호화했다. Keychain에 `@refinedstone/akra-desktop Safe Storage` 항목이 생겼다. |
| 프로필 이전 | `Akra ADE` 경로로 이동한 뒤 토큰을 복호화했다. 쿠키와 설정이 유지됐다. |
| 새 프로필 다시 열기 | 다른 프로세스에서도 토큰 복호화와 쿠키·설정 읽기가 통과했다. |

세 실행 모두 기존 이름의 Keychain 항목을 사용했다. 제품 표시 이름에 해당하는 두 번째 항목은 생성되지 않았다. 실행 뒤 러너의
원래 Keychain 설정을 복원하고 시험용 Keychain을 삭제했다. 출시판 간 코드 서명 변경, 실제 계정 로그인과 실사용 Vault 복원은
별도 인수 범위다. [Electron Keychain 계약](https://www.electronjs.org/docs/latest/api/safe-storage) · [#2588](https://github.com/RefinedStone/akra-desktop/issues/2588)

### N2 v1.3.5 작업 가져오기 (2026-12-09, #2588)

- 문제: Git 저장소에서 v1.3.5가 만든 project 경로는 저장소 표식이 없다. 새 버전은 경로만으로 소유를 증명할 수
  없어 자기 경로를 새로 쓴다. 그래서 v1.3.5의 작업이 새 버전의 큐에 보이지 않았다. 데이터는 바뀌지 않았다.
- 해결: `akra planning-recovery import --source <경로>`가 사용자가 확인한 구형 DB를 현재 경로로 복사한다.
  절차·충돌 정책·rollback은 [planning 복구](planning-recovery.md#import-the-v135-planning-data-2588)에 있다.
- 지키는 것: 구형 DB는 쓰지 않는다. 커널 잠금을 쥔 동안에만 가져온다. 작업이 있는 현재 DB는 병합하거나
  덮어쓰지 않는다. 작업이 없는 현재 DB는 지우지 않고 옆으로 옮긴다. 같은 원본을 다시 가져오면 아무것도 바꾸지 않는다.

| 경우 | 확인 방법 | 결과 |
| --- | --- | --- |
| 실제 v1.3.5 Windows binary로 만든 작업을 새 버전이 연다 | 게시된 `codex-exec-loop-native-1.3.5-x86_64-pc-windows-msvc.tar.gz`(SHA-256 `4960977…1eaa`)로 임시 `AKRA_HOME`과 임시 Git 저장소에 작업 1개를 만들었다. 새 debug binary로 `planning-tool run`(list_tasks), `queue` 실행 | 가져오기 전: `planning task authority is unavailable`, 큐가 비어 있다. 가져온 뒤: 같은 task ID와 제목을 읽는다 |
| 새 버전이 한 번 연 뒤 가져온다(작업 없는 현재 DB) | 같은 fixture에서 `import` | 현재 DB를 `planning-authority.db.before-legacy-import-<시각>`으로 옮기고 복사본을 게시했다 |
| 새 버전을 열기 전에 가져온다 | 새 fixture에서 바로 `import` | 현재 DB 없이 복사본을 게시했다 |
| 다시 실행 | `import` 두 번째 실행 | `legacy_import: already_imported`, exit 0 |
| 현재 DB에 새 작업이 있다 | 새 버전으로 작업을 만든 뒤 `import` | exit 1. 두 DB 모두 그대로이다 |
| 다른 경로를 `--source`로 준다 | `AKRA_HOME` 경로를 준다 | exit 1. 아무것도 만들지 않는다 |
| 가져온 뒤 v1.3.5를 다시 실행한다 | v1.3.5 `planning-tool run`(list_tasks) | 구형 DB의 작업을 그대로 읽는다. 구형 DB SHA-256은 모든 경우에 바뀌지 않았다 |
| 다른 checkout에 묶인 구형 DB, 커널 실행 중 | 단위 시험 `import_of_a_store_bound_to_another_checkout_changes_nothing`, `legacy_planning_import_refuses_while_a_kernel_holds_the_repository` | 오류로 멈추고 아무것도 바꾸지 않는다 |

확인하지 않은 것: 실행 중인 v1.3.5 프로세스가 쓰는 동안의 가져오기(SQLite snapshot이 일관성을 지키지만
그 뒤의 쓰기는 가져오지 않는다), macOS·Linux 실제 binary, release profile binary.
