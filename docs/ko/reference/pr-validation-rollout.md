# PR 검증 운영 전환 및 롤백 Runbook

[English](../../reference/pr-validation-rollout.md)

이 문서는 post-merge 관찰, Planning Queue 복구, 승인된 `dev → 확인된 main → prerelease`
정책을 설명합니다. 단계별 정책은 2026년 12월 1일 승인·적용됐으며,
[PR #3081](https://github.com/RefinedStone/akra-desktop/pull/3081)과
[전환 기록](../../validation/ci-branch-rollout-20261201.md)에 근거가 있습니다.
이 문서는 그 결정을 기록하며 새로운 Ruleset 변경 권한을 부여하지 않습니다.

## Runtime mode

저장소 로컬 설정 `akra.prValidationMode`는 다음 값만 허용합니다.

| Mode | Provider 관찰 | 새 Queue admission | 영속 history |
| --- | --- | --- | --- |
| `off` | 중지 | 차단 | 보존 |
| `observe` | 활성 | 차단 | 보존·갱신 |
| `remediate` | 활성 | typed actionable finding만 허용 | 보존·갱신 |

값이 없으면 `observe`가 기본입니다. Canonical repository에서 원하는 값을 설정합니다.
예를 들어 새 remediation admission을 보류하려면 다음을 사용합니다.

```text
git config --local akra.prValidationMode observe
```

**설정은 매 poll이나 Admin 요청 때가 아니라 소유 서비스 조립 시 읽습니다.**
[Production composition](../../../src/composition/production.rs)은 scheduler와 Admin query/command
서비스에 사용할 값을 각각 읽습니다. 값을 바꾼 뒤 이 저장소의 두 composition을 소유한 process를
정상 종료·재시작해 둘 다 다시 조립해야 합니다. Admin 화면 새로고침이나 별도 Admin 서버만의
재시작은 기존 scheduler 설정을 바꾸지 않습니다.

두 소유 process가 원하는 저장소 설정으로 다시 시작했는지 확인한 뒤 새 Admin Validation
Rail/board snapshot을 조회합니다. 다음 값이 의도한 mode와 일치해야 합니다.

| `schedulerMode` | `rollout.stage` | `rollout.observationEnabled` | `rollout.queueAdmissionEnabled` |
| --- | --- | --- | --- |
| `off` | `off` | `false` | `false` |
| `observe` | `shadow` | `true` | `false` |
| `remediate` | `remediation` | `true` | `true` |

이 [Admin 필드](../../../crates/ports/src/application/port/inbound/pr_validation_query_port.rs)는 query 서비스가
조립 때 읽은 mode의 projection입니다. 이것만으로 별도 scheduler의 재시작이나 provider polling
정상을 증명할 수 없으므로 scheduler 재시작도 확인합니다. 기존 Queue 작업과 영속 history는
보존되며, 이 설정은 GitHub branch protection을 변경하지 않습니다.

## 현재 CI 계약

| 단계 | 필수 증거 | admission/결과 |
| --- | --- | --- |
| Feature PR → `dev` | 현재 PR의 `Dev PR Checks` / `Dev Gate` | 선별된 사전 검사; 보류한 검사는 계획에 기록 |
| `dev` 병합 후 | 고정 source SHA의 `Dev After-Merge` / `Post-Merge Gate` | 마지막 호환 성공 조상부터 누적 검사; 새 dev HEAD는 이전 진행 중 검사를 취소 |
| 확인된 `main` | 성공한 after-merge run과 결속된 증거, publisher 검사 | 새 merge/rebase commit 없이 검증된 exact SHA 게시; 실패·취소 시 마지막 확인 main 보존 |
| 고정 `promote/*` 후보 → `prerelease` | main source P, prerelease base B, 후보 C에 결속된 전체 `Native PR Checks` / `CI Gate` | 리뷰한 고정 후보 병합; prerelease push는 build cache만 준비 |

`Dev Gate` 성공은 전체 플랫폼·E2E 검증 완료를 뜻하지 않습니다. 전체 검증은 승격 단계에
유지됩니다. 현재 4개 Ruleset 중 `Fast Gate`를 필수로 요구하는 규칙은 없습니다.
누적 기준선, 최신 attempt, exact-SHA 게시와 승격 계약은
[브랜치 전략](../../reference/ci-branch-strategy.md)을 따릅니다.
Default branch와 태그 배포 기준은 `prerelease`로 유지됩니다.

PR 검증은 병합된 커밋의 workflow 파일에 `Post-Merge Gate`가 있을 때만 이 gate를 요구합니다. gate가 없는
저장소에서는 관찰한 check와 workflow run이 결과를 정합니다.

## 현재 Ruleset과 결정 기록

[공개 API readback](../../validation/artifacts/ci-policy-readback-2026-12-07/rulesets.json)은
**2026-12-07 12:07:41 KST**(03:07:41 UTC)에 `RefinedStone/akra-desktop`,
repository ID `1201646585`, source commit `b242f4a28f53d1ebce9138defbc2d871929db841`를
기준으로 수집했습니다. 4개 Ruleset 전체와 세 브랜치의 effective rules를 포함합니다.
각 GET의 관측 자료이며 원자적인 정책 transaction이나 설정 apply 기록은 아닙니다.

| Ruleset | 범위 | 필수 context / strict 최신 base 검사 | merge/update 제한 | bypass |
| --- | --- | --- | --- | --- |
| `28448247` Protect dev integration | `refs/heads/dev` | `Dev Gate` / `false` | PR; squash 또는 rebase | 없음 |
| `28447395` Main publisher only | `refs/heads/main` | 이 Ruleset에는 status 규칙 없음 | update 제한 | `DeployKey`, `actor_id: null`, `always` |
| `28448248` Main confirmed history | `refs/heads/main` | `Post-Merge Gate` / `false` | 삭제·non-fast-forward 금지 | 없음 |
| `20411125` Protect prerelease delivery | `refs/heads/prerelease` | `CI Gate` / `true` | PR; merge commit만 허용 | `RepositoryRole/5`, `pull_request` |

4개 모두 active branch Ruleset이며 ref 제외 항목은 없습니다. 필수 status는 모두 GitHub Actions
App `15368`에 결속되고 `do_not_enforce_on_create: false`입니다. Dev와 prerelease도 삭제와
non-fast-forward를 금지합니다. 두 PR 규칙은 review thread 해결과 stale review 폐기를 요구하며
필수 승인 수는 0입니다. 나머지 API parameter도 readback에 그대로 보존했습니다.

Main publisher 예외는 개별 key ID가 아닌 저장소 write deploy-key 종류에 적용됩니다.
승인된 배포는 write deploy key 하나를 `main-confirm` environment에만 보관하며, 이 키는 별도
main history/status Ruleset을 우회하지 않습니다. Prerelease의 `RepositoryRole/5` 예외는
`pull_request` 모드에 한정됩니다. 어느 예외도 일상적인 bypass 허가는 아니며 승인된 정책을
복원할 때 branch별 actor 범위를 유지합니다.

[11월 29일 Fast Gate-only 제안](../../plan/fast-gate-transition-proposal.md)과 당시 no-go
측정은 역사 자료입니다. 12월 1일 승인된 대안은 단계별 검증으로 이를 대체했으며, 옛 Fast-only
성능 기준을 달성했다는 뜻은 아닙니다. 전환 기록의 일회성 초기 브랜치 정렬도 영구적인
force-push 권한이 아닙니다.

## 증거 수집

현재 정책에서는 PR/head와 `Dev Gate`, 권위 있는 after-merge run ID/attempt, exact source/tree
SHA, policy digest, plan, baseline, 필수 lane 결과와 `dev-after-evidence` artifact를 기록합니다.
Publisher 결과와 확인된 main SHA를 연결합니다. 승격은 P/B/C 결속, 후보 tree 검사와 전체
`CI Gate` 결과도 보존합니다. [브랜치 전략](../../reference/ci-branch-strategy.md)의 복구
절차를 따르며 서로 다른 attempt의 artifact를 섞거나 진단 dispatch를 PR 필수 검사로 세지 않습니다.

[기존 수집기](../../../scripts/pr-validation-rollout-evidence.mjs)는 PR과 push run을
**동일한 workflow**에서 조회하고, 기본값이 `native-pr-checks.yml`과 `prerelease`이며, 병합된
PR마다 해당 push run을 연결합니다. 이는 현재 단계별 pipeline과 다른 과거 계약입니다.
`--base dev`나 `--workflow`만 바꿔서는 분리된 workflow, 누적 기준선, 취소된 중간 HEAD를
검증할 수 없습니다. 이 수집기로 현재 정책을 인증하거나 August artifact를 덮어쓰지 않습니다.
새 성능·준비 상태를 보고하려면 단계별 source/run/attempt 결속을 처리하는 수집기가 필요합니다.

이번 Ruleset readback은 정책 상태만 확인합니다. 새로운 runtime mode 변경, canary 실행,
7일/30개 PR 관측 기간 또는 p50/p95 개선을 측정한 자료가 아닙니다.

## Canary 정책

- Production 성공 canary는 일반적인 리뷰 완료 dev PR을 exact dev source SHA의 성공한
  `Post-Merge Gate`까지 추적하고, 해당 SHA가 main에 게시됐는지 확인합니다.
  Prerelease 승격은 고정 후보의 전체 `CI Gate`도 필요합니다.
- 실패 canary는 application/Admin debug harness 또는 폐기 가능한 test repository에서 수행합니다.
  의도적으로 실패하는 canary를 production dev나 prerelease에 병합하지 않습니다.
- 해당 runtime rollout evidence가 `ready_for_remediate`일 때만 `remediate`를 선택한 뒤
  위 절차대로 두 소유 process를 재시작·확인합니다. 과거 수집기의 readiness는 현재 단계별
  CI 정책의 새로운 증거가 아닙니다.
- 이후 required context나 bypass actor 변경에는 별도의 명시적 승인이 필요합니다.

## Rollback

1. CI 정책 사고를 판단하는 동안 새 merge와 promotion을 보류합니다. 마지막 확인 main과
   관련 source/run/attempt 증거를 보존합니다.
2. Remediation admission을 중지해야 하면 `akra.prValidationMode`를 `observe`로 설정하고,
   scheduler와 Admin query/command 소유 process를 정상 재시작한 뒤
   `observe / shadow / true / false`를 확인합니다. 두 소유 서비스가 다시 조립되기 전에는
   설정만으로 기존 runtime이 중지되지 않습니다. Provider 관찰도 중지하려면 `off`를 설정하고
   재시작 후 `off / off / false / false`를 확인합니다.
3. 기존 remediation task는 일반 Planning Queue 작업입니다. Typed application workflow로
   취소하거나 acknowledge하고 validation record, finding, correlation을 보존합니다.
4. 승인된 정책을 복원할 때는 위 branch별 계약을 따릅니다. Dev는 bypass 없는 `Dev Gate`,
   main은 publisher 제한과 bypass 없는 `Post-Merge Gate` history 보호, prerelease는 strict
   `CI Gate`·merge-only PR·기존 PR-mode actor를 유지합니다. 재개 전에 Ruleset과 effective
   branch rules를 다시 조회합니다. 이 runbook은 새 actor, protection 해제, force-push 예외를
   허가하지 않습니다.
5. 제품·workflow 결함은 dev 대상 fix/revert PR의 새 SHA를 검증하고 정상 경로로 승격해 복구합니다.
   Main을 강제로 후퇴시키지 않습니다. Active record가 settle되거나 명시적으로 acknowledge될
   때까지 versioned expected context를 보존합니다.

## 과거 전환 증거와 후속 승인

8월 전환 증거는
[`post-merge-validation-rollout-2026-08-10`](../../validation/artifacts/post-merge-validation-rollout-2026-08-10/README.md),
읽기 전용 승인 패키지는
[`admin-pr-validation-approval-package-2026-08-11`](../../validation/artifacts/admin-pr-validation-approval-package-2026-08-11/README.md)에
있습니다. 이 패키지는 **당시** prerelease의 `CI Gate`와 bypass 0건을 기록했습니다.
Protection write는 없었으며 projected-only 9개 PR과 actual stable Fast Gate 1개를 분리했습니다.
이 관측을 보존하되 현재 Ruleset이나 새 성능 표본으로 해석하지 않습니다.

후속 정책 제안에는 날짜가 있는 현재 정책 readback, 해당 gate 지연과 after-merge 실패·취소
측정, exact-SHA canary, runtime false actionable·duplicate·stale·lease·phase·quota 자료,
명시적인 rollback·actor 결정을 함께 제시합니다. 폐기된 Fast-only 제안의 수용 기준을 12월 1일
전환이나 이번 문서 갱신에서 달성한 측정 결과로 표시하지 않습니다.
