# CI 품질 도구 측정 계약

관련: Epic [#3092](https://github.com/RefinedStone/codex-exec-loop/issues/3092),
공통 계약 [#3094](https://github.com/RefinedStone/codex-exec-loop/issues/3094).
시간 집계는 [CI 성능 계측과 비교](ci-performance.md)의 `distribution()` 과 `summarize` 를 그대로 쓴다.

이 문서는 공통 계약만 정한다. 도구 도입은 각 하위 이슈(#3095~#3106)의 PR 에서 한다.
아직 실측 결과가 없으므로 어떤 도구의 도입 효과도 주장하지 않는다.

## 구성

| 파일 | 역할 |
|---|---|
| `scripts/ci-quality-policy.json` | 신뢰 정책. 도구별 mode(`disabled`/`advisory`/`enforced`), 배치, 버전·고정값, 제한 시간, 출력 등급, 종료 코드, 승인 기록. 예산과 실험 상한 |
| `scripts/ci-quality-bench.mjs` | 정책 검증, 도구 실행 기록, dispatch 검증, observation 생성, A/B 쌍 비교, Markdown 요약 |
| `.github/workflows/quality-benchmark.yml` | 수동 dispatch 측정 workflow. 필수 체크가 아니고 어떤 gate 에도 들어가지 않는다 |

## 정책 규칙

- 모든 도구는 `disabled` 로 시작한다. `disabled` 도구는 실행하지 않는다.
- `advisory` 또는 `enforced` 로 바꾸려면 다음이 모두 있어야 한다. 하나라도 없으면 정책 검증이 실패한다.
  - 승인 기록 `approval: { by, date, reference }`
  - `version` 과 `pin` (`sha256:<64 hex>` checksum 또는 40자 commit SHA)
  - 양수 `timeoutSeconds`
  - 서로 겹치지 않는 `exitCodes.clean` 과 `exitCodes.findings`
- `version`, `pin`, `exitCodes` 는 각 도구 PR 에서 그 도구의 공식 문서로 정한다. 지금 값은 모두 `null` 이다.
- 예산(`budgets`)과 실험 상한(`experiment`)은 `status: "proposed"` 다. baseline 측정 뒤 소유자가 승인하면 고정한다. 승인 없이 완화하지 않는다.

## 실행 상태 모델

`run` 명령은 도구 한 번의 실행을 서로 독립인 네 필드로 기록한다.

| 필드 | 값 | 뜻 |
|---|---|---|
| `execution` | `completed` / `failed` / `timeout` / `cancelled` / `disabled` | 도구가 끝까지 실행되었는가 |
| `findings` | `none` / `present` / `unknown` | 정책 위반을 찾았는가. 실행이 완료되지 않으면 항상 `unknown` |
| `coverage` | `unverified` / `unknown` | 검사 범위가 완전한가. 도구 PR 이 검증 방법을 추가하기 전에는 `unverified` |
| `publish` | `not-attempted` (이후 도구 PR 에서 `succeeded` / `failed`) | 결과 게시(SARIF 등)가 성공했는가 |

- 종료 코드가 `clean` 에도 `findings` 에도 없으면 `failed` 다. 깨끗한 결과로 보지 않는다.
- 도구는 자기 프로세스 그룹에서 실행한다. 제한 시간이나 취소 때 SIGTERM 을 보내고, 5초 뒤에도 남으면 SIGKILL 을 보낸다.
  도구가 끝나면 남은 하위 프로세스도 종료한다. 남은 하위 프로세스가 측정 시간을 늘리지 않는다.
- finding 이 0개라고 해서 실행이 실패한 경우까지 clean 으로 보지 않는다.
- `advisory` 도구에서 finding 이 나와도 step 은 실패하지 않는다. 도구 실행 실패는 숨기지 않고 step 을 실패시킨다.

## 출력 보호

- `output: "public"` 도구의 stdout/stderr 는 Actions 로그로 전달한다.
- `output: "sensitive"` 도구(Gitleaks 등)의 출력은 **어디에도 쓰지 않는다**. 바이트 수만 기록한다.
  spawn 오류도 메시지가 아니라 오류 코드만 남긴다.
- 정제된 결과 형식은 각 도구 PR 이 정한다. raw output, secret, 환경 덤프를 artifact 에 저장하지 않는다.

## A/B 쌍 비교

observation 한 개는 한쪽 실행이다. 같은 `pairId` 의 A 와 B 가 한 쌍이다.

- 두 쪽의 `binding` 이 모두 같아야 한다: `sourceSha`, `sourceTree`, `baseSha`, `harnessRevision`,
  `policyDigest`, `runnerImage`, `runnerImageVersion`, `architecture`, `toolchain`. 하나라도 다르면 비교를 거부한다.
- scenario, cache cohort, tool 도 같아야 한다.
- `cold` 쌍은 양쪽이 각각 새 cache namespace 를 써야 한다. `warm` 쌍은 미리 준비한 같은 namespace 를 쓴다.
- `order` 는 `AB` 또는 `BA` 이고, 양쪽이 같아야 한다. 쌍마다 번갈아 실행한다.
- A 에도 B 와 같은 `tool` 을 준다. 다르면 같은 쌍으로 보지 않는다.
- 한쪽 observation 만 있으면 다른 쪽을 `missing` 으로 기록한다. 비교를 멈추지 않는다.
- cold 와 warm 은 섞어서 집계하지 않는다.
- 실패, 취소, 시간 초과, skip, 누락 쌍은 분모에 남기고 따로 센다. 0초로 바꾸지 않는다.
- B 에 대상 도구의 실행 기록이 없으면(도구 step 누락, 다른 정책의 기록) `missing` 이다. 0초 성공으로 보지 않는다.
- 결과에는 쌍별 차이(raw), 중앙값, nearest-rank p90, 최댓값을 함께 둔다. 표본이 10개 미만이면
  `smallSample` 로 표시한다 (n=5 의 p90 은 최댓값이다). baseline 이 0 이면 상대 변화는 `null` 이다.
- 완료된 쌍이 `experiment.minimumPairs` 보다 적으면 `insufficient` 로 표시한다.
- 예산 판정은 쌍별 차이의 p90 을 `max(seconds, ratio × baseline p90)` 와 비교한다. 표본이 없으면 `insufficient` 다.
  그룹의 `insufficient` 표시는 따로 확인한다. 쌍이 모자라면 `within` 이어도 판정하지 않는다.

## 측정 workflow

`Quality Benchmark` 는 `workflow_dispatch` 로만 실행한다.

1. dispatch ref 를 `harness/` 로 checkout 한다. 이 정책과 스크립트가 신뢰 기준이다.
   dispatch 한 브랜치의 정책이므로, 도구 PR 브랜치에서 dispatch 하면 그 브랜치의 정책이 기준이 된다.
   `harnessRevision` 이 binding 에 들어가므로 한 쌍은 같은 dispatch ref 에서 실행해야 한다.
2. 입력을 신뢰 정책으로 검증한다: 40자 SHA, 정책에 있는 scenario, pair ID 형식, B 는 정책이 켠 도구만.
3. 측정할 source 를 `source/` 로 따로 checkout 한다 (credential 보존 없음).
4. 도구 step 은 각 도구 PR 이 추가한다. 지금은 모든 도구가 `disabled` 라서 A 만 실행할 수 있다.
5. `artifacts/ci-quality/` (observation 과 `runs.jsonl` 상태 기록)를 artifact 로 7일 보존한다.
   앞 step 이 실패해도 observation 을 기록한다. 이 두 파일에는 도구 출력이 들어가지 않는다.

- 권한은 `contents: read` 뿐이다. 동시 실행은 1개다 (`concurrency: quality-benchmark`).
  GitHub 은 같은 group 에 대기 실행을 1개만 둔다. 실행 중에 두 개를 연달아 dispatch 하면 먼저 대기하던 실행이 취소된다.
- `binding.toolchain` 은 Rust 도구 PR 이 `BENCH_TOOLCHAIN` 을 설정하기 전까지 `none` 이다.
- `workflow_dispatch` 는 workflow 파일이 기본 브랜치(`prerelease`)에 있어야 실행할 수 있다.
  이 파일이 승격된 뒤에 첫 pilot 을 실행한다.
- 기존 gate 시간은 이 workflow 가 아니라 실제 `Dev PR Checks` / `Native PR Checks` 실행을 `summarize` 로 집계한다.

```bash
# 기존 gate 집계: Dev Gate, CI Gate(기본), gate 없는 workflow
node scripts/ci-performance.mjs summarize run.json jobs.json summary.json "Dev Gate"
node scripts/ci-performance.mjs summarize run.json jobs.json summary.json
node scripts/ci-performance.mjs summarize run.json jobs.json summary.json --no-gate

# observation 들을 JSON 배열로 모은 뒤 비교
node scripts/ci-quality-bench.mjs compare observations.json comparison.json summary.md
```

## 아직 하지 않은 것

- 실제 pilot 실행과 baseline 수치. 이 workflow 가 기본 브랜치에 도달한 뒤 실행한다.
- 예산과 실험 상한의 소유자 승인.
- 도구별 실행 step, 정제된 결과 형식, 결과 게시.
