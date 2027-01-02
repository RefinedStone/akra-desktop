# dev → 확인된 main → prerelease CI 운영 계약

상태: 2026-12-01 적용. 이 문서는 작은 PR, 단계별 검사, 최신 dev HEAD만 유지하는 실행 취소,
검증된 커밋의 자동 main 게시에 관한 협의와 실제 구현 계약을 함께 기록한다.
초기 브랜치 정렬은 [전환 기록](../validation/ci-branch-rollout-20261201.md)에 별도로 남긴다.

## 1. 합의한 목적과 브랜치 역할

리뷰와 리뷰 대응은 하나의 변경을 이해할 수 있는 작은 PR 단위로 진행한다. 모든 PR에서
전체 플랫폼·전체 E2E를 반복하지 않는다. 가벼운 사전 검사, 누적 통합 검사, 고정 후보의 전체
검사를 분리하며 각 단계가 보장하는 범위를 구분한다.

| 브랜치 | 역할 | 들어오는 변경 | 성공 기준 |
| --- | --- | --- | --- |
| `dev` | 작은 개발 PR의 통합 지점 | 리뷰 대응을 마친 feature PR | `Dev Gate` |
| `main` | after-merge가 확인한 dev 커밋 | 자동 게시기가 exact SHA로 전진 | `Post-Merge Gate`와 검증 증거 |
| `promote/*` | 확인된 main SHA와 prerelease base를 결합한 고정 후보 | `Promote Prerelease`가 한 번 생성 | 후보를 임의로 최신화하지 않음 |
| `prerelease` | 전체 검증을 통과한 후보 | 고정 후보의 승격 PR | 전체 `CI Gate` |

```mermaid
flowchart TD
  F[작은 개발 PR] --> P[Dev Gate]
  P --> D[dev]
  D --> A[최신 HEAD 누적 검증]
  A -->|성공| M[확인된 main]
  A -->|실패 또는 취소| H[기존 main 유지]
  M --> C[고정 promote 후보]
  C --> Q[전체 CI와 리뷰]
  Q --> R[prerelease]
  D -. 새 HEAD가 이전 검사 취소 .-> A
```

`main`은 현재 HEAD를 검사한 증거가 있는 지점이다. main 이력의 모든 중간 커밋을 각각 검사했다는
뜻은 아니다. default branch는 `prerelease`로 유지한다. 태그 배포의 기준도 기존처럼 prerelease다.

## 2. 실행·취소 계약

| 워크플로 | 이벤트 | concurrency 그룹 | 진행 중 취소 |
| --- | --- | --- | --- |
| `Dev PR Checks` | dev 대상 PR 열기·수정·재개·ready | `dev-pr-<PR 번호>` | 예 |
| `Dev After-Merge` | dev push, 복구 dispatch | `dev-after-refs/heads/dev` | 예 |
| `Confirm Main` | after 완료, 게시 재시도 | `main-confirm-publisher` | 아니오 |
| `Dev CI Reconcile` | 완료 이벤트, 수동, 15분 주기 | `dev-after-reconcile` | 아니오 |
| `Native PR Checks` | prerelease 승격 PR, 진단 dispatch | 승격 PR 번호별 | 예 |
| `Prerelease Cache Warm` | prerelease push | prerelease 캐시 갱신 그룹 | 예 |

같은 PR에 새 커밋이 오면 이전 PR 실행을 취소한다. 다른 PR의 실행은 유지한다. dev에는 PR 번호나
SHA가 들어가지 않는 단일 그룹을 사용한다. 새 dev HEAD가 생기면 이전 통합 검사를 취소한다.
GitHub의 취소 전파·프로세스 정리 중에는 짧게 실행이 겹칠 수 있다. 커밋 순서와 이벤트 도착
순서가 같다고 가정하지 않으며, 보정기가 현재 HEAD의 실행 누락을 복구한다.

필수 워크플로 전체를 `paths` 필터로 생략하지 않는다. 계획과 최종 Gate는 항상 만들고, 계획이
필요 없다고 판정한 lane만 건너뛴다. Gate는 예상된 skipped 상태와 누락·실패를 구분한다.

