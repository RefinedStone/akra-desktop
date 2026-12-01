# 2026-12-01 브랜치·CI 전환 기록

## 승인과 기준점

사용자는 기존 논의를 모두 실제 적용하고, 설계·협의 내용을 문서와 Git에 남기며,
현재 prerelease를 기준으로 dev/main의 HEAD를 맞춰 force push하도록 명시적으로 요청했다.
이 초기 정렬은 이후 자동화에 영구적인 force-push 권한을 주는 허가가 아니다.

전환 시작 시 GitHub에서 확인한 상태:

| 항목 | 값 |
| --- | --- |
| 저장소 | `RefinedStone/codex-exec-loop` |
| default branch | `prerelease` |
| prerelease | `ea9837582ae1d4e886e73bd37720f5c6df84b60e` |
| main | `6559d7e7cd5aac72942ce7cc39d395d14f6cb566` |
| dev | 아직 없음 |
| 마지막 기존 full 실행 | [46408351713](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46408351713), success |
| 기존 prerelease ruleset | `20411125`, CI Gate, rebase only, linear history |
| 기존 main 보호 | 없음 |
| 열린 PR | 없음 |
| 사람 collaborator | 저장소 소유자 한 명 |

원격의 기존 작업 공간은 변경하지 않고 prerelease에서 전용 worktree와
`codex/ci-tiered-rollout-20261201` 브랜치를 만들었다. 최초 기능·운영 문서 변경은 한 전환 PR에
담는다. 보호된 prerelease는 기존 관리자 PR 경로로 초기 정의를 설치하고, 브랜치 정렬에는
확인한 원격 이전 SHA를 명시한 `--force-with-lease`를 사용한다.

## 변경한 계약

상세 설계와 실행 명령은 [CI 브랜치 전략](../reference/ci-branch-strategy.md)을 따른다.

- 작은 PR → dev의 `Dev Gate` → 최신 dev HEAD의 `Post-Merge Gate` → 정확한 SHA의 main 확인.
- 같은 PR의 이전 검사와 이전 dev HEAD 검사를 자동 취소한다.
- after 검사 범위는 마지막 호환 성공 조상부터의 누적 diff다.
- 직접 변경 crate, 전이 소비자, root의 빠른 계약, 필요한 플랫폼을 계획에 명시한다.
- 확인된 main 소스 P와 prerelease base B를 결합한 후보 C를 고정해 full PR을 만든다.
  C의 tree는 P의 tree와 같아야 한다. 이는 두 번째 승격부터 strict base와 merge 이력이
  충돌하는 문제를 해결하면서 검증된 제품 내용을 그대로 유지한다.
- prerelease의 full gate는 유지하고 push에서는 build-only 캐시만 준비한다.
- 태그 release authority와 default branch는 prerelease로 유지한다.

## 실제 권한 구성 결정

GitHub Actions App ID `15368`를 main 쓰기 규칙의 bypass actor로 등록하는 API 요청은
`Actor GitHub Actions integration must be part of the ruleset source or owner organization`
오류로 거절됐다. 규칙을 해제하는 대신 저장소 전용 write deploy key를 만들었다.

- deploy key ID: `171666458`
- environment: `main-confirm`
- 허용 branch: `prerelease` 하나
- environment secret: `MAIN_PUBLISH_DEPLOY_KEY`
- 개인 토큰을 CI에 복사하지 않았으며 생성용 임시 개인 키 파일은 삭제했다.
- main 쓰기 규칙과 이력·성공 검사 규칙은 분리한다. 게시 키는 후자의 규칙을 우회하지 않는다.

GitHub의 DeployKey ruleset actor는 특정 key ID가 아니라 write deploy key 종류에 적용되므로,
관리 도구는 승인된 write key가 하나인지 확인한다. 키 교체 시 이 목록과 environment secret을
함께 갱신한다.

## 초기 정렬과 첫 검증

구현과 문서가 들어간 최종 prerelease 커밋에서 dev를 시작한다. main은 새 워크플로가 설치된
그 직전 전환 커밋으로 먼저 정렬해, 첫 after 검사가 성공했을 때 게시기의 실제 fast-forward도
검증한다. 최종적으로 dev/main/prerelease는 같은 전환 HEAD를 가리킨다.

초기 main 위치는 사용자 요청에 따른 bootstrap 지점일 뿐, 새 after 검사를 이미 통과했다는
증거가 아니다. 첫 실행은 이전 full 성공을 after 성공으로 가장하지 않고 새 after tier 전체를
실행한다. 성공 증거가 준비되기 전에는 승격기가 main을 prerelease 후보로 인정하지 않는다.

초기 워크플로 설치 PR은 default branch에 아직 새 제어 파일이 없기 때문에 정상 승격 PR과
같은 절차를 사용할 수 없다. 기존 관리자 PR-only 경로로 한 번 설치한 뒤 새 dev 검사와 게시
흐름을 실제로 실행한다. 이 초기화 예외를 정상 PR에 허용하는 코드나 영구 force 우회는 없다.

## 검증과 증거 위치

검증은 다음 세 층으로 구분한다.

1. Node 정책·수집·실행·제어·캐시·워크플로 회귀 검사: 실제 Git fixture와 위조/취소/0건 반례.
2. Windows의 실제 저장소에서 actionlint, source diff 검사, 로컬 gate 및 Cargo 입력 수집.
3. GitHub의 첫 `Dev After-Merge`, `Post-Merge Gate`, `Confirm Main`, 최종 세 브랜치 ref.

