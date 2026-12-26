# GitHub Actions의 단계별 검증과 공통 계획

관련 이슈: #2904, #2905, #2906, #2907, #2911.

## 현재 운영 계약

2026-12-01에 승인·병합한 [PR #3081](https://github.com/RefinedStone/akra-desktop/pull/3081)이
기존 selected matrix 중심의 운영 계획을 단계별 CI 정책으로 대체했다.
[전환 승인 기록](../validation/ci-branch-rollout-20261201.md)과
[브랜치·CI 계약](ci-branch-strategy.md)이 현재 운영 기준이다. 초기 브랜치 정렬 승인은
그때의 bootstrap에 한정되며, 이후 force push나 보호 규칙 우회를 허용하지 않는다.

| 단계 | 실행 범위 | 성공 기준 |
| --- | --- | --- |
| dev 대상 작은 PR | `ci-dev-plan.mjs`가 정한 pre 범위 | `Dev Gate` |
| dev push | 마지막 호환 성공 조상부터 고정 source까지의 누적 after 범위 | 현재 attempt의 `Post-Merge Gate`와 검증된 같은 run의 증거 |
| main 확인 | 성공한 after 증거의 exact SHA를 검증해 게시 | 별도 제품 재시험 없이 source·정책·이력 검증 |
| prerelease 승격 PR | 고정 후보의 전체 Rust/플랫폼/Node/Desktop/Linux validator 검사 | 전체 `CI Gate` |
| prerelease push | build-only cache warm | 캐시는 검증 성공 증거로 사용하지 않음 |

현재 `native-pr-checks.yml`은 `AKRA_CI_REQUESTED_SCOPE: full`을 지정한다.
진단용 `workflow_dispatch`에 `scope` 입력은 없다. 저장소에 남아 있는 selected matrix
생성·집계 코드는 현재 dev 단계의 진입점이 아니며, `scope=full`을 입력하는 과거 절차도
현재 실행 방법이 아니다. dev의 선택 범위는 `ci-dev-policy.json`에 따른 lane 계획이며,
여기서 말하는 단계 전체 범위는 prerelease의 전체 제품 검사와 구분한다.

Dev After-Merge의 **부분 재실행**은 [브랜치·CI 계약](ci-branch-strategy.md)에 따른다.
해당 정책이 기본 브랜치에 적용됐고 원래 계획과 보고서가 남아 있어야 한다.
같은 run 안에서 각 작업의 가장 최근 실행이 성공하고, 원래 SHA·트리·정책·계획 해시와 일치해야 하며
현재 attempt의 Gate도 통과해야 한다. 이 조건을 증명할 수 없거나 소스·계획이 바뀌면
**Re-run all jobs** 또는 새 dispatch로 검증한다. 게시만 실패했다면 검증을 반복하지 않고
원본 run의 게시만 재시도한다. 이는 아래 역사 기록의 selected matrix 재실행과 다르다.

## 실제 확인 범위와 남은 인수

[2026-12-07 증거 기록](../validation/ci-tiered-acceptance-20261207.md)은 두 실제 실행의
source/checkout·harness·run/attempt·계획·artifact를 구분해 연결한다.

- 고정 merge checkout의 native full 필수 job과 `CI Gate`가 성공했다.
- 별도 dev source의 누적 Rust lane은 31개 명령과 선택 시험 337/337개를 완료하고
  `Post-Merge Gate`에 집계됐다. 이 실행의 Node/Windows/macOS lane은 계획대로 생략됐다.
- 두 실행의 source는 서로 다르다. 현재 dev 전체 성공, 모든 OS/features의 시험 이름
  동일성, 같은 source의 full/selected 성능 비교를 증명하지 않는다.

#2907은 이 승인된 대체 정책과 실제 연결 증거에 맞춰 문서상 해결한다. 옛 selected
matrix의 모든 인수 조건을 통과했다는 뜻은 아니다.
#2906의 [Windows/POSIX 로컬 선택 실행 증거](../validation/ci-local-cargo-2906-receipt.md)는
독립 fixture에서 확인했다. [#2911의 같은 트리 대조](../validation/ci-paired-trees-2911.md)는
실제 Linux 선택 시험의 포함 관계를 확인했지만 통제된 성능 비교나 모든 OS의 전수 인수는 아니다.
로컬, PR, 병합 후와 승격의 성능은 [2026-12-25 판정](../validation/ci-verdict-2911.md)에서 각각 판정했다.
로컬 실행은 [local validation](ci-local-validation.md)을 따르며 현재 기본 base는 `origin/dev`다.

## 역사 기록: 2026-11-27 selected matrix 설계

아래는 #2907의 이전 구현과 당시 검증 한계를 보존한 기록이다. 아래에서 말하는
`scope=full` 입력, postmerge full, failed-row-only 재실행, Draft 상태, selected cache
producer 조건은 **당시 설계·관측**이며 현재 운영 지시나 현재 성공 증거로 사용하지 않는다.
기존 코드를 다시 활성화하거나 당시 제한을 해소했다고 주장하는 변경은 이 문서에 없다.

### 선택과 전체 검증

`CI Scope`는 Rust 변경에 대해 `ci-plan-inputs.mjs`로 실제 checkout과 base의 입력을 수집하고, `ci-impact-plan.mjs`의 같은 계획을 사용한다. 문서와 Node만 바뀐 경로는 기존 가벼운 분류를 유지한다. PR의 계획은 임의 branch 최신 HEAD가 아니라 GitHub가 checkout한 정확한 merge SHA를 가리킨다.

`ci-workflow-plan.mjs`는 계획을 package/target/OS/features/profile/target triple 행으로 확장한다. library, binary, integration harness와 library doctest를 구분한다. 기본 조건은 Linux x64, Windows x64, macOS ARM64와 default/all features, test profile이다.

다음 중 하나면 기존 전체 Rust/portable 검증으로 돌아간다.

- 공통 계획이 full을 요구하는 root consumer, 공통 계약, manifest/lockfile/toolchain, 등록하지 않은 입력이나 불완전한 graph
- postmerge push 또는 수동으로 지정한 scope
- 테스트 harness로 컴파일 범위를 증명할 수 없는 compile-only target
- required-features 대상, 지원하지 않는 target나 계약의 기능/격리 조건, custom target triple
- 필수 contract가 대응하는 실행 행을 찾지 못함
- 선택할 Rust 행이 없거나 Actions matrix의 256개 한도를 초과함

현재 root 앱이 issue-core/native/verification의 consumer인 변경은 계속 full이다. crate 분리만으로 전체 앱 consumer 시험을 생략하지 않는다. 이 변경 자체가 현재 모든 PR의 job 수나 postmerge 대기시간을 줄였다는 뜻은 아니다.

### 실행과 결과 판정

Scope는 원본 계획과 matrix를 artifact로 저장한다. worker는 이 파일을 다시 계산해 검증하고, 지정한 행만 실행한다. package·target 선택은 #2905의 Cargo JSON executable 식별을 사용한다. 격리가 필요한 계약을 먼저 별도 process로 실행한 다음, 해당 시험을 정확하게 제외한 나머지 harness 시험을 실행한다. doctest는 별도 행에서 같은 package·features·profile·target triple로 실행한다.

각 worker는 시작과 완료 때 실제 HEAD와 clean checkout을 확인한다. Git에서 ignored된 등록 입력도 허용하지 않아 clean status 밖의 파일이 컴파일 입력을 바꿀 수 없게 한다. Windows는 기존에 신뢰 검사에 사용하던 사전 설치 Node를 유지한다.

`Selected Rust Results`는 다음을 모두 만족해야 성공한다.

1. matrix job 자체의 결과가 success이다.
2. 계획한 모든 행의 결과가 정확히 하나씩 존재한다.
3. 결과의 SHA, plan hash, matrix hash, package, manifest, target, OS, architecture, features, profile, target triple이 계획과 같다.
4. 각 행의 상태가 success이며 exit code가 0이다.

빠짐, 중복, 예상하지 않은 결과, 실패, 취소, skip, 다른 SHA나 설정의 결과는 거부한다. artifact directory를 합치지 않아 같은 이름의 결과 파일이 서로 덮어쓰여 중복 검사가 사라지는 것도 막는다. 선택 검증 중에도 workspace boundary, formatting, Clippy와 전역 architecture 계약은 실행한다.

기존 required context 이름인 `Fast Gate`, `CI Gate`, `Post-Merge Gate`는 그대로다. `CI Gate`는 full일 때 기존 Rust/portable 결과를, selective일 때 위의 정확한 결과 집계를 요구한다. `Fast Gate`의 기존 admission 범위와 Ruleset/bypass 설정은 바꾸지 않는다.

### 같은 계획의 실패 작업 재실행

Scope artifact의 실제 이름을 job output으로 전달한다. 실패한 작업만 재실행해 Scope가 다시 실행되지 않아도 원래 immutable 계획을 사용한다. 행 결과 artifact는 workflow run ID와 row ID를 이름으로 사용하며, 재실행한 행이 자신의 이전 결과만 교체한다. 이전에 성공한 행은 source SHA와 두 hash가 같을 때만 집계에 포함된다. 새로운 코드나 계획의 성공 결과로 승격하지 않는다.

### 캐시와 계측

기존 `ci-cache.mjs`가 OS/architecture/toolchain/manifest/lock/features/profile/target 조건을 구분한다. 선택 PR job은 복원만 하고 캐시를 저장하지 않는다. 신뢰된 full push가 기존 저장 정책을 유지한다. Linux 선택 행의 explicit target cache는 기존 implicit-host cache와 구분되고, Windows/macOS default-feature cache도 기존 all-feature producer와 구분된다. 현재 이 namespace를 채우는 신뢰된 producer가 없으므로 해당 target cache가 반복해서 cold일 수 있다. registry cache는 공유한다. 호환하지 않는 cache를 hit로 만들기 위해 key 조건을 낮추지 않는다. producer 추가나 실행 조건 정렬은 #2866/#2911의 남은 성능 인수다.

계약의 부분 진행 기록과 Cargo timing artifact는 실패 시에도 업로드한다. 필수 행 결과가 생성되지 못하면 결과 업로드와 집계가 실패한다. 기존 60분 native 제한과 각 전체 job의 제한 시간을 늘리지 않는다.

### 전체 경로로 복귀

workflow_dispatch의 `scope=full`은 선택 행을 사용하지 않고 기존 전체 경로를 실행한다. push/postmerge도 현재 full이다. 로컬은 `node scripts/agent-plan.mjs --run --full` 또는 기존 native gate의 Full 경로를 사용한다. postmerge 선택 전환은 #2911의 최종 SHA 인수 이후 별도로 판단한다.

### 현재 확인 범위

실제 Git fixture와 Node 정책 시험으로 선택 행 생성, compile-only 누락 반례, 필수 계약, 모든 결과 조건, 실패/취소/누락/중복, artifact 구조 및 source 변경 거절을 확인했다. workflow YAML을 파싱하고 기존 gate 정책 시험을 함께 실행했다.

2026-11-27의 최종 로컬 확인에서 공통 planner·collector·로컬 실행기·기존 CI scope·새 matrix 검사를 함께 실행해 **110개 통과, 실패·취소·skip 0개**를 확인했다. 이 중 matrix/결과 집계 회귀는 16개다.

```text
node --test scripts/agent-plan.test.mjs scripts/ci-plan-inputs.test.mjs scripts/ci-impact-plan.test.mjs scripts/ci-scope.test.mjs scripts/ci-workflow-plan.test.mjs
```

Windows tunnel 중단 후 이 연결 코드는 임시 실행 환경에서 작성했다. 실제 Actions의 새로운 선택 matrix 실행, Windows/macOS 실행과 전체 통합 SHA 성공은 아직 인수하지 않았다. 현재 PR은 이 제한을 명시하는 Draft로 제공하며, #2911의 전체 성능 인수 완료로 계산하지 않는다.

### Cache integration

This workflow builds on the verified input timestamp policy in PR #2935 (#2866). The selected matrix restores compatible caches, clears old diagnostics, prepares only byte-identical source timestamps, and records both restored and completed cache metrics. It never seals or saves PR target caches. Existing trusted full-job writers retain their sealed-input requirement.

Cache namespaces remain separated by implicit/explicit target and feature set. Linux selected explicit-target rows and portable default-feature rows currently have no equivalent trusted full-job target-cache producer; they can be cold even when the registry cache is warm. This is a remaining measurement/producer-alignment item, not evidence of a warm selected cache.