## 3. 변경 crate와 검사 범위

`ci-dev-collect.mjs`가 base와 source의 Cargo metadata 및 파일 변경을 수집하고,
`ci-dev-plan.mjs`가 `ci-dev-policy.json`에 따라 계획한다. 삭제·이름 변경은 양쪽 경로와
양쪽 그래프를 고려한다. normal/dev/build 의존성과 조건부·선택 의존성도 영향 분석에 포함한다.

| 변경 | pre-merge | after-merge |
| --- | --- | --- |
| 독립 crate | 직접 변경 crate 단위 시험, 전이 소비자 compile check | 변경 crate와 영향받은 소비자의 시험·계약 |
| `boundedPackages`에 등록한 큰 crate | 등록한 계약과 바뀐 모듈의 시험, 전이 소비자 compile check | 같은 범위와 root 계약. 의존 crate만 바뀌면 계약만 |
| root crate의 좁은 모듈 | 실제 libtest 목록에서 일치하는 모듈 시험 | 해당 시험과 root 통합 계약 |
| root의 넓거나 느린 범위 | 명시한 빠른 root 계약 목록 | 추가 통합 계약, 실제 build/link, 실행 smoke |
| Desktop/Node | 관련 Node 검사, typecheck/unit/build | 관련 Node 검사와 통합 단계 |
| npm 소비자 출처 검증기, `npm/test/*.test.js`, `npm/test/fixtures/` 추가·수정 | npm 단위 시험 전체 | 같은 시험과 다른 변경이 요구하는 검사 |
| 기존 jscpd 실행기나 단위 시험 내용 수정 | jscpd Node 단위 시험 | 동일한 단위 시험. 다른 변경이 요구하는 검사는 함께 실행 |
| 기존 `scripts/agent-plan.mjs` 또는 그 단위 시험 내용 수정 | 로컬 플래너 Node 시험 | 동일한 단위 시험. 추가·삭제·형식·이름 변경과 공통 입력은 전체 범위 |
| 기존 CodeQL·Dependency Review·Mutation·Scorecard 자문 워크플로 내용 수정 | 해당 워크플로의 Node 계약 시험 | 동일한 계약 시험. 추가·삭제·형식·이름 변경과 미등록 워크플로는 전체 범위 |
| 기존 Sonar 자문 워크플로 내용 수정 | Sonar 정책·보고서·관측 Node 계약 시험 | 같은 계약 시험. 다른 변경이 요구하는 검사도 함께 실행 |
| Sonar 자문 워크플로에서 선택하는 기존 Node 계약 시험 내용 수정 | 수정한 Node 계약 시험 | 같은 계약 시험. 추가·삭제·형식·이름 변경과 공통 입력은 전체 범위 |
| 기존 `scripts/ci-quality-policy.json` 내용 수정 | 저장소 Node 검사와 보안 도구 정책 시험 | 동일한 Node 검사. 삭제·이름 변경과 명시적 공통 입력은 전체 범위 |
| 기존 `.github/dependabot.yml` 내용 수정 | 저장소 Node 검사 | 동일한 Node 검사. 파일 추가·삭제·형식·이름 변경과 명시적 공통 입력은 전체 범위 |
| native 플랫폼 경계 | 빠른 Linux 검사와 소비자 compile check | 필요한 Windows/macOS native lane 추가 |
| 문서만 | 계획·Gate, 제품 빌드 생략 | 유효한 기준선이 있으면 동일하게 생략 |
| Cargo/lock/toolchain/CI/공통 입력·알 수 없는 경로 | pre 단계의 전체 검사 범위 | after 단계 전체 범위로 bootstrap |