세 번째 실행의 exact SHA, run ID/attempt, 정책 digest, 계획 hash, baseline, 필수 lane 결과는
GitHub Actions의 `dev-after-evidence-<run>-<attempt>` artifact와 job summary에 기록한다.
게시 결과는 `Confirm Main` summary에 남긴다. 검증 완료 여부는 해당 GitHub 실행 결과를
기준으로 판단하며, 이 문서 자체나 cache hit를 성공 증거로 취급하지 않는다.

전환 준비 중 `node scripts/agent-plan.mjs --base origin/prerelease --run`으로 Windows 전체
로컬 gate를 실행했다. CI 정책 246개, Crate 경계·Rust 포맷, Desktop 시험 1,582개, 실행한 계약 107개 그룹은 통과했고,
추가 native member 검사에서 다음 3개가 기존 호스트 권한 때문에 실패했다.

- `trusted_executable::fingerprint::tests::pinned_native_format_and_digest_describe_the_same_bytes`
- `trusted_executable::fingerprint::tests::a_modified_pinned_executable_cannot_keep_its_prepared_identity`
- `trusted_executable::tests::native_host_git_and_node_formats_are_accepted`

오류는 사용자 `%LOCALAPPDATA%` 및 `C:\nvm`의 ACL이 다른 principal에 변경 권한을
허용한다는 내용이다. 이 로컬 실행을 성공으로 기록하지 않는다. 같은 native crate 검사를 새
GitHub Windows runner의 after lane에서 그대로 실행하며, 그 성공을 실제 확인 증거로 사용한다.
상세 로그는 전환 작업 공간의 `artifacts/ci-rollout-local-gate.log`에 있다.

후속 운영에서 일부 job만 재실행한 결과를 서로 다른 attempt의 artifact와 합치지 않는다.
재검증은 `Re-run all jobs` 또는 새 dispatch, 게시 장애는 게시만 재시도한다.

## 운영상 선택

현재 소유자 한 명인 저장소에서 독립 승인 1명을 강제하면 작성자 자신의 PR을 병합할 수 없다.
기존 승인 수 0을 유지하고 PR·필수 Gate·리뷰 대화 해결을 강제한다. 독립 리뷰어가 추가되면
선언형 ruleset의 승인 수를 높인다.

지속적인 머지로 after 검사가 완료되지 않는 경우의 자동 병합 중지 시간/개수 임계값은 아직
운영 측정으로 정하지 않았다. 현재 HEAD 누락과 게시 실패의 유한 자동 복구를 구현하고,
검증 공백이 길어지면 머지를 잠시 멈추고 현재 검사를 마무리하는 운영 절차를 적용한다.
임의의 수치로 모든 개발을 자동 차단하지 않는다.

GitHub 기본 토큰이 생성한 승격 PR은 플랫폼의 워크플로 실행 승인이 필요할 수 있다. PR의
실행 승인을 마친 뒤 full CI를 사용한다. 필요하면 별도 repository 한정 GitHub App으로 이
승인 단계를 무인화할 수 있다. 수동 dispatch 성공으로 PR 필수 검사를 대체하지 않는다.

## 최초 인수 실행에서 수정한 문제

첫 after 실행 [46578690708](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46578690708)은
baseline 조회에서 실패했다. 실제 GitHub API는 저장소 루트 URL 끝에 `/`를 붙이면 404를
반환했다. 빈 endpoint의 URL 조합을 수정하고, 루트·중첩 ref·쿼리·전역 endpoint를 검사하는
회귀 시험을 추가했다. 다른 사용 endpoint는 실제 API로 정상 응답을 확인했다.

추가로 운영체제의 기본 로캘에 따라 한글·영문 경로와 package 정렬이 달라지는 경우를
재현했다. 계획 수집·정렬을 로캘과 무관한 문자열 순서로 고정하고 회귀 시험 두 개를 추가했다.

이 수정은 초기 전환을 마치기 위한 작은 보정 PR로 prerelease에 설치한다. 사용자에게 승인받은
최초 HEAD 정렬 범위에서 dev 쓰기 규칙을 갱신 순간에만 잠시 중지하고, 확인한 이전 SHA를
명시한 lease로 새 prerelease HEAD에 맞춘 직후 복구한다. main의 게시 전용·성공 검사 규칙은
계속 활성 상태로 유지하며, main 갱신은 새 after 성공 증거를 검증한 게시기가 수행한다.
이 초기 정렬 절차는 정상 개발·보정 자동화에 포함하지 않는다.

다음 실제 runner 검사에서는 환경 차이 두 건을 수정했다. Windows의 `setup-node` toolcache는
다른 principal의 쓰기를 허용하므로 native 신뢰 검사가 거절했다. 기존 full CI와 동일하게
Windows 이미지에 미리 설치된 Node를 유지한다. 별도 ACL 완화나 native 시험 제외는 없다.
또한 Node 실행 시험이 외부 `AKRA_CI_MEASUREMENTS`를 상속한 채 fixture 기본 경로를
가정했으므로, 해당 시험의 자식 측정 경로를 fixture 안으로 격리하고 외부 미기록도 검증한다.

임시 [PR 3083](https://github.com/RefinedStone/codex-exec-loop/pull/3083)에서 새 push 후
[이전 실행 46579711087](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46579711087)이
자동 취소되고 [새 실행 46579751555](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46579751555)의
`Dev Gate`가 성공하는 것을 확인했다. 임시 PR은 미병합으로 닫고 원격 branch를 삭제했다.
[보정 실행 46579888877](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46579888877)은
현재 HEAD의 after 검사가 실행 중일 때 `current-head-active`로 판단해 중복 검증을 만들지 않았다.