root 모듈 선별에는 최소 깊이와 선택 시험 수 상한을 둔다. 넓은 경로를 수천 개 시험의
부분 문자열로 무제한 확장하지 않는다. 바뀐 `a/b.rs` 안에 시험이 있으면 곁의 `a/tests/b.rs` 시험도 함께 고른다
(#4702). 안에 시험이 없으면 부모 모듈의 시험을 고른다. 실제 Git 권한/fixture를 쓰는 느린 `evidence_gate` 등의
검사는 전체 prerelease 단계에 남기고 계획과 결과에 deferred 범위를 기록한다.
시험 선택 결과가 0개이거나 실행 수가 예상과 다르면 성공으로 인정하지 않는다.
저장소 Node 검사(`scripts/check_node_surfaces.sh`)는 `scripts/`의 모든 `*.test.mjs`와 기술 블로그의 Python
시험을 실행한다. 그 시험만 바꾼 PR도 이 검사를 고른다. CI에서는 `scripts/ci-python-requirements.txt`에 버전과 해시를
고정한 Pillow를 임시 venv에 설치한다. 로컬에 Pillow가 없으면 그림을 만드는 시험만 건너뛴다.
전역 변경의 Rust lane은 `check_crate_boundaries.mjs`와 `third-party-notices.mjs --check`도 실행한다.
PR 은 base 의 정책을 쓴다. root 안에서 필수 계약의 모듈을 옮길 때는 먼저 정책의 `rootFilterRenames` 에
`{옛 이름: 새 이름}` 을 넣는 PR 을 머지하고 `prerelease` 로 승격한다. after-merge 가 그 브랜치의 정책을 읽기 때문이다
(§4). 그 다음에 옮기는 PR 을 머지한다. 그 PR 은 정책의 이름을 새것으로 바꾸고 전환 항목을 지운다. 두 이름
가운데 하나만 있어야 하고, 둘 다 있거나 둘 다 없으면 실패한다.

필수 계약의 시험이 root에서 workspace member로 옮겨갈 수 있다. `scripts/ci-dev-policy.json`의
`contractPackages`는 시험 모듈의 접두사마다 옮겨갈 package를 정한다. 그 package가 head의 Cargo
목록에 있으면 계약을 그 package에서만 찾고, 없으면 root에서만 찾는다. 정한 곳에서 0개이면
실패한다. 바뀌지 않은 member는 맡은 계약만 실행하고, 바뀐 member는 `boundedPackages`에 없으면 전체 단위
시험을 실행한다.
`rootDeferredFilters`는 member에도 적용한다. `rootFileContracts`에는 옮기기 전과 후의 경로를
함께 적는다. `node scripts/ci-dev-contract-acceptance.mjs`는 현재 정책으로 작은 Cargo workspace를
만들어 옮기기 전과 후에 같은 계약이 실행되는지 확인한다. 정책이나 등록한 package를 바꿀 때
실행한다. 0개 판정은 옮긴 시험의 이름과 개수가 보존됐는지 증명하지 않으므로 따로 비교한다.

`boundedPackages`는 단위 시험이 많은 member를 root와 같은 규칙으로 선별한다. 적은 계약은 항상 실행하고, 바뀐
`.rs` 파일의 모듈 시험을 root와 같은 최소 깊이와 시험 수 상한 안에서 더한다. 전역 변경은 모든 member를 직접 변경으로
보므로, 이 선별이 없으면 스크립트만 바꾼 PR도 그 member의 시험을 전부 실행한다. 계약이 0개이면 실패한다. 계획의
`deferred`에 `prerelease-full-member-tests:<package>`를, 결과의 `deferred`에 남긴 시험 수를 기록한다. 그 package의
integration target은 그대로 선별하고, prerelease 전체 검사는 모든 시험을 실행한다. 등록한 package가 workspace에
없으면 계획의 정책 해시만 바뀐다. PR 검사는 이 정책을 PR base에서 읽으므로 `dev`에 들어가면 바로 적용된다.

| `akra-outbound`의 계약 | 고른 이유 |
| --- | --- |
| `app_server::protocol::` | Codex app-server의 wire 형식. 고정한 schema와 fixture를 대조한다 |
| `db::sqlite_provider_credentials::tests::` | private SQLite의 형식, CAS, 접근 권한. 실패하면 닫힌다 |
| `provider_http::tests::` | 외부 제공자 요청의 권한, 크기 제한, token 가림 |

세 계약은 시험 129개이고 Windows에서 합계 약 2초이다 (2026-12-24). 이름 앞의 `adapter::outbound::`은 생략했다.
`akra-services`는 이미 필수 계약인 `goals::tests::`와 `issue_timeline::tests::`를 쓴다.

이 최적화는 각 dev 단계의 검사 범위를 줄이는 정책이다. 변경하지 않은 모든 코드가 정상이라는
보장을 주장하지 않는다. `prerelease`에서는 전체 Rust workspace, 기능 조합, 세 OS, Desktop
E2E 및 실제 Linux validator 경계 검사를 유지한다. Linux validator는 full workflow의 필수
재사용 job으로 집계한다.

### Cargo 통합 시험 이관 (#3799)

변경 영향은 base와 head의 경로·의존성 합집합으로 계산하지만 실행은 head의
`package / kind / name / srcPath / requiredFeatures`로만 결정한다. 절대 경로와
Cargo package ID는 각 runner에서 다시 해석한다. checkout마다 다른 디렉터리나 OS가
계획을 바꾸지 않도록 상대 경로와 정렬한 목록을 사용한다. 실제 metadata가 계획과
다르거나, 같은 package에 동일 kind/name이 두 번 나오거나, 필수 계약을 찾지 못하면 실패한다.

- **dev PR**: PR base 정책으로 신규·변경·이관된 integration과 직접 검사 member의
  integration을 선별한다. `tests/` 아래 소유 target이 불명확한 입력은 해당 package의
  모든 integration으로 확장한다. 비표준 `[[test]]` 경로는 같은 디렉터리 및 하위 보조 파일
  변경도 선택한다. 같은 이름이라도 package와 feature 집합별로 분리하며 실행 파일의
  목록 조회와 시험 실행은 Cargo와 같은 각 package manifest 폴더에서 한다.
- **dev after-merge**: 기본 브랜치 정책으로 누적 범위의 소비자와 기존 필수 root 계약을
  추가한다. bootstrap은 diff가 비어도 신뢰 정책 checkout의 Cargo 목록과 비교하고
  현재 integration 전체 및 파일별 필수 계약을 검사한다. 두 단계 모두 Goal 정책과
  advance 변경에 형제 시험 두 묶음을 요구한다. 0건을 허용하도록 공통 필터를 풀지 않는다.
- **local / prerelease**: 로컬 `agent-plan.mjs`와 prerelease 전체 검사는 별도다.
  dev의 일반 integration은 Linux이며 Windows/macOS dev lane은 기존 native member의
  lib 계약을 유지한다. 전체 workspace, bin과 doctest, native의 feature 조합을 대체하지 않는다.
  ignored 목록은 대조에만 쓴다. [별도 확인 helper](ci-build-options.md)는 Linux 기본·
  macOS 전체 feature에서만 기존 방식으로 실행하며 Windows에서 요구하지 않는다.

이름·위치·소유자·필수 feature 변경이나 폐기 전에는 `scripts/ci-dev-policy.json`의
`integrationTransfers`에 정확한 이전/대체 selector인 `from`, `to`와 일대일
`cases: [{before, after, ignored}]` 및 `origin`을 별도 PR로 먼저 등록한다.
`origin`에는 원본 커밋 `sha`와 `tree` 전체 해시, Rust `host`, `profile: "test"`,
`defaultFeatures: true`를 명시한다. feature 목록은 각 selector의 `requiredFeatures`다.

등록된 이관이 선택된 경우에만 Linux Rust job이 자격 증명을 저장하지 않고 정책 checkout의
전체 이력을 받는다. 해당 커밋이 신뢰 정책의 조상이고 트리가 일치해야 한다. 별도 임시
worktree·target에서 원본의 selector와 설정을 대조하고 `cargo test --locked --no-run` 뒤
`--list`와 `--list --ignored`로 전체 목록을 구한다. 원본의 시험 본문은 실행하지 않지만
빌드 스크립트가 실행될 수 있어 후보가 지정한 커밋·명령은 받지 않는다. 조상, 트리, 구성,
목록 중 하나라도 확인하지 못하면 실패한다. 현재 등록은 0건으로 추가 이력·빌드가 없다.

이관 전 정책 등록을 점검할 때도 원본 전체 목록을 확인한다. 이관 검증에서는 고정 원본뿐
아니라 검증된 직전 first-parent의 동일 selector 전체 목록을 다시 확인한다. 두 트리가 같으면
빌드를 중복하지 않는다. 그사이 시험이나 ignored 상태가 바뀌면 매핑을 먼저 갱신해야 한다.
누적 after-merge 기준점이 직전 first-parent보다 오래됐거나 실제 원본을 확인하지 못하면
실패한다. 제품 시험은 실행 전에 거부한다.

아직 이관 전이를 보존하는 증거 규격은 없다. 원본이 사라진 상태의 bootstrap과 이관을 요구하는
후속 검사는 신뢰된 전이 증거 없이는 승인하지 않는다. 기존 이관 0건인 bootstrap은 그대로
동작한다. **이관 활성화는 별도 단계**다. PR base와 after-merge 기본 브랜치에 신뢰 정책을
넣고, 직전 원본·이관된 대상·정확한 트리를 묶은 전이 증거의 검증과 bootstrap 복구를 확인할
때까지 실제 시험을 옮기거나 이관을 등록하지 않는다. 기존 target에 합치면 관련 없는 시험이
더 있어도 된다. 대체 없는 삭제나 복수 대응은 거부한다. Git 유사도나 후보 브랜치가 새로 만든
정책 자체는 증거가 아니다.

재현: `node --test scripts/ci-dev-plan.test.mjs scripts/ci-dev-execution.test.mjs` 및
`node scripts/ci-dev-cargo-acceptance.mjs`. 후자는 오프라인 임시 workspace에서 root와
member의 동명 target·동명 시험, 상반된 ignored 상태, 서로 다른 상대 경로 파일,
비표준 경로, 필수 feature 및 별도 doctest를 실제 Cargo로 대조한다. 직전 기준에 ignored
시험이 추가되거나 누적 기준이 오래된 경우 및 원본 없는 bootstrap의 실패도 확인한다.
제품의 전체 목록이나
#2911의 동일 장비 cold/warm 빌드·시험·큐·runner 점유 측정을 대신하는 성능 수치는 아니다.

## 4. after-merge의 누적 기준선

현재 실행이 고정한 source를 H, 마지막 호환 성공 조상을 S라고 하면 변경 범위는 **S → H**다.
`github.event.before`만 비교해서는 안 된다. A에서 crate X를 바꾼 검사가 취소된 뒤 B에서
crate Y를 바꿨다면 B의 검사에는 X와 Y가 모두 들어가야 한다.

기준선은 동일 저장소·허용 workflow·정책 digest·실제 source/tree·완료 attempt·필수 job·결과
artifact를 대조한 성공만 사용한다. 실패, 취소, 일부 job의 성공, cache hit는 기준선이 아니다.
같은 SHA에 더 최신의 실패한 권위 attempt가 있으면 과거 성공을 재사용하지 않는다.
성공 조상이 없거나 정책이 바뀌거나 증거가 만료되면 after 단계 전체를 실행한다.
after-merge는 기본 브랜치인 `prerelease`에서 검사 정책을 읽는다. 새 선별 규칙은 이 브랜치로
승격한 뒤 after-merge에서 적용된다.

실행 시작, 무거운 검사 직전, 결과 봉인 시 현재 dev ref를 확인한다. 제품 소스는 실행 내내
고정 SHA를 checkout한다. 증거는 source/tree, 정책, 계획, baseline, run ID/attempt, 필요한
lane의 결과와 결합한다. artifact 보관 기간과 성공 증거의 유효 기간은 별개이며, 증거는 현재
정책과 유효 기간을 다시 확인한다.

## 5. main 자동 게시와 권한

게시 시점의 main을 M, 성공한 SHA를 H, 현재 dev를 D라고 하면 **M ≤ H ≤ D**의 조상 관계가
필요하다. H의 검사가 끝난 뒤 dev가 더 전진해도 H는 게시할 수 있다. 실행 중인 오래된 검사
취소와 이미 완성된 성공의 짧은 게시를 분리해 게시가 계속 굶는 상황을 피한다.

| 상태 | 처리 |
| --- | --- |
| main == H | 이미 게시됨, 성공 종료 |
| main이 H의 조상 | 검증된 H로 전진 |
| H가 main의 조상 | 늦게 도착한 결과 무시 |
| 이력 분기 | 자동 중단, 강제 덮어쓰기 금지 |
| API/전송 결과 불명확 | main 재조회 후 게시만 재시도 |

이 저장소에서 GitHub 기본 Actions App을 ruleset 예외로 등록하면 GitHub가 거절했다. 따라서
전용 write deploy key를 `main-confirm` environment secret으로 보관한다. 이 environment는
`prerelease` branch에서 실행되는 게시 job에만 허용한다. 키는 제품 검사 job에 제공하지 않는다.
GitHub API 조회는 읽기 전용 `GITHUB_TOKEN`을 사용한다.

게시기는 default branch의 제어 코드만 실행하고, artifact에서 받은 코드를 실행하지 않는다.
GitHub 실행·job·증거·이력 확인 후 bare 임시 Git 저장소에서 exact SHA 객체만 가져온다.
기대 main=M을 명시한 lease로 갱신한다. **lease 자체는 fast-forward 보장이 아니므로** 앞선
조상 관계 검사와 별도 서버 `non_fast_forward` 금지 규칙을 함께 적용한다. 예전 결과의 후퇴나
동시 갱신 덮어쓰기를 모두 거부한다. 새 merge/squash/rebase 커밋을 만들지 않는다.

main의 보호 규칙은 두 개다. `Main publisher only`는 쓰기를 deploy key로 제한하고,
`Main confirmed history`는 삭제·non-fast-forward 금지와 GitHub Actions 출처의
`Post-Merge Gate`를 요구한다. 게시 키는 뒤쪽 무결성 규칙을 우회하지 않는다. ruleset의
DeployKey 예외는 개별 키 ID가 아닌 저장소 deploy key 종류에 적용되므로 이 저장소에는
승인된 write deploy key를 하나만 유지한다. 재설정 도구도 이 조건을 확인한다.

dev에 병합된 workflow 및 제품 코드는 리뷰를 통과한 저장소 코드로 신뢰한다. 실행된 workflow의
blob도 감사 정보로 남기지만, default branch와 바이트가 같아야 한다고 강제하지는 않는다. 그
조건은 정상적인 CI 개선 PR이 main과 prerelease로 승격하지 못하는 순환 의존을 만들기 때문이다.
이 시스템은 저장소의 병합 권한자가 의도적으로 시험을 위조하는 상황까지 증명하는 별도 서명
체계는 아니다. 쓰기 권한이 있는 게시기가 제품 코드나 artifact 코드를 실행하지 않는 경계는
유지한다.

`workflow_run`의 `github.sha`는 검사 대상 SHA가 아니다. 원본 after run의 `head_sha`와
증거를 사용한다. 동일 H의 뒤늦은 재검증 실패나 정책 변경은 새 승격 자격을 보류하지만,
main을 자동으로 후퇴시키지는 않는다. 수정/revert를 dev의 새 커밋으로 검증해 앞으로 복구한다.

## 6. 실행 누락과 게시 실패 복구

보정기는 현재 dev SHA의 유효한 실행이 queued/running이면 추가 실행하지 않는다. 최신
완료가 코드 실패이면 반복 실행하지 않는다. 취소·실행 누락과 인프라 실패는 예약 artifact,
짧은 TTL, SHA별 제한된 복구 횟수로 다룬다. 모든 요청이 정확히 한 번만 발생한다고 가정하지
않고 중복을 억제한다. 정책·증거가 맞는 성공이 있으나 main 게시만 빠졌으면 검사 대신
`Confirm Main`을 다시 dispatch한다. 게시 복구도 원본 검증 run별 초기 실행과 자동 재시도를
합쳐 세 번으로 제한해 권한 오류가 반복 게시 루프를 만들지 않게 한다.

```bash
# 현재 dev의 누락 실행/게시 복구. 코드 실패를 무조건 재실행하지 않는다.
gh workflow run dev-ci-reconcile.yml --ref prerelease --repo RefinedStone/akra-desktop

# 원인을 해결했거나 명시적으로 같은 소스를 재검사할 때만 사용한다.
gh workflow run dev-after-merge.yml --ref dev --repo RefinedStone/akra-desktop

# 전체 검증된 성공 run의 게시만 재시도할 때 실제 run ID를 넣는다.
gh workflow run main-confirm.yml --ref prerelease --repo RefinedStone/akra-desktop -f run_id=실제_AFTER_RUN_ID
```

현재 dev의 SHA와 검사 계획이 같고 아래 변경을 포함한 정책이 `prerelease`에 적용되어
있으면 **Re-run failed jobs**로 실패한 작업만 다시 실행할 수 있다.

```bash
gh run rerun 실제_AFTER_RUN_ID --failed --repo RefinedStone/akra-desktop
```

취소된 작업 하나를 다시 실행할 때는 `gh run view 실제_AFTER_RUN_ID --json jobs`로
그 작업의 `databaseId`를 확인하고 `gh run rerun 실제_AFTER_RUN_ID --job 작업_ID`를 사용한다.

재실행하는 작업은 원래 계획 작업이 올린 계획을 사용한다. 최종 Gate는 같은 workflow run
안에서 각 작업의 최신 실행을 확인한다. 그 실행이 통과했고 원래 계획과 같은 SHA, 트리,
정책, 계획 해시를 보고한 경우에만 해당 실행의 결과 파일을 사용한다. 최종 증거에는
계획과 결과를 만든 GitHub job ID와 attempt를 기록한다. Main 게시기는 그 기록을 GitHub의
작업 이력과 다시 대조하고, 현재 attempt의 Gate와 workflow가 모두 통과한 경우에만 게시한다.

정책이 아직 적용되지 않았거나 원래 계획·보고서를 사용할 수 없으면 **Re-run all jobs**
또는 새 dispatch로 검증한다. 소스, 검증 기준 또는 계획이 바뀌었을 때도 이 경로를 사용한다.

`Dev PR Checks`도 **Re-run failed jobs**로 실패한 작업만 다시 실행할 수 있다. 각 작업은 자기 attempt를 job output으로
남긴다. `Dev Gate`는 그 attempt의 계획과 결과 파일을 읽고 같은 계획 해시를 요구한다.

주기 실행은 즉시성을 보장하지 않는 보정 수단이다. dev가 지속적으로 전진해 after 검사가
끝나지 못하면 병합을 잠시 멈추고 현재 HEAD 검사를 완료시킨다. 자동 merge 규칙을 무한 재시도나
모든 PR에 대한 임의 대기로 구현하지 않는다. dev와 main의 시간/커밋 간격, 취소 횟수, 큐 대기,
검사·빌드·캐시 시간을 관찰한 후 팀 운영 상한을 정한다.

## 7. prerelease 승격

```bash
# 현재의 확인된 main SHA를 고정한다.
gh workflow run promote-prerelease.yml --ref prerelease --repo RefinedStone/akra-desktop
```

승격기는 유효한 main 증거의 소스 P와 현재 prerelease base B를 고정한다. GitHub merge API로
B와 P를 한 번 결합한 후보 C를 만들고, P·B·C에 결속한 `promote/*` 브랜치로 PR을 연다.
P가 이미 B를 포함해 C=P인 경우도 허용한다. 그 외에는 C의 부모가 정확히 B와 P인지 확인한다.
전체 검사는 C의 실제 트리와 P의 after-merge 증거, 현재 PR의 base B를 함께 검사한다.
C.tree가 P.tree와 정확히 같아야 하므로 부모만 맞춘 임의 제품 변경을 후보에 끼울 수 없다.
prerelease에 독립 제품 변경이 생겼다면 먼저 dev로 흡수해 다시 검증해야 한다.

이 결합 단계는 두 번째 승격부터 발생하는 엄격한 base 검사 문제를 해결한다. 첫 승격의 merge
commit이 prerelease에만 있을 때, 다음 P 자체를 PR head로 삼으면 최신 prerelease를 포함하지
않아 strict 규칙에 막힌다. C를 고정하면 main의 exact SHA 원칙과 prerelease의 strict 검사를
모두 유지할 수 있다. main에 이 결합 커밋을 올리지는 않는다.

동시에 열린 승격 후보는 하나만 유지한다. main이 전진해도 진행 중인 C를 갱신하지 않는다.
전체 검사 처음과 마지막에 후보 SHA·승격 증거·현재 prerelease base를 다시 확인한다. base가
변하면 기존 C를 병합할 수 없으며, 새 base로 후보를 다시 만들고 전체 검사를 받아야 한다.
병합은 일반 merge commit을 사용해 이전 후보의 ancestry를 보존한다. 테스트용 merge SHA가
실제 최종 merge SHA와 같다고 가정하지 않는다.

GitHub의 기본 `GITHUB_TOKEN`으로 생성한 PR의 워크플로는 플랫폼 정책에 따라 실행 승인
대기로 생성될 수 있다. 이 경우 PR의 **Approve workflows to run**으로 전체 검사를 시작한다.
수동 dispatch 결과를 PR 필수 검사로 가장하지 않는다. 완전 무인 PR 실행이 필요해지면 별도의
repository 한정 GitHub App을 설치하는 방식으로 확장한다. 개인의 광범위한 토큰은 복사하지 않는다.

prerelease push는 full 시험을 다시 반복하지 않고 build-only cache warm을 수행한다.
dev 캐시는 after 검사의 일부로 생성하고 PR은 복원만 한다. 캐시는 성공 증거로 취급하지 않는다.

## 8. 개발 절차와 관리

새 feature는 `origin/dev`에서 분기하고 `--base dev`로 PR을 만든다. 저장소의
`.akra/config.toml`도 integration branch를 dev로 지정한다. 다른 저장소에 적용되는 Akra 제품의
내장 기본값까지 변경하지 않는다. local planner와 완료 worktree 정리 기본 기준도 origin/dev다.

현재 저장소 collaborator는 소유자 한 명이다. 작성자가 자기 PR을 승인할 수 없어 독립 승인
1명을 강제하면 모든 정상 PR이 막힌다. 기존 승인 수 0을 유지하면서 PR, 필수 Gate, 리뷰 대화
해결을 강제한다. 리뷰 및 지적 사항 대응은 완료한 뒤 병합한다. 독립 리뷰어가 추가되면
`scripts/ci-branch-rules.json`의 승인 수를 올린다.

```bash
# 현재 규칙과 적용할 규칙 확인
node scripts/configure-ci-branches.mjs

# 저장소 관리자만 실행. 정상 CI에는 관리자 권한을 주지 않는다.
node scripts/configure-ci-branches.mjs --apply
```

규칙 적용 도구는 저장소·default branch·사용자 identity·게시 environment·배포 branch 제한·
secret 존재·write deploy key 수를 확인한다. 브랜치 reset이나 force push 기능은 포함하지 않는다.
초기 정렬만 사용자 승인에 따라 수행하며, 이후 main/dev/prerelease는 정상 이력 보호를 따른다.

## 9. 근거 문서

- [GitHub Actions 동시 실행](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency)
- [취소 처리](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-cancellation)
- [workflow_run 및 dispatch 이벤트](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows)
- [GITHUB_TOKEN의 이벤트 생성 제약](https://docs.github.com/en/actions/concepts/security/github_token)
- [필수 검사 상태](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)
- [Ruleset API와 DeployKey 예외](https://docs.github.com/en/rest/repos/rules)
- [ruleset 규칙과 출처 제한](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets)
- [환경과 배포 branch 제한](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments)
- [git push의 명시적 lease](https://git-scm.com/docs/git-push)
- [Cargo check의 범위](https://doc.rust-lang.org/cargo/commands/cargo-check.html)
