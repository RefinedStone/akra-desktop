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
- `benchmark: false` 는 `Quality Benchmark` 에 B 모드 후보 step 이 없는 도구(자기 workflow 에서만 실행)를 뜻한다.
  `validate-dispatch` 는 이런 도구의 B 모드를 거부한다. 시험이 활성 도구마다 B step 과 이 값이 맞는지 확인한다.
- `version`, `pin`, `exitCodes` 는 각 도구 PR 에서 그 도구의 공식 문서로 정한다. 지금 값은 모두 `null` 이다.
- 예산(`budgets`)과 실험 상한(`experiment`)은 `status: "proposed"` 다. baseline 측정 뒤 소유자가 승인하면 고정한다. 승인 없이 완화하지 않는다.

## 실행 상태 모델

`run` 명령은 도구 한 번의 실행을 서로 독립인 네 필드로 기록한다.

| 필드 | 값 | 뜻 |
|---|---|---|
| `execution` | `completed` / `failed` / `timeout` / `cancelled` / `disabled` | 도구가 끝까지 실행되었는가 |
| `findings` | `none` / `present` / `unknown` | 정책 위반을 찾았는가. 실행이 완료되지 않으면 항상 `unknown` |
| `coverage` | `unverified` / `complete` / `partial` / `offline` / `unknown` | 검사 범위가 완전한가. 도구 PR 이 검증 방법을 추가하기 전에는 `unverified`. `partial`/`unknown` 은 benchmark 에서 성공으로 보지 않는다. `offline` 은 온라인 audit 를 실행하지 않은 정상 범위다 |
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

## A/B/C 쌍 비교

observation 한 개는 한쪽 실행이다. 같은 `pairId` 안에서 A/B 또는 A/C만 비교한다.
A는 같은 선택과 실행 조건을 선언하되 후보를 호출하지 않는 기준선이다. A의 후보 시간 0초는
기존 `Dev Gate`의 전체 실행 시간이 0초라는 뜻이 아니다.

- `AB`/`BA`는 A와 단일 도구 B, `AC`/`CA`는 A와 고정 조합 C만 허용한다.
  한 쌍의 양쪽에 같은 `tool` 또는 같은 `candidate_set`을 지정한다. 두 입력을 함께 주거나
  B/C, A/B/C를 한 쌍에 섞으면 거절한다.
- 단일 B는 actionlint, cargo-deny, gitleaks, jscpd, sbom, zizmor를 지원한다.
  C는 신뢰 정책의 `experiment.candidateSets`만 사용한다.
  `static-candidates-v1`은 actionlint → gitleaks → jscpd → zizmor,
  `fast-candidates-v1`은 actionlint → cargo-deny → gitleaks → jscpd → zizmor 순서다.
  임의 명령, URL, CSV 목록을 실행 입력으로 받지 않는다. 나머지 6종의 `benchmark: false`는 유지한다.
- 두 쪽의 source SHA/tree, base SHA, harness revision, policy digest, runner image/version,
  architecture, 실제 Node toolchain과 source lockfile identity가 같아야 한다.
  선택된 도구의 version/archive pin, dependency pin, wrapper/config bytes, 고정 실행 인자,
  외부 입력 기대값도 selection/context digest로 묶는다. 하나라도 다르면 같은 비교 조건이 아니다.
- cold는 run/attempt/side별 새 bin, Cargo home, output을 사용한다. OS cache나 runner에
  미리 설치된 toolchain까지 비어 있다는 뜻은 아니다. 검증된 공유 cache 복원이 없으므로
  warm dispatch와 비교는 계속 거절한다. namespace 문자열만으로 warm 복원을 증명하지 않는다.
- 새 측정 계약은 version 3이다. 기존 version 2 A/B 기록과 수치, 실패 분모는 역사 자료로
  유지하지만 v2/v3를 같은 쌍이나 집계 그룹에 섞지 않는다. v2 C는 지원하지 않는다.
- 실행 결과와 `comparisonEligible`은 별도다. 성공한 실행도 외부 입력이 unknown이거나
  기록이 불완전하면 유효 비교 쌍에 포함하지 않는다. 실패·취소·시간 초과·차단·누락은
  분모에 남기고 실제 시간을 보존한다. 실행하지 않은 시간을 성공한 0초로 만들지 않는다.
- B/C는 같은 순차 runner의 단일 monotonic 구간에서 설치, 후보 전용 history fetch,
  DB 준비, 검사와 그 사이 overhead를 측정한다. C 시간을 개별 B의 합이나 p90 합으로 만들지 않는다.
  첫 단계 실패 후 나머지는 `not-started`다. 강제 종료로 최종 receipt가 없으면 관측 시각으로
  종료 시간을 보충하지 않는다.
- 원본 `runs.jsonl`은 수정하지 않는다. 각 phase의 append byte/line 범위, 최종 파일의
  SHA-256/크기와 run/attempt를 결속하고 observer가 원본을 다시 읽는다. 각 후보의 terminal scan
  기록은 정확히 하나여야 하며, 추가·중복·누락·다른 source/policy/tool/version 기록을 걸러서 숨기지 않는다.
  Gitleaks의 scan 외 self-test/예외 실패 기록도 보존한다.
- 정상 coverage는 각 도구의 고정 검사 범위와 같아야 한다. zizmor의 `offline`, SBOM의
  `source-inventory`, 나머지 지원 도구의 `complete`를 서로 바꾸지 않고 원본 의미로 보존한다.
  `source-inventory`는 release archive/runtime SBOM을 증명하지 않는다.
- 완료 쌍은 양쪽 실행 성공, 비교 적격성, 동일한 binding을 모두 요구한다. 표본이
  `experiment.minimumPairs` 미만이면 `insufficient`다. 쌍별 차이, 중앙값,
  nearest-rank p90, 최댓값을 함께 보고하며 n < 10은 `smallSample`이다.
  기준선이 0이면 상대 변화는 `null`이다. p90 예산 내 결과라도 표본 부족이면 최종 판정하지 않는다.

### 시스템 Git 경로

공통 측정의 Git 조회, runner의 history fetch, cargo-deny의 Git 조회와 advisory DB 준비 및
Gitleaks/jscpd/cargo-mutants wrapper의 직접 Git 호출은
PATH 검색 대신 Linux/macOS의 `/usr/bin/git`, Windows의 `C:/Program Files/Git/cmd/git.exe`를 사용한다.
고정 경로와 부모가 실제 일반 파일/디렉터리인지, symbolic link나 다른 위치로 연결되지 않는지 확인한다.
Unix에서는 root 소유와 group/other 쓰기 권한이 없는지도 확인한다. Windows는 고정 Program Files
설치 경계를 사용하며 별도의 ACL 검증을 수행하지 않는다. 다른 위치의 설치나 확인할 수 없는
시스템 Git은 도구 실패로 처리한다.
직접 조회와 Gitleaks/jscpd/cargo-mutants child 모두 상속된 `GIT_*` 환경 변수를
대소문자 구분 없이 제거해 다른 저장소·worktree·Git config로의 우회를 막는다.
scanner 내부의 추가 실행 파일 탐색은 각 도구의 동작 및 runner PATH에 의존하므로,
직접 Git 경로 검사만으로 모든 scanner 하위 프로세스의 바이너리 신뢰성을 보증하지 않는다.

### cargo-deny 외부 입력

benchmark는 정책의 full RustSec revision을 자체 Cargo home에 준비하고 검사 전후 revision,
clean 상태와 기존 7일 freshness를 확인한다. 미지정 일반 cargo-deny workflow는 기존 latest
동작을 유지한다. 고정 revision이 오래되면 실패하며 freshness 예외로 우회하지 않는다.

현재 `cargoDenySnapshot.registryIdentity`는 `null`이다. RustSec revision만 같아도 registry/index와
yanked 입력이 같다고 볼 수 없다. 따라서 cargo-deny B와 fast 조합 C는 실제 실행/시간을
보존하되 `registry-snapshot-unknown`, `comparisonEligible: false`로 남기며 complete pair나
KEEP의 증거로 올리지 않는다. A는 기대 snapshot을 선언할 뿐 실제 DB/index는 `not-run`이다.
static 조합은 외부 DB/index가 `not-applicable`이므로 나머지 동일성 조건을 충족하면 비교할 수 있다.

## 측정 workflow

`Quality Benchmark`는 Linux x64의 `workflow_dispatch` 전용이다. required check나 gate가 아니다.
첫 호스팅 실행의 소스 SHA, 결과 표와 재현 입력은 [#3094 측정 기록](../validation/ci-quality-benchmark-pilot-3094.md)에 있다.

1. dispatch ref를 `harness/`로 checkout하고 Node를 준비한다. 해당 revision의 정책과 고정 wrapper가
   신뢰 기준이다. measured source와 harness revision을 서로 다른 값으로 기록한다.
2. 후보 설치 전에 요청·정책·전체 selection을 검증하고, 같은 workflow의 Actions 이력을 읽는다.
   모든 attempt와 exact-attempt jobs를 bounded GET/pagination으로 수집한다. 오래전에 생성된 run의
   최근 retry도 포함한다. 실패·취소·timeout·차단된 실행도 rolling 24시간 회계에 남긴다.
3. 현재 attempt는 횟수 1회와 whole-job timeout 45분을 한 번 예약한다. 기존 제안 상한
   20회/120 runner분/동시 실행 1개를 늘리지 않는다. 다른 active/queued/pending 실행,
   불완전·충돌 이력, 읽기 실패나 한도 도달은 `blocked`이며 후보 호출은 0회다.
   현재 run/inventory를 다시 읽어 발견 가능한 변경도 검사한다.
4. admission이 성공했을 때만 exact source SHA를 `source/`에 checkout한다
   (credential 보존 없음). 실제 tree와 lockfile을 읽어 selection/context에 결속한 뒤
   A/B/C 공통 runner를 실행한다. source identity는 실행 전후 확인한다.
5. 앞 단계가 실패해도 observation을 기록하고 admission, runner receipt, 원본 `runs.jsonl`을
   artifact로 7일 보존한다. admission 차단은 skipped/이유와 candidate metrics `null`로 남는다.
   누락된 v3 receipt를 예전 wall timer 방식으로 대체하지 않는다. 새 receipt에는 token,
   raw scanner 출력이나 GitHub 오류 본문을 기록하지 않는다.

권한은 `contents: read`, 측정 job의 `actions: read`다. `GH_TOKEN`은 admission step에만
전달한다. 후보 runner에 인증 토큰을 전달하지 않는다. 동시 실행 group은 `quality-benchmark`,
`cancel-in-progress: false`이며 다음 side는 현재 실행이 **완료된 뒤** dispatch한다.
대기 중인 다른 실행도 admission을 막는다.

이 admission은 관측한 workflow 이력에 대한 사전 검사다. runner bootstrap과 거절 자체의 비용은
이미 발생하며, API 반영 지연·삭제된 이력·구형 harness·외부 관리자의 실행을 원자적으로 통제하지 못한다.
45분 timeout도 post-job/취소/실제 청구 비용의 수학적 상한은 아니다. 계정 전체 예산 제한이나
CAS 예약으로 표시하지 않는다. 예산 수치와 KEEP/REMOVE 정책은 계속 proposed다.

`workflow_dispatch`는 해당 workflow가 기본 브랜치에 등록되어 있어야 한다. 실제 pilot 전에는 등록 상태와
선택한 harness SHA를 확인한다. 기존 gate 시간은 별도로 실제 `Dev PR Checks` /
`Native PR Checks` 기록을 집계한다.

```bash
# 기존 gate 집계: Dev Gate, CI Gate(기본), gate 없는 workflow
node scripts/ci-performance.mjs summarize run.json jobs.json summary.json "Dev Gate"
node scripts/ci-performance.mjs summarize run.json jobs.json summary.json
node scripts/ci-performance.mjs summarize run.json jobs.json summary.json --no-gate

# observation들을 JSON 배열로 모은 뒤 A/B 비교
node scripts/ci-quality-bench.mjs compare observations.json comparison.json summary.md

# 같은 조건의 A/C 비교
node scripts/ci-quality-bench.mjs compare observations.json comparison.json summary.md --modes A,C
```

## actionlint (#3098, advisory)

workflow 의 문법, 표현식, `needs`/output 연결, action 입력, 그리고 `bash`/`sh` run step 의 shell 을 정적으로 검사한다.
기존 계약 시험(`ci-dev-workflows.test.mjs` 등)은 그대로 둔다. actionlint 는 실행 시점의 SHA, 권한, artifact 계약을 증명하지 않는다.

- 도구: actionlint 1.7.12 와 ShellCheck 0.11.0. 둘 다 정책 파일의 sha256 으로 고정한 Linux x64 release 를 받는다.
  checksum 이 다르면 압축을 풀기 전에 실패한다.
- 실행: `Quality Fast` workflow. 워크플로, 로컬 action, actionlint 설정, CI 품질 스크립트 및
  워크플로에 등록된 Cargo·도구 체인 파일이 바뀐 PR에서 실행한다. 매주 월요일에도 전체를 검사한다.
- 신뢰 기준: harness 와 정책은 base commit 에서 가져온다. PR head 는 lint 입력으로만 읽고 실행하지 않는다.
  base 에 harness 가 아직 없으면 notice 만 남기고 건너뛴다.
  - 한계: `pull_request` 는 PR 쪽 workflow 파일을 실행한다. 그래서 PR 이 `quality-fast.yml` 자체를 고치면 이 경계를 바꿀 수 있다.
    권한은 read 뿐이고 secret 이 없으므로, 영향은 그 PR 이 자기 advisory 결과를 바꾸는 것까지다.
    이 검사의 결과를 PR 차단에 쓰려면(enforced) 먼저 이 한계를 해결해야 한다.
  - actionlint 에는 빈 신뢰 설정 파일(`-config-file`)을 준다. 검사 대상 트리의 `.github/actionlint.yaml` 로 finding 을 숨길 수 없다.
  - 검사 대상 목록은 symbolic link 를 따라가지 않는다.
  - actionlint 의 stderr 는 줄마다 `actionlint stderr:` 를 앞에 붙여 출력한다. stderr 로 workflow 명령(`::add-mask::` 등)을 실행할 수 없다.
- 순서: 설치 → fixture 자체 시험 → 저장소 검사.
  - 자체 시험은 격리된 fixture 를 쓴다: 없는 `needs`, 잘못된 표현식, 잘못된 event, 정의되지 않은 output, shell quoting.
    각각 정해진 종류(`job-needs`, `expression`, `events`, `expression`, `shellcheck`)의 finding 이 나와야 하고,
    정상 fixture(output 연결, bash/pwsh matrix)는 깨끗해야 한다. 하나라도 어긋나면 도구 실패다.
- 결과:
  - finding 은 GitHub warning annotation 으로 표시한다. advisory 라서 step 을 실패시키지 않는다.
  - 도구 실행 실패, JSON 이 아닌 출력, 고정 버전 ShellCheck 를 실행하지 못한 경우는 step 을 실패시킨다.
    ShellCheck 가 없으면 coverage 는 `partial` 이다. actionlint 통과를 ShellCheck 실행 증거로 보지 않는다.
  - `pwsh`/`cmd` step 은 ShellCheck 대상이 아니다. standalone 스크립트(`scripts/*.sh`)도 이 검사 범위가 아니다.
  - pyflakes 연동은 끈다 (`-pyflakes=`).
  - 기록의 `commit` 은 실제로 검사한 commit 이다 (PR head 또는 benchmark 의 `source_sha`).
  - benchmark 에서 coverage 가 `partial`/`unknown` 인 실행은 observation 결과가 `failure` 다. 비교 가능한 성공으로 보지 않는다.
- 2026-12-02 기준선 (dev `f111bbd80`, 로컬 실행): 12개 파일, ShellCheck finding 5개.
  `release-native-assets.yml` SC2129(style) 1개, `sonar-quality.yml` SC2016(info) 4개. 다른 종류의 finding 은 없다.
- 2026-12-08 기준선 정리: 위 5개가 PR 마다 반복되어 신규 finding 을 가렸다. 그래서 기준선을 0개로 만든다.
  - SC2129: `GITHUB_OUTPUT` 쓰기 5줄을 한 `{ ...; } >>` 그룹으로 묶는다. 출력 내용은 같다.
  - SC2016: 작은따옴표 안의 backtick 은 Markdown code span 이고 command substitution 이 아니다.
    그 step 의 script 에만 이유와 함께 `# shellcheck disable=SC2016` 을 둔다. 다른 step 과 다른 rule 은 그대로 검사한다.
  - inline `shellcheck disable` 은 PR 이 넣을 수 있는 예외이다. 리뷰에서 이유를 확인한다.
- 측정: Quality Benchmark 의 B 모드에서 actionlint 설치·검사를 모두 wall time 에 포함한다. 개별 run 기록의 seconds 는 검사 시간이다.
- 운영 판정 (2026-12-11): **고정 바이너리 다운로드를 사용하는 advisory를 유지한다.**
  동일 이미지의 cold A/B 다섯 쌍에서 B 작업 전체 p90은 33초였다. 45초 예산 안이었다.
  운영 PR 여섯 건은 전체 ShellCheck 검사까지 완료했다. 작업 전체는 13~16초였고 지적은 0건이었다.
  격리 자체 시험에서 잘못된 작업 연결, 식, 이벤트, 출력 및 shell 인용을 검출했다.
  zizmor와 기존 Dev Gate 계약 시험은 각자의 검사 항목을 계속 확인한다.
  [비교 기록](../validation/ci-quality-benchmark-pilot-3094.md#actionlint와-shellcheck-cold-반복-측정-3098) ·
  [운영 표본](https://github.com/RefinedStone/akra-desktop/issues/3098)
- 공유 캐시 도입은 종료한다. 별도 저장소의 반복 실험 다섯 쌍에서 캐시 복원과 검사의 p90은
  3.815초였고 작업 전체 p90은 17초였다. 해당 작업에 적용한 warm 예산은 15초였다.
  같은 러너 이미지 표본은 세 쌍이었다. 현재 운영 다운로드 경로에는 공유 캐시가 없다.
  필요하면 신뢰 기준 브랜치의 정책에서 actionlint 모드를 `disabled`로 바꿔 설치와 검사를 중지한다.
  [캐시 복원 기록](../validation/ci-quality-benchmark-pilot-3094.md#github-공유-캐시-복원-시험-3098)

## zizmor (#3097, advisory, offline)

workflow 의 보안 문제를 정적으로 검사한다: 신뢰할 수 없는 값의 `run` 삽입, `pull_request_target`/`workflow_run` 신뢰 경계,
과도한 권한, 고정하지 않은 action ref, checkout credential 보존, cache poisoning 등. actionlint 는 correctness, zizmor 는 보안이다.

- 도구: zizmor 1.32.0. 정책 파일의 sha256 으로 고정한 Linux x64 release 를 받는다.
  최신 v1.33.1 은 2026-11-22 에 나와서 아직 2주가 안 되었으므로, 한 달 전에 나온 v1.32.0 을 쓴다.
- 실행: `Quality Fast` 의 별도 job. actionlint 와 같은 paths filter 와 주간 일정을 쓴다.
  job 이 따로라서 한 도구가 실패해도 다른 도구는 실행되고, 시간과 상태를 따로 기록한다.
- 실행 옵션 (`ZIZMOR_ARGS`):
  - `--offline`: 네트워크와 token 을 쓰지 않는다. 실행 환경에서 GitHub token 변수도 지운다.
    온라인 전용 audit 는 실행하지 않으므로 coverage 는 `complete` 가 아니라 `offline` 이다.
  - `--no-config`, `--no-ignores`: 검사 대상 트리의 zizmor 설정 파일과 `# zizmor: ignore[...]` 주석을 적용하지 않는다.
    PR 이 자기 경고를 숨길 수 없다.
  - `--strict-collection`: 읽을 수 없는 workflow 를 경고만 남기고 건너뛰지 않고, 도구 실패로 처리한다.
- 순서: 설치 → fixture 자체 시험 → 저장소 검사.
  - 자체 시험: `excessive-permissions`, `unpinned-uses`, `template-injection`, `artipacked`, `dangerous-triggers` 를 각각 찾아야 한다.
    `artipacked` fixture 에는 인라인 ignore 주석이 있다. 그래도 찾아야 한다.
    `unpinned-uses` fixture 에는 그 rule 을 끄는 `.github/zizmor.yml` 이 있다. `--no-config` 때문에 그래도 찾아야 한다.
    정상 fixture(SHA 고정, 최소 권한, credential 보존 없음, env 로 전달한 입력)는 깨끗해야 한다.
    깨진 YAML 은 정상 workflow 와 함께 넣는다. 그래도 도구 실패여야 한다 (`--strict-collection` 확인).
- 결과: finding 은 warning annotation 이다. advisory 라서 step 을 실패시키지 않는다. 도구 실패와 JSON 이 아닌 출력은 실패시킨다.
  종료 코드와 JSON finding 개수가 서로 맞지 않으면(예: exit 13 인데 `[]`) 도구 실패로 처리한다.
  기록에는 rule, severity, confidence, 파일, 줄만 남기고 파일 내용(snippet)은 남기지 않는다.
  stderr 는 줄마다 접두어를 붙인다. runner 는 CR 하나도 줄 끝으로 보므로 CR, LF, CRLF 모두에서 줄을 나눈다 (actionlint 도 같다).
- SARIF 게시는 하지 않는다. code scanning 게시는 CodeQL(#3095) 과 함께 신뢰 job 에서 검토한다.
- 예외(rule + 위치 + 이유 + 만료) 관리는 아직 없다. advisory 라서 필요 없고, enforced 로 바꾸기 전에 추가한다.
- 2026-12-02 기준선 (actionlint 브랜치 `9dd1e3103`, 로컬 실행, 13개 파일): finding 12개.
  | rule | 수 | severity | 위치 |
  |---|---:|---|---|
  | `cache-poisoning` | 6 | High (confidence Low) | `prerelease-cache-warm.yml` 3, `release-native-assets.yml` 3. `setup-node` 의 package manager cache |
  | `dangerous-triggers` | 2 | High | `dev-ci-reconcile.yml`, `main-confirm.yml` 의 `workflow_run` |
  | `template-injection` | 3 | Informational | `release-native-assets.yml` |
  | `self-repository` | 1 | Low | `native-pr-checks.yml` |
  - `workflow_run` 은 dev → main 확인 흐름의 설계다. 경고를 없애려고 publisher 흐름을 바꾸지 않는다.
    각 finding 의 실제 위험은 별도로 검토한다.

### zizmor 인수 검증 (2026-12-10)

`dev@903b2c0434c2d07514fe6a9e838c07f86e09aea1`의 워크플로 20개를 zizmor 1.32.0으로 오프라인에서 검사했다.
규칙, 심각도, 신뢰도, 파일과 줄 번호로 비교한 9개 결과가 GitHub의 #3374 검사와 일치했다.
[GitHub 검사](https://github.com/RefinedStone/akra-desktop/actions/runs/48466820095/job/148880826824) · [결과 기록](https://github.com/RefinedStone/akra-desktop/actions/runs/48466820095/artifacts/16363576980)

| 규칙 | 수 | 현재 동작 확인 |
| --- | ---: | --- |
| `cache-poisoning` | 6 | 배포 및 prerelease 캐시 준비 작업의 `setup-node` 호출이다. 이 호출에는 `cache` 입력이 없다. 체크아웃한 루트 manifest에 npm 캐시를 자동으로 켜는 `packageManager`나 `devEngines.packageManager`도 없다. prerelease의 Rust 캐시 복원·저장은 별도 단계에서 실행한다. [고정된 setup-node의 캐시 계약](https://github.com/actions/setup-node/blob/949feb2413d6458794dcd2491c4babbbce0c15c1/README.md#caching-global-packages-data) |
| `dangerous-triggers` | 2 | `Confirm Main`과 `Dev CI Reconcile`은 기본 브랜치의 정책을 체크아웃한다. 게시 단계는 검증 실행과 성공 증거를 확인하고, 복구 단계는 정책에서 계산한 예약을 사용한다. 트리거는 게시·복구 경계의 리뷰 항목으로 기록한다. |
| `self-repository` | 1 | `native-pr-checks.yml`의 Linux 검증 호출은 작업 단계의 로컬 액션이 아니라 job 수준 재사용 워크플로다. 상대 경로는 호출자와 같은 커밋의 워크플로를 가리킨다. [GitHub 재사용 워크플로 계약](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows) |

CodeQL Actions 분석 `2365397521`의 PR #3435 병합 트리와 위 `dev` 커밋은 `.github/workflows` 파일 20개의 경로와 blob ID가 각각 같았다.
그 Actions 분석의 결과 수는 0이다. 이 표본에서 같은 위치에 겹친 경고는 없었다. [CodeQL 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48557837354) · [분석 기록](https://api.github.com/repos/RefinedStone/akra-desktop/code-scanning/analyses/2365397521)

Ubuntu 24.04.2 x64 WSL2에서 같은 워크플로 트리와 정책으로 cold·warm 각 5쌍을 실행했다. 각 조건은 AB 3쌍과 BA 2쌍으로 구성했다.
A는 같은 워크플로 목록을 읽었다. B는 자체 시험과 오프라인 스캔을 실행했고 cold에서는 바이너리를 매번 새로 설치했다.

| 조건 | B 작업 중앙값 / p90 | 설치 p90 | 자체 시험 p90 | 스캔 p90 |
| --- | ---: | ---: | ---: | ---: |
| cold | 0.660 / 0.694초 | 0.327초 | 0.286초 | 0.093초 |
| warm | 0.341 / 0.342초 | 설치 재사용 | 0.260초 | 0.083초 |

5개 양성 fixture는 각각 규칙을 검출했다. 정상 fixture는 0건이었고 깨진 YAML은 범위 오류로 실패했다. Node 계약 시험 9개가 통과했다.
기존 GitHub job은 설치와 checkout을 포함해 15초였다. 문서 전용 #3436에는 zizmor 검사가 생성되지 않았다. [문서 PR 검사](https://github.com/RefinedStone/akra-desktop/pull/3436/checks)

zizmor를 오프라인 자문 검사로 유지한다(KEEP). 워크플로 변경 때 빠르게 정책과 신뢰 경계를 검토할 위치를 찾고, CodeQL Actions는 기존 분석을 맡는다. 통합 비용 비교는 #3107에서 추적한다.

## Dependency Review (#3100, advisory)

- 상태: `advisory`. 필수 체크가 아니고, finding 이 있어도 PR 을 막지 않는다. 소유자 승인 2026-12-03.
- workflow: `.github/workflows/quality-dependency-review.yml`. `dev`, `prerelease` 대상 PR 에서 manifest/lockfile
  (`Cargo.lock`, `**/Cargo.toml`, `**/package.json`, `**/package-lock.json`), workflow 와 local action(Actions 참조),
  `scripts/ci-quality-*` 가 바뀔 때 실행한다.
- 도구: `actions/dependency-review-action` v5.0.1, commit `bbc44d14a204704ccc493733616cd1e93a0321ec` 로 고정한다.
  정책 파일의 `pin` 과 workflow 의 `uses:` 가 같은지 시험이 확인한다.
- 신뢰 경계: 정책과 기록 스크립트는 base commit 에서 읽는다. PR head 는 checkout 하지 않는다. action 은 API 로
  정확한 base SHA 와 head SHA 사이의 dependency graph diff 만 읽는다. 설정은 workflow 안에 직접 쓴다.
  PR 이 설정 파일로 정책을 바꿀 수 없다. 권한은 `contents: read` 뿐이고, PR 댓글은 쓰지 않는다
  (`comment-summary-in-pr: never`). 결과는 job summary 와 artifact 에만 남는다.
- 설정: `warn-only: true`, `vulnerability-check`, `license-check`, `retry-on-snapshot-warnings` (최대 120초).
  - 수집 범위와 강제 기준을 나눈다. `warn-only` 에서 action 은 모든 severity(`low` 이상)를 보고한다. 이것이 수집 범위이다.
  - 강제 기준은 정책의 `failOnSeverity`(`high`)이다. workflow 의 `fail-on-severity` 와 같아야 하고, 시험이 확인한다.
  - 기록의 `blocking` 은 enforced 모드에서 실패할 항목 수이다: 기준 이상 advisory, `forbidden` 라이선스, 금지 패키지.
    `unresolved`, `unlicensed` 라이선스는 finding 이지만 blocking 이 아니다. advisory 모드에서는 어떤 finding 도 step 을 실패시키지 않는다.
- 결과 해석 (`scripts/ci-quality-dependency-review.mjs record`):
  - `invalid-license-changes` 는 `{ forbidden, unresolved, unlicensed }` 객체이다 (v5.0.0). 세 분류를 따로 센다.
  - 출력 모양이 다르거나(JSON 아님, 배열/객체·원소·중첩 취약점/라이선스 분류가 잘못됨), 변경이 있는데 취약점/라이선스 출력이 없으면 도구 실패이다.
    유효한 다른 출력과 원소는 보존하고 `coverage: unknown`으로 기록한다. 집계는 관측된 항목에 한정하며 전체 건수로 해석하지 않는다.
    알 수 없는 severity는 `unknown`으로 남기고, 유효한 severity와 GHSA가 아닌 입력을 완전한 관측으로 인정하지 않는다.
  - v5.0.0 은 `warn-only` 에서도 `unresolved` 라이선스가 있으면 step 을 실패시킨다. 출력이 모두 있고 `unresolved` 가 1개 이상이면
    `execution: completed`, `coverage: unverified` 로 기록한다. 다른 실패 원인을 배제할 수 없어서 `complete` 로 두지 않는다.
  - 그 밖의 step 실패, 취소, 건너뜀(API 오류, rate limit, 403/404, graph 없음)은 도구 실패이다. 기록 step 이 실패한다.
    이미 받은 finding 은 버리지 않고 기록에 남긴다.
  - step 이 성공해도 finding 수가 0 일 때만 `findings: none` 이다.
  - 변경 보고가 없거나, `comment-content` 출력이 없거나(출력 크기 제한), snapshot 경고가 있으면 `coverage: unverified` 이다.
  - 각 dependency identity에는 API의 `change_type`, `manifest`, `ecosystem`, `name`, `version`, `package_url`, `scope`,
    `source_repository_url`을 남긴다. `results.changes`는 원래 행 순서와 중복을 보존하며, advisory·license·denied 결과에도 같은 식별 필드를 붙인다.
    GHSA, severity, 라이선스와 기존 finding·분류별·blocking 집계는 그대로 유지한다.
  - 안전한 `version`이 `git+https://...#<40자리 hex>`이면 별도 `gitDeclaration: { source: "version", repository, commit }`에
    **선언된** Git 식별자를 기록한다. upstream이나 라이선스를 검증했다는 뜻이 아니다. API의 null source·license를 이 선언이나 MIT로 대체하지 않는다.
    semver·symbolic/short ref의 Git commit은 미확정으로 남고, versionless PURL에 version을 합성하지 않는다.
  - 식별 문자열은 UTF-8 4,096 bytes 이내의 정상 Unicode만 보존하며 제어문자를 거절한다. 값을 자르거나 정규화하지 않는다.
    저장소 HTTP(S) URL의 userinfo·query·fragment와 안전하게 검증할 수 없는 URL 형식은 공개하지 않는다.
    PURL은 별도 문법으로 검사해 정상 qualifier·subpath의 원문을 보존한다. 내부 URL의 userinfo·query와 credential qualifier는 거절하며,
    중첩 URL과 Git revision도 원문을 바꾸지 않는 최대 3단계 percent decoding으로 검사한다. 잘못된 인코딩이나 그보다 깊은 인코딩은 추정하지 않는다.
    미지원·잘못된 형식은 해당 필드만 null과 고정된 `identityIssues` 사유로 남긴다. 모든 PURL 형식을 지원하거나 임의 문자열의 비밀을 제거하는 도구는 아니다.
  - 잘못된 식별 필드가 있어도 원래 행과 finding·license bucket·blocking 수를 버리지 않는다. `identityPartial: true`로 표시하고
    기존 `coverage: complete`만 `unverified`로 낮춘다. 필수 identity(change_type, manifest, ecosystem, name, version) 누락은 부분 식별로 남기며 정상 선택 필드 null·누락·미확정 Git pin은 이 검증 실패와 구분한다.
    JSON·URL 오류나 미지원 action outcome은 고정된 오류만 기록하며 원문·파서 오류 메시지를 공개하지 않는다.
- 라이선스 예외: `allow-dependencies-licenses: pkg:npm/akra-tunnel-core` 하나만 둔다.
  - 이 패키지는 자기 저장소의 MIT git 의존성(`desktop/package.json`)이다. dependency graph 는 git version 의 라이선스를 비워 둔다.
    그래서 pin 을 올릴 때마다 `unlicensed` 로 보고되었다 (2026-12-04 이후 48 run 중 20 run, 그 run 들의 유일한 finding).
  - action 은 type 과 이름으로 맞춘다 (version 무관). 같은 이름의 npm registry 패키지도 라이선스 검사에서 빠진다.
    취약점 검사는 그대로 적용된다. 시험이 이 목록이 정확히 한 항목인지 확인한다.
- 예외: `allow-ghsas` 는 쓰지 않는다. 기존 npm audit 예외(`scripts/npm-audit-exceptions.json`, 만료일 있음)는 그대로이다.
  같은 advisory 가 이 PR 을 건드리면 warning 으로 보인다. enforced 로 바꾸기 전에 만료일이 있는 예외 목록과 동기화한다.
- cargo-deny(#3096)는 전체 graph, Dependency Review 는 PR 이 새로 넣거나 바꾼 의존성만 본다.
- 실행 예산은 warm p90 45초, cold p90 90초다. API 응답과 snapshot 재시도를 포함한다.

### 실제 Cargo 변경 검증 (2026-12-10)

#3371의 Dependency Review 5.0.1 실행은 기준 `ec09e9a5e1a4603a38129c0bd74fbec620010703`과
PR head `a42f2d239ca52045096459fcc0a5d93f816d320d`를 비교했다. 이 실행의 `runs.jsonl`을 받아
두 커밋에서 읽은 TOML과 대조했다. `Cargo.lock`은 `source`가 있는 패키지의 이름과 버전으로 비교했고,
`crates/issue-core/Cargo.toml`은 직접 의존성 이름으로 비교했다. [실제 실행 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48465715585/job/148877085493)

| 파일 | 추가 | 제거 | 누락 또는 초과 |
| --- | ---: | ---: | ---: |
| `Cargo.lock` | 9 | 2 | 0 |
| `crates/issue-core/Cargo.toml` | 1 | 1 | 0 |

`serde-saphyr`는 manifest와 lockfile 양쪽에서 별개 행으로 추가됐다. `serde_yaml_ng`도 양쪽에서 제거됐고
`unsafe-libyaml` 제거는 lockfile에 기록됐다. 관측 범위는 `complete`, 식별자 부분 누락은 `false`, 발견과 차단은 각각 0건이었다.
GitHub job은 13초였고 그중 pinned action 단계는 2초였다. 단일 기존 실행의 시간이며 이 대조에 Rust 빌드나 새 CI는 필요하지 않았다.


```sh
gh run download 48465715585 -p 'quality-dependency-review-*'
git show 'ec09e9a5e1a4603a38129c0bd74fbec620010703:Cargo.lock'
git show 'a42f2d239ca52045096459fcc0a5d93f816d320d:Cargo.lock'
```

### 반복 측정과 채택 결정

2026년 12월 10일 KST, [수동 A/B 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48571950406)은 같은 Ubuntu 24.04 x64 이미지 `20261129.29.1`, Node `22.23.5`, 하네스 `6bad0912f1e7c90c5a76d5bc635ac5e3bacb2446`를 사용했다. 정책 digest는 `sha256:e0e4f1ffdc7a4ea3057ddf0ad56112f7e7791187e40421fe9d6dae1ff92f08ac`였다.

- npm은 #3342의 `53cab710fb5a40a157e43f5026c1b36f88a280a0`에서 `626a518df0deb7ed9f4604a71a985c61c9f47fae`까지 비교했다. Cargo는 위 #3371의 base와 head를 사용했다.
- 다섯 러너에서 A는 도구를 호출하지 않았다. B는 각 변경을 첫 호출과 같은 러너의 반복 호출로 두 번 검사했다. A와 B의 배치는 AB 3회, BA 2회였다. 공유 캐시를 사용하지 않았으므로 warm은 같은 러너의 반복 호출이다.
- 영수증 20건은 모두 `complete`였고 식별자 누락과 차단은 0건이었다. npm은 추가 1건, 제거 1건이었다. Cargo는 manifest와 lockfile을 합쳐 추가 10건, 제거 3건이었다. PR 댓글과 Rust 빌드는 각각 0회였다.

| 표본 | npm 첫/반복 action | Cargo 첫/반복 action | 기록 업로드 | 전체 job |
| --- | ---: | ---: | ---: | ---: |
| [1 AB](https://github.com/RefinedStone/akra-desktop/actions/runs/48571950406/job/149242073188) | 1 / 1초 | 3 / 1초 | 1초 | 17초 |
| [2 BA](https://github.com/RefinedStone/akra-desktop/actions/runs/48571950406/job/149242072777) | 1 / 1초 | 1 / 0초 | 1초 | 26초 |
| [3 AB](https://github.com/RefinedStone/akra-desktop/actions/runs/48571950406/job/149242073403) | 1 / 1초 | 1 / 0초 | 2초 | 31초 |
| [4 BA](https://github.com/RefinedStone/akra-desktop/actions/runs/48571950406/job/149242073410) | 1 / 0초 | 2 / 1초 | 1초 | 14초 |
| [5 AB](https://github.com/RefinedStone/akra-desktop/actions/runs/48571950406/job/149242073394) | 0 / 1초 | 1 / 0초 | 2초 | 27초 |

GitHub 단계 시각은 초 단위다. p90은 다섯 표본의 최대다. 첫 검사만의 p90은 npm 1초와 Cargo 3초였다. 반복 검사는 둘 다 1초였다. checkout, Node 설정, 검사 4회, 기록과 업로드를 포함한 job p90은 31초였다. 시험은 러너 115초와 artifact 19,820바이트를 사용했다. warm 45초와 cold 90초 예산 안이다. 이 소스들에는 snapshot 재시도가 없었다.

일반 Desktop 변경 #3435와 문서 변경 #3373에는 Dependency Review job이 없었고 Dev Gate가 통과했다. 직접 API 조회에서도 두 base/head의 의존성 차이는 0건이었다. [일반 변경](https://github.com/RefinedStone/akra-desktop/pull/3435/checks) · [문서 변경](https://github.com/RefinedStone/akra-desktop/pull/3373/checks)

npm 변경의 전체 그래프 npm audit는 차단급 점검 0건을 보고했다. 같은 Cargo 변경의 cargo-deny는 전체 그래프에서 유지보수 중단 4건을 보고했다. Dependency Review는 새로 바뀐 행과 그 manifest를 보여 주었다. 이번 두 PR의 신규 영향 행에 GHSA가 없어 중복 취약점 건수는 산정하지 않았다. 도구 테스트 33개에서 신규 high advisory, snapshot 경고, 일부 출력 누락과 API 실패를 확인했다. [npm audit](https://github.com/RefinedStone/akra-desktop/actions/runs/48413272786/job/148694785798) · [cargo-deny](https://github.com/RefinedStone/akra-desktop/actions/runs/48465715622/job/148877086104)

판정은 `KEEP`이다. PR 차이에서 정확한 Git pin과 Cargo manifest를 검토하는 데 사용한다. 전체 그래프 검사와 Dependabot 갱신을 각 기존 경로에서 사용한다. 브랜치 대상으로 잡힌 base가 바뀌면 새 base/head로 검사한다. 제목이나 본문만 편집한 이벤트는 검사 job을 실행하지 않는다. base 변경 트리거는 GitHub 이벤트 계약과 정적 검사로 검증했다. [GitHub PR 이벤트 계약](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#pull_request)

## jscpd (#3106, advisory)

새로 추가된 코드 복제(copy/paste)를 찾는다. 전체 트리를 base commit 과 같은 설정으로 비교하므로,
이미 있던 복제(기존 부채)는 finding 이 아니고 변경이 새로 만든 복제만 finding 이다.

- 도구: jscpd 5.4.3 의 Rust prebuilt binary (`jscpd-linux-x64-gnu`, MIT). npm registry 의 tarball 을 정책 파일의 sha256 으로 고정한다.
  npm install 과 install script 를 실행하지 않는다. 5.4.3 은 2026-11-08 에 나왔다.
- 실행: 별도 workflow `Quality jscpd` (`quality-jscpd.yml`). paths filter 는 `src/**`, `crates/**`, `desktop/src/**`, `desktop/scripts/**`, `scripts/**` 이다.
  `Quality Fast` 와 분리해서, source 만 바꾼 PR 이 workflow 전용 검사(actionlint, zizmor)를 실행하지 않는다.
  PR 에서는 base commit 을 source checkout 에 `--depth=1` 로 가져온다. 주간 실행은 head 를 base 로 쓴다 (새 복제 0, 기존 복제만 기록).
- 범위: Sonar main source 와 같다 (`src`, `crates`, `desktop/src`, `scripts`, `desktop/scripts`).
  제외도 Sonar 와 같다: 시험 파일(`*.test.*`, `*.spec.*`, `tests.rs`, `tests/`), 생성된 protocol, `fixtures`, build 출력.
  단위 시험이 `sonar-project.properties` 와의 차이를 확인한다. IPC, kernel, vault 코드는 제외하지 않는다.
- 설정 (`JSCPD_CONFIG`, 신뢰 harness 안의 값): 70 tokens / 10 lines, `mild` mode, exact clone(Type-1)만.
  Type-2(이름 바꾼 복제), Type-3, semantic embeddings 는 쓰지 않는다.
- 실행 옵션 (`jscpdArgs`):
  - `--config <임시 파일>`: 검사 대상 트리의 `.jscpd.json`, `package.json` 의 `jscpd` key, `.jscpdignore` 를 적용하지 않는다.
  - `--no-gitignore`: 검사 대상 트리의 `.gitignore` 로 파일을 숨길 수 없다.
  - `--baseline-from-ref <base SHA>`: base tree 를 같은 설정으로 검사하고, base 에 없는 복제를 `isNew` 로 표시한다.
    base commit 이 checkout 에 없으면 (shallow, 누락) 도구 실패다.
  - `--fail-on-empty`: 검사한 파일이 없으면 도구 실패다.
  - `--exit-code 3`: 복제가 하나라도 있으면 3, 없으면 0. jscpd 는 오류와 `--fail-on-new-clones` 모두 exit 1 을 쓰므로
    그 플래그는 쓰지 않고, 새 복제 수는 JSON 보고서에서 읽는다. exit 코드와 보고서의 복제 목록, `newClones` 수가 서로 맞지 않으면 도구 실패다.
- `jscpd:ignore-start` 지시문은 끌 수 없다. 줄 처음에 있는 주석(`// jscpd:ignore-start`, `/* jscpd:ignore-start */`)만 지시문으로 센다.
  문자열이나 설명 안의 언급(이 wrapper 자체 포함)은 세지 않는다. base 와 head 를 파일별 개수로 비교해서,
  변경이 추가한 지시문만 finding(warning annotation)이고, base 에 있던 지시문은 `existingIgnoreMarkers` 로만 기록한다 (기준선 0개).
  Git이 내용이 같은 파일의 이름 변경을 확인하면 기존 지시문을 새 경로에 대응시킨다. 새 복사본과 검사 범위로 들어온 지시문은 계속 보고한다.
- JSON 계약: 모든 복제에 boolean `isNew`, 양쪽 위치(파일, 시작·끝 줄), 줄·token 수가 있어야 하고, `statistics.total` 의 `clones`, `newClones` 가
  목록과 맞아야 한다. 하나라도 없거나 다르면 기존 복제로 보지 않고 도구 실패로 처리한다.
- 검사 경로는 모든 구성 경로를 `lstat` 으로 확인한다. `desktop` 처럼 상위 디렉터리가 link 이면 그 아래 경로를 건너뛴다.
- 자체 시험 (git fixture): base 에 있던 파일의 복제를 head 에 추가 → 새 복제 1개
  (트리의 `.jscpd.json`, `.jscpdignore`, `.gitignore`, `package.json` 이 그 파일을 숨기려 해도 찾아야 한다).
  base 에만 있던 복제 → 새 복제 0, 기존 1. 삭제된 복제 → 0. 생성된 protocol·시험·fixture 의 복제 → 0.
  새 ignore 지시문 → finding. base 에 있던 지시문과 문자열 안의 언급 → finding 아님. base 누락과 빈 검사 → 도구 실패.
  `--no-gitignore`, `--config`, `--fail-on-empty`, `--baseline-from-ref`, marker 검사를 하나씩 빼면 자체 시험이 실패하는 것을 확인했다.
- 결과: 새 복제마다 양쪽 위치에 warning annotation 을 남긴다. 기록에는 파일, 줄 범위, 줄·token 수만 남기고 코드 조각(`fragment`)은 남기지 않는다.
  advisory 라서 finding 은 step 을 실패시키지 않는다. 도구 실패는 실패시킨다.
- 2026-12-03 기준선 (dev `ba8974bca`, macOS 로컬, 같은 버전의 darwin-arm64 binary):
  | 항목 | 값 |
  |---|---:|
  | 검사 파일 | 1,636 |
  | 복제 (exact) | 471 (Rust 459, TSX 5, TypeScript 4, JavaScript 3) |
  | 중복 줄 | 8,468 / 599,700 (1.41%) |
  | 시간 | jscpd 2.4초 (base 검사 포함), wrapper 전체 약 5초 |
  - 복제가 많은 곳: `crates/services/src/application/service`, `crates/outbound/src/adapter/outbound`, `src/adapter/inbound`.
  - 이 PR 의 wrapper 자체가 새 복제 1개(16줄)를 만든다: `ci-quality-zizmor.mjs` 와 같은 CLI 골격(`loadPolicy`, `main`).
    공용 CLI helper 로 합치는 것은 별도 작업으로 제안한다 (proposed). 주간 실행(head = base)에서는 기존 복제로만 기록되고 finding 이 아니다.
  - 기존 복제는 정리 대상이 아니다. 이 도구가 찾은 기존 복제만을 이유로 대량 refactoring 을 하지 않는다.
- Sonar 비교 기준: clone 위치(파일, 줄 범위) 단위로 짝을 맞춘다. 정의가 달라서 % 수치는 직접 비교하지 않는다.
  Sonar 가 같은 범위와 같은 결과를 충분히 주면 jscpd 를 제거한다 (REMOVE).
- Sonar 비교 결과 (2026-12-08, 읽기 전용):
  - 표본: 2026-12-04 이후 jscpd PR run 140개 기록. `none` 116, `present` 24. `present` 는 PR 6개에서 나왔다.
    각 PR 의 마지막 jscpd run 과 같은 head 의 SonarCloud PR 분석을 비교했다 (`api/duplications/show`, `api/measures/component_tree`).
  - jscpd 의 새 복제 10개 (11~26줄, 모두 exact):

    | PR | jscpd 새 복제 | Sonar 가 같은 위치를 찾음 | Sonar `new_duplicated_lines` |
    |---|---:|---:|---:|
    | #3231 | 1 (`cloud_upstream.rs` ↔ `chatgpt_shim.rs`, 17줄) | 0 | 0 |
    | #3236 | 1 (같은 쌍, 17줄) | 0 | 0 |
    | #3242 | 2 (`host.rs` 내부 11줄, `tools.rs` 내부 16줄) | 0 | 0 |
    | #3232 | 1 (`blueprint/Composer.tsx` ↔ `conversation/Composer.tsx`, 12줄) | 0 (Sonar 는 같은 두 파일의 다른 블록 1개) | 0 |
    | #3296 | 1 (`codex_thread/auxiliary.rs` ↔ `openai_auxiliary.rs`, 12줄) | 0 | 0 |
    | #3305 | 4 (`kernel_protocol/mod.rs` 19줄, `sqlite_pr_creation_offers.rs` 11줄, `kernel_event.rs` 26줄, `simulation.rs` ↔ `simulation/pr_creation_offer.rs` 12줄) | 3 (simulation 쌍은 없음) | 33 |

  - 양쪽 모두: 3개. jscpd 만: 7개. Sonar 만(같은 파일에서): 1개 (#3232, 기존 복제인지 확인하지 않음).
  - 재현 증거 (Actions run ID 및 SonarCloud Quality Gate 결과 댓글 시각, UTC). Sonar run이 없는 #3236은 SonarCloud 앱 댓글을 기준으로 기록한다.

    | PR | 분석 head SHA | jscpd run | Sonar run | SonarCloud 결과 댓글 |
    |---|---|---:|---:|---|
    | #3231 | `0555afe93154` | [47379411367](https://github.com/RefinedStone/akra-desktop/actions/runs/47379411367) | [47379411391](https://github.com/RefinedStone/akra-desktop/actions/runs/47379411391) | [2026-12-04 16:47:07Z](https://github.com/RefinedStone/akra-desktop/pull/3231#issuecomment-7417951012) |
    | #3236 | `369e5be8f109` | [47426511560](https://github.com/RefinedStone/akra-desktop/actions/runs/47426511560) | — (Actions run 없음) | [2026-12-04 21:18:09Z](https://github.com/RefinedStone/akra-desktop/pull/3236#issuecomment-7424504958) |
    | #3242 | `4a5472279301` | [47512262103](https://github.com/RefinedStone/akra-desktop/actions/runs/47512262103) | [47512262108](https://github.com/RefinedStone/akra-desktop/actions/runs/47512262108) | [2026-12-05 11:04:58Z](https://github.com/RefinedStone/akra-desktop/pull/3242#issuecomment-7436920001) |
    | #3232 | `556337901936` | [47379437267](https://github.com/RefinedStone/akra-desktop/actions/runs/47379437267) | [47379437295](https://github.com/RefinedStone/akra-desktop/actions/runs/47379437295) | [2026-12-04 16:49:36Z](https://github.com/RefinedStone/akra-desktop/pull/3232#issuecomment-7418016701) |
    | #3296 | `d92e18b09322` | [47997191467](https://github.com/RefinedStone/akra-desktop/actions/runs/47997191467) | [47997191373](https://github.com/RefinedStone/akra-desktop/actions/runs/47997191373) | [2026-12-08 05:53:12Z](https://github.com/RefinedStone/akra-desktop/pull/3296#issuecomment-7507531761) |
    | #3305 | `d37988f7f274` | [48038777865](https://github.com/RefinedStone/akra-desktop/actions/runs/48038777865) | [48038778021](https://github.com/RefinedStone/akra-desktop/actions/runs/48038778021) | [2026-12-08 10:24:52Z](https://github.com/RefinedStone/akra-desktop/pull/3305#issuecomment-7513928392) |
  - Sonar 의 PR 지표(`new_duplicated_lines`)가 0 보다 큰 PR 은 #3305 하나뿐이다. 나머지 5개 PR 의 새 복제는 Sonar PR 결과에 없다.
  - 오탐: 10개 모두 실제로 같은 코드이다. 고칠지는 리뷰가 정한다 (advisory).
  - 시간: jscpd job 142 run, 모두 성공. 중앙값 18초, p90 25초, 최대 30초 (checkout 과 base 검사 포함). 제안 예산 안이다.
  - 결론: Sonar 가 jscpd 의 새 복제를 대부분 보지 못한다. 그래서 REMOVE 조건이 아니다. jscpd 는 KEEP (advisory) 이다.
- 운영 판정 (2026-12-11): **고정 바이너리 다운로드와 advisory 검사를 유지한다.**
  GitHub Linux x64 러너 한 대에서 Rust 루트, Rust 하위 크레이트, Desktop TypeScript 변경의 전체 트리를 각각 검사했다.
  각 변경에서 cold와 warm 조건을 다섯 쌍씩 비교했다. 설치 또는 복원, 자체 시험, 검사에 걸린 p90의 최댓값은
  cold 4.339초, warm 4.134초였다. 운영 작업의 전체 시간은 위 PR 표본에서 p90 25초였다.
  문서 변경만 포함한 #3502에서는 jscpd가 실행되지 않았다.
  [반복 측정](../validation/ci-quality-benchmark-pilot-3094.md#jscpd-github-러너-반복-측정-3106) ·
  [문서 PR 검사](https://github.com/RefinedStone/akra-desktop/pull/3502/checks)
- 중지 절차는 신뢰 기준 브랜치의 jscpd 정책을 `disabled`로 바꾸는 것이다. 다음 실행부터 설치, 자체 시험과 검사를 건너뛴다.
  새 제외 주석은 경고한다. 예외 승인에는 경로, 이유와 만료일을 기록한다.
- 후속 검토 후보는 SARIF 게시, 별도 예외 관리, Type-2 비교다.

## Gitleaks (#3099, advisory)

commit 에 들어간 비밀정보(token, key, password)를 찾는다. GitHub secret scanning 과 push protection 은 켜져 있고 그대로 둔다
(2026-12-03 확인). Gitleaks 는 PR 머지 전에 PR commit 범위를 검사하고, 일반 패턴(`generic-api-key` 등)도 검사한다.

- 도구: Gitleaks CLI 8.30.1 (MIT). 정책 파일의 sha256 으로 고정한 Linux x64 release 를 받는다. 공식 action 은 쓰지 않는다
  (license key 조건, PR 댓글과 artifact 게시 기본값 때문).
- 실행: 별도 workflow `Quality Secrets`. paths filter 가 없다. 모든 PR 및 push(dev, prerelease)에서 실행하고,
  주간 일정에서 전체 history 를 한 번 검사한다. 삭제 push 는 실행하지 않는다.
  push 별 run ID로 concurrency 를 나눠 앞 push 의 검사 범위가 취소로 빠지지 않게 한다. PR 은 최신 누적 범위만 검사한다.
  PR의 harness, 정책, 설정은 base commit 에서 오고 PR head 는 데이터로만 읽는다.
  push 는 보호 브랜치에 반영된 head 의 harness 를 사용한다. job 권한은 `contents: read` 이다.
- 검사 범위:
  - PR: `merge-base(base, head)..head`. base 에만 있는 commit 은 검사하지 않는다. PR 안에서 추가한 뒤 다음 commit 에서 지운 비밀정보도 찾는다.
  - push: `--before <before SHA> --head <head SHA>`로 조상 관계를 확인한 `before..head`를 검사한다.
    새 브랜치의 zero SHA, clone 에 없는 이전 tip, 강제 push 로 조상이 아니게 된 tip 은 현재 head 전체 history 로 전환한다.
    결과의 `scope.mode`와 `scope.fallback`에 검사 범위·전환 이유를 남긴다. 잘못된 before 값은 실패이다.
  - 전체 history: 주간 일정과 수동 실행 및 위 push fallback. 매 PR 에서 전체 history 를 검사하지 않는다.
  - merge commit: Gitleaks 는 `git log -p` 를 쓰고, 이 명령은 merge commit 의 patch 를 보이지 않는다. `--remerge-diff` 를 `--log-opts` 에 넣어서
    merge 해결에서만 생긴 내용(두 부모 어디에도 없는 내용)도 검사한다. 합쳐진 쪽 commit 을 다시 검사하지는 않는다.
  - PR base 나 head 가 clone 에 없으면, PR의 공통 history 가 없으면, shallow clone 이면(범위 검사와 전체 검사 모두)
    도구 실패이다. push fallback 도 shallow clone 을 통과시키지 않는다.
  - 설치, 자체 시험, 예외 확인이 실패해도 `runs.jsonl` 에 `phase`(`install`, `self-test`, `exceptions`)와 함께 실패 기록을 남긴다.
    head 가 없어서 검사가 실패해도 기록을 남긴다 (`commit: null`).
- 신뢰 설정:
  - `--config scripts/ci-quality-gitleaks.toml`: 기본 rule 을 그대로 쓴다. 검사 대상 트리의 `.gitleaks.toml` 은 쓰지 않는다.
  - source 는 work tree 가 아니라 git directory 이다. Gitleaks 8.30.1 은 `--gitleaks-ignore-path` 를 주어도
    `<source>/.gitleaksignore` 를 읽는다. work tree 를 source 로 쓰면 PR 이 자기 finding 을 숨길 수 있다 (자체 시험이 찾은 문제).
  - `--gitleaks-ignore-path` 는 빈 임시 디렉터리, 실행 위치도 그 디렉터리이다. `--ignore-gitleaks-allow` 로 `gitleaks:allow` 주석을 무시한다.
  - 실행 환경에서 GitHub token 과 `GITLEAKS_CONFIG`, `GITLEAKS_CONFIG_TOML` 을 지운다.
  - 예외는 `scripts/ci-quality-gitleaks-exceptions.json` 에만 둔다. 각 항목에 fingerprint, reason, expires(YYYY-MM-DD)가 필요하다.
    만료된 항목이 있으면 도구 실패이다. fingerprint 는 `commit:file:rule:line` 이라서 한 역사 위치만 예외로 한다.
    같은 값이 새 commit 에 다시 들어오면 다시 finding 이다.
- 출력 보호: 정책의 `output` 은 `sensitive` 이다. Gitleaks 의 stdout/stderr 는 log 에 쓰지 않는다. `--redact=100` 을 쓰고,
  report 에 가려지지 않은 값이 하나라도 있으면 값을 보이지 않고 도구 실패로 처리한다. report 는 임시 디렉터리에만 쓰고 지운다.
  log, summary, artifact 에는 rule 별 개수만 남긴다. 파일, 줄, commit, fingerprint 는 남기지 않는다.
  finding 이 있으면 위치 없는 warning 하나만 남긴다. 소유자는 로컬에서 다시 검사해서 위치를 확인한다.
  실제 비밀정보이면 공개 issue, 댓글, log 에 쓰지 않고, 먼저 폐기하고 교체한다. 이미 지운 commit 의 credential 도 폐기한다.
- 종료 코드: Gitleaks 는 자기 오류에 exit 1 을 쓴다. finding 은 `--exit-code 2` 로 따로 받는다. 종료 코드와 report 개수가 맞지 않으면 도구 실패이다.
- 자체 시험 (격리된 fixture 저장소, 실행할 때 만든 합성 token. 저장소에는 token 모양 문자열이 없다):
  - 추가한 뒤 지운 비밀정보: PR과 push 범위 모두 찾아야 한다.
  - 새 브랜치, 사라진 이전 tip, 분기된 force push: 현재 head 전체 history 에 남은 합성 비밀정보를 찾아야 한다.
  - base 에만 있는 비밀정보: PR 범위 밖이라서 깨끗해야 한다.
  - merge 해결에서만 추가한 비밀정보: 찾아야 한다. `--remerge-diff` 를 빼면 자체 시험이 실패하는 것을 확인했다.
  - 트리 안의 `.gitleaks.toml`(모든 경로 허용), `.gitleaksignore`(정확한 fingerprint), `gitleaks:allow` 주석: 그래도 찾아야 한다.
  - 정상 범위: 깨끗해야 한다. clone 에 없는 base: 도구 실패여야 한다.
  - 모든 기록에 fixture token 이 없어야 한다.
  - `--ignore-gitleaks-allow` 를 빼거나 source 를 work tree 로 바꾸면 자체 시험이 실패하는 것을 확인했다.
    `--config` 와 `--gitleaks-ignore-path` 는 git directory source 와 빈 실행 위치에 더한 이중 보호이다.
- 2026-12-03 기준선 (로컬, macOS 같은 버전):
  - 최근 범위 (`origin/dev~20..HEAD`, 18 commits): finding 0개, 0.4초.
  - 전체 history (3963 commits): finding 12개, 6.1초. `generic-api-key` 8, `curl-auth-user` 4.
    모두 합성 값이다: 시험 코드의 `ghp_0123…` 형식 token, 경쟁 제품 감사 문서의 `AKRA_TEST_PASSWORD_…` 자리 표시 값,
    시험의 legacy key 문자열, 문서의 알고리즘 이름. 실제 비밀정보는 없다.
- 2026-12-08 재검사 (로컬, Windows 같은 버전, dev 4134 commits, 12.9초): finding 14개. `generic-api-key` 10, `curl-auth-user` 4.
  - 새 2개는 PR 검사가 머지 전에 찾았다 (#3225, #3270 의 Quality Secrets run, `generic-api-key` 1개씩).
    하나는 e2e redaction 시험의 합성 UUID, 다른 하나는 CI 증거 JSON 의 git commit SHA 이다. 실제 비밀정보가 아니다.
  - 14개 모두 위치별로 검토했고 합성 값이다. 주간 전체 검사가 매주 같은 14개를 보고하면 새 finding 이 묻힌다.
    그래서 14개를 예외 파일에 등록한다 (만료 2027-06-30). 등록 뒤 전체 history 의 열린 finding 은 0개이다.
- GitHub secret scanning 과의 비교 (2026-12-08 저장소 설정 조회):
  - secret scanning 과 push protection 은 켜져 있다. non-provider pattern 과 validity check 는 꺼져 있다. 열린 alert 는 0개이다.
  - GitHub 은 provider pattern(실제 발급자 형식)을 push 시점에 막는다. Gitleaks 는 `generic-api-key`, `curl-auth-user` 같은
    일반 pattern 을 PR 범위에서 머지 전에 본다. 위 14개는 모두 일반 pattern 이라서 GitHub 설정으로는 보이지 않는다.
  - 두 검사는 겹치지 않는 부분이 있다. 둘 다 유지한다. non-provider pattern 을 켜는 것은 저장소 설정 변경이라서 소유자가 정한다 (제안).
- 실측 (2026-12-04 이후 실제 run, job 시간은 checkout 과 설치 포함):
  - PR: 169 run, 모두 성공. 중앙값 18초, p90 24초, 최대 33초.
  - push(dev): 37 run, 모두 성공. 중앙값 21초, p90 28초, 최대 30초.
  - 관측한 job 시간은 제안 예산 p90 30초(warm) / 75초(cold) 안이다. 실행 기록에는 바이너리 재사용을 분류할 정보가 없다.

### Gitleaks 인수 검증 (2026-12-10)

- Ubuntu 24.04.2 x64 WSL2(커널 `6.18.58.1`, Node `24.14.1`, Git `2.43.0`)에서 하네스 `413ed397a2f2a516dde43bdeed2affede6350818`을 썼다.
  Gitleaks 8.30.1의 압축 파일을 정책 SHA-256으로 검증했다. A와 B는 같은 소스 객체, merge base와 하네스를 사용했다.
  A는 트리와 merge base를 확인했다. B는 같은 확인 뒤 자체 시험 10개와 PR 범위 검사를 실행했다. cold B는 매번 새 디렉터리에 바이너리를 설치했다.
  warm B는 설치를 마친 바이너리를 썼다. 표본별·설치 조건별 5쌍에서 AB 3쌍과 BA 2쌍을 교대로 실행했다.
- 각 표 칸은 초 단위로 중앙값과 p90을 표시한다. p90은 5회 표본에서 최대값이다. 이 시간은 로컬 설치·검사 시간이다.

| 표본 | 범위 커밋 | cold B | warm B | cold 쌍별 B−A | warm 쌍별 B−A |
| --- | ---: | ---: | ---: | ---: | ---: |
| #3370 Rust 변경 5파일 | 2 | 3.998 / 4.335 | 3.735 / 3.828 | 3.806 / 4.125 | 3.538 / 3.628 |
| #3305 Rust·Desktop 변경 51파일 | 10 | 4.091 / 4.203 | 3.839 / 3.918 | 3.883 / 4.008 | 3.631 / 3.716 |
| #3433 문서 변경 1파일 | 1 | 3.916 / 4.010 | 3.648 / 3.747 | 3.722 / 3.816 | 3.459 / 3.556 |

- cold 설치 p90은 0.273~0.283초였다. 자체 시험과 범위 검사의 조건별 p90 최대값은 각각 3.002초와 0.951초였다. B 30회 모두 범위 검사와 자체 시험을 완료했다. 예외 밖 탐지는 0건이었다.
- B를 재현할 때는 위 하네스와 전체 Git 이력을 준비한다. 하네스에서 `node scripts/ci-quality-gitleaks.mjs install <bin>`, `node scripts/ci-quality-gitleaks.mjs self-test <bin>`, `node scripts/ci-quality-gitleaks.mjs scan <bin> <repo> --base <base> --head <head>`를 실행한다. 각 PR의 기준과 head는 기존 검사 기록에 있다.
  [#3370 범위](https://github.com/RefinedStone/akra-desktop/actions/runs/48463122015/job/148868236462) · [#3305 범위](https://github.com/RefinedStone/akra-desktop/actions/runs/48038778108/job/147382294579) · [#3433 범위](https://github.com/RefinedStone/akra-desktop/actions/runs/48551986378/job/149171128891)
- 위 GitHub PR의 job 시간은 각각 19초, 19초, 26초였다. 소스 전체 이력 checkout은 각각 5초, 7초, 9초였고 범위 검사는 1초 이하였다.
  [기존 push 검사](https://github.com/RefinedStone/akra-desktop/actions/runs/48470357972/job/148892729980)는 job 23초 중 소스 checkout 6초였다.
- 기본 브랜치 `prerelease@bd998c869d0200224469e01901acf870408b0b66`에서 주간 검사와 같은 전체 이력 단계를 수동으로 실행했다.
  커밋 4,159개, 기존 예외 14개, 예외 밖 탐지 0건이었다. runner 배정 5초, job 31초, 전체 이력 검사 12초, 결과 업로드 1초였다.
  같은 커밋의 로컬 사전 검사는 8.301초였고, `dev@413ed397a2f2`의 커밋 4,266개는 11.254초였다. 두 로컬 검사 모두 전체 범위를 완료했다.
  [GitHub 전체 이력 검사](https://github.com/RefinedStone/akra-desktop/actions/runs/48554658596/job/149180528202)
- 래퍼 단위 시험 14개가 통과했다. 임시 정책에서 Gitleaks를 `disabled`로 두면 설치·자체 시험·범위 검사 명령이 도구나 결과 파일을 만들지 않고 종료했다.
  GitHub의 `dev` 및 `prerelease` 필수 검사는 각각 `Dev Gate`와 `CI Gate`다. 2026-12-10에도 native secret scanning과 push protection은 켜져 있고 비공급자 패턴은 꺼져 있었다.
  [GitHub 탐지 범위](https://docs.github.com/en/code-security/reference/secret-security/supported-secret-scanning-patterns)

Gitleaks를 자문 검사로 유지한다(KEEP). 기존 push protection과 함께 PR 전체 커밋 범위에서 일반 규칙을 검사한다. GitHub에서 바이너리를 재사용한 A/B 비용과 도구 조합의 누적 비용은 #3107에서 추적한다.

## cargo-deny (#3096, advisory)

Rust 의존성 graph 전체를 정책 파일(`deny.toml`)로 검사한다: RustSec advisory(취약점, unmaintained, unsound, yanked),
license, 출처(registry/git), 중복 버전. Dependency Review(#3100)는 PR 의 신규 diff, Dependabot(#3101)은 갱신 제안이다.
기존 notice 생성·검증(`scripts/third-party-notices.mjs`)은 그대로 둔다.

- 도구: cargo-deny 0.20.2. 정책 파일의 sha256 으로 고정한 Linux x64(musl) release 를 받는다. `cargo install` 로 빌드하지 않는다.
  0.21.0(2026-11-16)과 0.22.x(2026-11-19 ~ 11-27)는 나온 지 3주가 안 되었고 0.22 는 패치가 연달아 나왔으므로, 0.20.2 를 쓴다.
- 실행: `Quality Fast` 의 별도 job. `Cargo.toml`, `Cargo.lock`, `crates/*/Cargo.toml`, `deny.toml`, `rust-toolchain.toml`,
  `scripts/ci-quality-*` 가 바뀐 PR 과 주간 일정에서 실행한다. 주간 실행은 소스 변경 없이 새로 나온 advisory 를 찾는다.
  `Quality Benchmark` 의 B 모드에서도 측정할 수 있다.
- 신뢰 기준:
  - 정책 파일은 harness(base) checkout 의 `deny.toml` 이다. PR 이 `deny.toml` 을 바꿔도 그 PR 은 base 정책으로 검사한다.
    PR head 에서는 `Cargo.toml` 과 `Cargo.lock` 만 graph 입력으로 쓴다.
  - 검사는 `--locked --offline` 이다. 준비 단계에서 신뢰 toolchain 을 설치하고(`rustup toolchain install`, 있으면 생략),
    `cargo fetch --locked` 로 locked crate 를 받고(빌드 없음), `cargo-deny fetch db` 로 advisory DB 를 받는다.
    모두 token 없이 공개 주소에서 읽는다.
  - Cargo 실행 환경은 검사 대상 트리가 바꿀 수 없다:
    - toolchain 은 harness 의 `rust-toolchain.toml` channel 이다. `RUSTUP_TOOLCHAIN` 으로 주므로 트리의 `rust-toolchain(.toml)` 보다 우선한다.
    - `CARGO_HOME` 은 harness 전용 디렉터리(`AKRA_CI_QUALITY_CARGO_HOME`, 기본 `$TMPDIR/akra-quality-cargo-home`)다.
      그 안의 `config`/`credentials` 파일은 실행 전에 지운다. 물려받은 `CARGO*`, `RUSTC*`, `RUSTFLAGS`, `RUSTUP_TOOLCHAIN` 변수도 지운다.
    - Cargo 는 작업 디렉터리의 `.cargo/config(.toml)` 를 읽는다. 검사 대상 트리에 이 파일이 있으면 검사하지 않고 도구 실패로 거부한다.
    - 자체 시험이 이것을 확인한다: `.cargo/config.toml`(source 교체)이 있는 트리는 Cargo 실행 전에 거부되어야 하고,
      없는 toolchain 을 지정한 `rust-toolchain.toml` 이 있는 트리는 신뢰 toolchain 으로 정상 검사되어야 한다.
  - 시간: 기록의 `seconds` 는 순수 검사 시간이다. `installSeconds`(설치 step), `prepareSeconds`(toolchain, crate, DB 준비),
    `totalSeconds`(설치부터 검사까지)를 따로 남긴다. observe() 의 metrics.seconds 는 workflow wall time 을 사용한다. 설치 시간을 중복 가산하지 않는다. `metrics.scanSeconds` 와 `metrics.prepareSeconds` 도 같이 남긴다.
  - cache 증거: 실행 전에 `CARGO_HOME` 에 registry cache 와 advisory DB 가 있었는지(`cache.registryCached`, `cache.databaseCached`)를
    기록하고 observation 의 `runs` 에도 남긴다. warm/cold 표본이 실제로 cache hit/miss 였는지 이것으로 확인한다.
  - `Cargo.lock` 의 sha256 을 검사 전후로 비교한다. 바뀌면 도구 실패다.
  - advisory DB 가 없거나, 받지 못했거나, 마지막 commit 이 7일보다 오래되었으면(stale) 검사를 시작하지 않고 도구 실패로 처리한다.
    기록에는 DB revision 과 나이를 남긴다.
  - 한계: `pull_request` 는 PR 쪽 workflow 파일을 실행하므로, PR 이 `quality-fast.yml` 의 job 환경 자체를 바꿀 수 있다 (actionlint 와 같은 한계).
- 결과 판정:
  - cargo-deny 는 오류가 있는 검사마다 종료 코드 bit 를 켠다 (advisories 1, bans 2, licenses 4, sources 8).
    summary 에 네 검사가 모두 정수 errors/warnings 로 있어야 한다. error 진단 수의 합이 summary errors 의 합과 같아야 한다.
    summary 로 계산한 종료 코드가 실제 종료 코드와 같아야 한다. `ERROR` log 가 없어야 한다. 하나라도 어긋나면 도구 실패다.
    설정 오류도 종료 코드 1 이라서, 이 대조가 없으면 설정 오류를 advisory finding 으로 잘못 볼 수 있다.
  - 오류(error) 진단만 finding 이다. annotation 에는 진단 code, RustSec ID, crate 와 제목만 넣는다. advisory 본문과 graph 는 넣지 않는다.
    경고(중복 버전 등)는 code 별 개수만 기록한다.
  - crates.io index 를 읽지 못해서 yanked 검사를 못 한 crate 가 있으면(`index-failure`) coverage 는 `partial` 이다.
- 정책(`deny.toml`) 첫 버전:
  - advisories: 취약점은 오류. unmaintained, unsound 는 graph 전체에서 오류. yanked 는 오류. 예외(`ignore`)는 없다.
    예외를 추가할 때는 RustSec ID, 이유, 소유자, 만료일을 같이 적는다.
  - licenses: 허용 목록은 2026-12-03 `Cargo.lock` 의 license inventory 다. 법적 승인이 아니다. 소유자가 최종 목록을 승인한다.
    Akra 자체 crate(`publish = false`)는 외부 허용 목록으로 검사하지 않는다.
    루트 crate `akra-ade` 는 `publish = false` 가 없어서 공개 crate 로 취급된다. crates.io 에 배포하지 않으므로
    (`docs/plan/32-akra-ade-source-policy.md`), 자기 `LICENSE` 파일을 hash 로 지정한 `LicenseRef-Akra-Source-Available` 을
    이 crate 에만 허용한다. 의존성에는 허용하지 않는다.
  - bans: 중복 버전은 경고만 한다. binary 크기와 compile 영향을 측정한 뒤 좁게 막는다.
    루트 crate 의 path 의존성이 wildcard 로 보이므로 wildcard 도 지금은 경고다.
  - sources: crates.io 외 registry 와 모든 git 출처는 오류다.
  - graph: 모든 workspace member, 기본 feature, 모든 target platform. target 별/feature 별 graph 비교는 아직 하지 않았다.
- 자체 시험: 합성 `cargo metadata` graph 를 `--metadata-path` 로 준다. 아무것도 받거나 빌드하거나 실행하지 않는다.
  - 양성 graph: 알려진 advisory 가 있는 `smallvec 0.6.9`, GPL crate, 알 수 없는 git 출처 crate, 같은 crate 의 두 버전.
    `vulnerability`(advisories), `rejected`(licenses), `source-not-allowed`(sources) 오류와 `duplicate` 경고, RustSec ID 가 나와야 한다.
  - 음성 graph: 비공개 루트 crate 하나. 오류가 없어야 한다.
  - 저장소 정책(`deny.toml`)을 그대로 쓴다. 그래서 신뢰 정책이 실제로 이 경우들을 막는지도 확인한다.
  - 자체 시험은 검사 뒤에 실행해서 검사가 받은 최신 advisory DB 를 쓴다.
- 2026-12-03 기준선 (dev `762e4553a`, macOS 같은 버전 binary, DB `95ffa3a6ea9f`, 격리 `CARGO_HOME`):
  cold(빈 `CARGO_HOME`) 준비 20.0초, warm 준비 1.8 ~ 3.7초, 검사 0.8 ~ 1.3초.
  | 검사 | 오류 | 경고 | 내용 |
  |---|---:|---:|---|
  | advisories | 19 | 0 | 취약점 9: `rustls` 4, `rustls-webpki`, `webpki-roots`, `cookie`, `url`, `libsqlite3-sys`. unmaintained 6: `basic-toml`, `chrono`, `unsafe-libyaml`, `zbus_names`, `zvariant`, `zvariant_derive`. unsound 3: `lru`, `rustix`, `tokio`. yanked 1: `pin-project-lite 0.2.17` |
  | bans | 0 | 30 | 중복 버전 29 (`windows-sys` 4개 버전 등), 루트 crate wildcard 1 |
  | licenses | 0 | 0 | |
  | sources | 0 | 0 | |
  - 사용자 `~/.cargo` 로 실행했을 때는 오래된 index cache 때문에 yanked 1건을 놓쳤다. 격리 `CARGO_HOME` 은 새 index 를 읽는다.
  - 기준선 advisory 는 각각 따로 검토한다. 이 PR 은 의존성을 갱신하지 않는다. 대량 자동 갱신도 하지 않는다.

## CodeQL (#3095, advisory)

- 상태: `advisory`. 기록기는 finding만으로 실패하지 않으며 분석/기록 실패는 실패로 남긴다.
  기존 필수 Gate에 추가하지 않는다. GitHub 자체 code scanning check의 alert 판정은 별도다. 소유자 승인 2026-12-03.
  repository의 CodeQL default setup은 `not-configured`다(2026-12-07 GET 확인).
- workflow: `.github/workflows/quality-codeql.yml` (advanced setup). `dev`, `prerelease` 대상 PR 에서 `src`, `crates`,
  `desktop/src`, `desktop/scripts`, `scripts`, workflow, local action, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` 이
  바뀔 때 실행한다. 매주 화요일 04:41 UTC 정기 실행과 수동 실행도 있다. 기존 gate 와 After-Merge/Confirm Main 에는 넣지 않는다.
- 도구: `github/codeql-action` v4.39.5 (`init`, `analyze`), commit `915412ff23e8b7659517e607487dbeae018f2934` 로 고정한다.
  정책의 `pin` 과 두 `uses:` 가 같은지 시험이 확인한다.
- 언어: `actions`, `javascript-typescript`, `rust`. 모두 `build-mode: none` 이다. full workspace build, autobuild, npm install 은 하지 않는다.
  - `dev` 대상 PR은 정확한 merge checkout과 이벤트의 base SHA를 비교한다. Desktop TypeScript/CSS와 시험,
    Markdown 및 허용 목록의 CI 파일만 변경하면 Rust 분석을 생략하고 사유를 job summary에 기록한다.
    기존 `sonar-quality.yml`, `quality-mutation.yml`, cargo-mutants 및 jscpd의 Node 실행·시험 파일은 일반 수정에만 이 조건을 적용한다.
    `ci-dev-plan.mjs`, `ci-dev-plan.test.mjs`, `ci-dev-run.mjs`에도 같은 조건을 적용한다.
    이 파일을 추가·삭제·이름 변경하거나 형식을 바꾸면 Rust도 분석한다. 검증되지 않은 SHA 또는 다른 경로도 분석한다.
  - `prerelease` 대상 PR, 주간 실행, 수동 실행은 세 언어를 모두 분석한다. Actions와 JavaScript/TypeScript 분석은
    `dev` 대상 PR에서도 기존대로 실행한다.
  - Rust `none` 도 컴파일을 전혀 안 하는 것은 아니다. extractor 가 `cargo metadata` 와 rust-analyzer 를 쓰므로 의존성 fetch,
    build script, proc macro 가 실행될 수 있다. GitHub hosted runner 에서 격리되고, token 은 읽기 전용이거나 업로드 권한만 있다.
- 권한: workflow 기본 `contents: read`. `analyze` job 만 `security-events: write`(SARIF 업로드)와 `actions: read` 를 가진다.
  fork PR 과 Dependabot PR 은 읽기 전용 token 이므로 `upload: never` 로 분석만 하고 기록의 `publish` 는 `not-attempted` 이다.
  업로드를 요청한 실행은 action 의 `sarif-id` 출력(receipt)이 있을 때만 `publish: succeeded` 이다. receipt 가 없거나 step 이
  실패하면 `failed` 이다. action 은 기본으로 처리 완료를 기다리므로 처리 오류는 analyze step 실패가 된다.
  `pull_request_target`, `workflow_run`, secret 은 쓰지 않는다. checkout 은 `persist-credentials: false` 이다.
- 범위: query 는 기본 suite 이다. `security-extended` 는 별도 비교 후 결정한다 (제안). 생성 protocol 코드, fixture, `target`,
  `node_modules` 는 `paths-ignore` 로 뺀다. 설정은 workflow 안의 inline `config` 이다.
- 결과 해석 (`scripts/ci-quality-codeql.mjs record`):
  - Analyze가 runner에 쓴 SARIF를 제한된 parser로 읽는다. 분석 실패 때도 유효한 진단은 보존하되
    `execution: failed`, `findings: unknown`을 유지한다. 누락을 0 alerts로 표시하지 않는다.
  - 입력/구조/producer 오류는 고정 코드로 실패한다. 진단 ID·level·개수와 저장소 상대 위치만 기록하고,
    message/snippet/attributes/환경/원래 URI·절대 경로는 내보내지 않는다.
  - Rust coverage는 성공 invocation뿐 아니라 두 scalar 추출 metric을 확인한다. 필요한 metric이 없으면
    unknown, 추출 오류·경고 파일이 있으면 partial이다. 여러 run의 파일 수를 임의로 합산하지 않는다.
  - 실제 source와 trusted harness checkout SHA를 각각 기대값에 대조하고 action pin·CLI 버전·run/attempt·
    workflow·입력 SHA-256을 구분해 남긴다. source root는 위치 정규화에만 사용한다.
  - `seconds`는 job 시작 표시부터 기록 step까지의 시간(checkout, init, DB 생성, 분석, 업로드)이다.
  - 정확한 상한·참조 해석·fixture 출처와 실제 실행의 한계는 [진단 증거 계약](ci-quality-codeql-evidence.md)을 따른다.
- 결과 보는 곳: Security > Code scanning (category `/language:<언어>`), PR 의 code scanning check, job summary, artifact
  `quality-codeql-<언어>-<run_id>-<attempt>` 의 `runs.jsonl`.
- 측정 계획 (제안, 실측 아님):
  - `benchmark: false` 이다. `Quality Benchmark` 의 B 모드로 재지 않고, 이 workflow 의 언어별 run record(`seconds`)와
    workflow run 의 job 시간으로 잰다. B 모드 dispatch 는 거부된다.
  - 예산 후보: 독립 job p90 15분 이하 (언어별 DB 생성, 분석, 업로드 포함). 초과하면 언어, 경로, 주기를 줄이고 weekly 전용을 고려한다.
  - 대표 PR 관측: Rust 만 바뀐 PR, TypeScript 만 바뀐 PR, workflow 만 바뀐 PR, 주간 전체 실행 cold/warm.
  - 중복 비교: Actions alert 는 zizmor(#3097) rule 과, Rust/TypeScript alert 는 Sonar 보안 규칙과 rule/category 별로 매핑한다.
    CodeQL 만 찾는 alert 가 없고 시간이 예산을 넘으면 해당 언어를 뺀다. Sonar 를 대체하지 않는다.
  - 안전한 positive/negative fixture(불신 IPC 입력의 path/command sink, Actions 표현식 주입)는 제품 소스와 분리해서 따로 검증한다.

## OpenSSF Scorecard (#3104, advisory, weekly)

기본 브랜치의 첫 호스팅 점수와 실제 규칙 대조는 [#3104 측정 기록](../validation/ci-scorecard-pilot-3104.md)에 있다.

저장소의 공급망 보안 설정을 매주 평가한다. 필수 체크가 아니고, 어떤 gate 에도 속하지 않는다.
PR job 은 없다. 점수가 낮아도 job 은 실패하지 않는다. 도구 실패(API 오류, rate limit, timeout)만 job 을 실패시킨다.

- workflow: `.github/workflows/quality-scorecard.yml`. 매주 월요일 04:41 UTC 와 `workflow_dispatch`.
  job 은 default branch(`prerelease`) 에서만 실행한다. 다른 ref 의 수동 실행은 다른 브랜치 정책을 평가하므로 건너뛴다.
- 도구: Scorecard CLI 5.6.0 (`scripts/ci-quality-scorecard.mjs`). release 압축을 sha256 으로 고정한다.
  공식 `ossf/scorecard-action` 은 쓰지 않는다. action 을 commit SHA 로 고정해도, 그 action 이 실행하는
  docker image 는 변경 가능한 tag(`ghcr.io/ossf/scorecard-action:v2.5.0`) 이기 때문이다.
- 권한: job 은 읽기 권한만 갖는다 (`contents`, `actions`, `checks`, `issues`, `pull-requests`, `security-events`,
  `statuses`). CLI 에는 `PATH`, `HOME` 과 workflow token(`GITHUB_AUTH_TOKEN`) 만 전달한다. 관리자 PAT 와
  장기 token 은 쓰지 않는다. `id-token` 이 없으므로 공개 Scorecard API 에 게시하지 않는다(`publish_results` 없음).
  SARIF 도 code scanning 에 올리지 않는다. 결과는 job summary 와 artifact(`quality-scorecard-*`, 30일) 에만 남는다.
- 실행 기록:
  - 점수 -1(inconclusive, 예: workflow token 으로 ruleset 을 읽을 수 없음)은 unknown 이다. 0 이나 통과로 바꾸지 않는다.
    inconclusive 또는 누락된 check 가 있으면 coverage 는 `partial` 이다.
  - 10점 미만인 check 가 있으면 findings 는 `present` 이다. 총점은 기록만 하고 판정에 쓰지 않는다.
  - actionable 목록은 이 저장소가 고칠 수 있는 check 만 포함한다: Dangerous-Workflow, Pinned-Dependencies,
    Token-Permissions, Branch-Protection, Security-Policy, SAST, Dependency-Update-Tool.
  - rate limit, 403, 429, timeout 성격의 오류는 45초 뒤 최대 2번 다시 시도한다 (CLI 1회 timeout 150초).
    그래도 실패하면 도구 실패이다. 전체 검사 deadline 은 420초이다. 각 시도의 timeout 은 남은 시간으로 줄이고,
    남은 시간이 30초보다 적으면 다시 시도하지 않는다. 10분 job 의 나머지 시간은 실패 기록과 artifact 업로드에 쓴다.
    기록에는 전체 시간(`totalSeconds`)과 시도별 시간(`attemptSeconds`)을 따로 남긴다.
  - 결과의 `repo.name` 은 요청한 저장소와 같아야 한다. commit 은 40자리 SHA 이거나 upstream 의 `unknown`(coverage partial)
    이어야 한다. 점수는 유한한 값이어야 하고, check 이름이 중복되면 안 된다. 하나라도 어기면 도구 실패이다.
  - 로그의 모든 줄에 `scorecard: ` prefix 를 붙인다. summary 표의 셀에서는 줄바꿈과 `|` 를 처리한다.
    그래서 외부 문자열(check reason 등)이 workflow 명령을 시작하거나 표를 깨지 못한다.
- 라이선스: 저장소 LICENSE 는 source-available 이다. License check 점수가 낮아도 OSS 라이선스로 바꾸지 않는다.
  특정 check 를 맞추려고 브랜치 보호, 승격, 릴리스 정책을 완화하지 않는다.

### 기준선 (2026-12-03, 로컬 macOS 같은 버전 binary)

소유자 PAT 로 읽었으므로, workflow token 보다 Branch-Protection 정보를 더 많이 본다. CI 의 첫 주간 실행 결과와 비교해야 한다.
평가 commit 은 default branch `86dfd2064` 이다. 시간 25초, 재시도 0회, coverage complete.

| check | 점수 | 내용 |
|---|---:|---|
| 총점 | 3.9 | 판정에 쓰지 않음 |
| Token-Permissions | 0 | top-level write: `dev-ci-reconcile.yml` (actions), `promote-prerelease.yml` (contents); job-level write: `release-native-assets.yml` (contents) |
| Branch-Protection | 3 | 관리자에게 적용 안 됨, 승인자 요구 없음 (`main`, `prerelease`) |
| SAST | 1 | 최근 19개 commit 중 3개만 SAST 확인 (#3095 CodeQL 이후 재측정) |
| Security-Policy | 0 | `SECURITY.md` 없음 |
| Dependency-Update-Tool | 0 | 갱신 도구 없음 (#3101 Dependabot 과 관련) |
| Dangerous-Workflow, Pinned-Dependencies | 10 | zizmor·actionlint 기준선과 같은 결론 |
| Vulnerabilities | 0 | 알려진 취약점 19개 (cargo-deny #3096 의 advisory 와 중복 여부 확인 필요) |
| Code-Review, Contributors, CII-Best-Practices, Fuzzing, Signed-Releases | 0 | 1인 저장소·운영 방식 결과. actionable 아님 |

- Token-Permissions 의 write 권한 3곳이 실제로 필요한지는 별도로 검토한다. 이 PR 에서는 바꾸지 않는다.

### 재측정 (2026-12-08, 로컬 Windows 같은 버전 binary, 소유자 token)

`quality-scorecard.yml` 은 아직 기본 branch(`prerelease`)에 없다. 그래서 CI run 은 0개이다 (workflow runs API 404).
release checksum 파일로 Windows binary 의 sha256 을 확인한 뒤 로컬에서 실행했다.

- default branch `6341817a2` (평가 시점의 `prerelease`): 총점 3.2, 21초, 재시도 0회.
  - 기준선과 같음: Branch-Protection 3, Code-Review 0, Security-Policy 0, Dependency-Update-Tool 0, Pinned-Dependencies 10.
  - 달라지거나 새로 기록한 값: SAST 1 (21개 commit 중 3개), CI-Tests 4, Vulnerabilities 0 (OSV 19→22개).
  - Dangerous-Workflow 와 Token-Permissions 는 -1 ("no workflows found") 이다. 같은 commit 에 workflow 20개가 있다.
    Windows binary 가 workflow 파일을 찾지 못한 것으로 본다. 이 두 check 는 Linux CI 결과로만 비교한다.
- dev `f6bdc0446` 미리보기 (`--commit` 모드, file 기반 check 만 실행): 승격 뒤 바뀔 값이다.
  Security-Policy 0→10 (`SECURITY.md`), CI-Tests 4→10, Vulnerabilities OSV 22→9. 나머지 check 는 `--commit` 모드에서 실행되지 않는다.
- 다른 도구와의 중복 (check 별):

| Scorecard check | 같은 내용을 보는 도구 | 비교 결과 |
|---|---|---|
| Vulnerabilities | cargo-deny (#3096) | dev 9개 중 7개가 cargo-deny 결과와 같다. 나머지 2개(`humantime` unmaintained, serde_json RUSTSEC-2026-0659)는 DB 시점·범위 차이이다 |
| Dangerous-Workflow, Token-Permissions, Pinned-Dependencies | zizmor (#3097), actionlint (#3098) | zizmor 가 같은 workflow 를 PR 마다 본다. Scorecard 는 주간 요약이다 |
| SAST | CodeQL (#3095) | CodeQL 이 기본 branch 에 오면 점수가 바뀐다. 고유 finding 은 없다 |
| Dependency-Update-Tool | Dependabot (#3101) | 설정이 기본 branch 에 오면 점수가 바뀐다 |
| Branch-Protection, Code-Review, Signed-Releases, CI-Tests, Maintained | 없음 | Scorecard 만 본다. 1인 저장소 운영 방식 때문에 낮은 check 가 있다 |

- 판정은 `KEEP`이다. 동일 소스·러너 이미지의 활성·비활성 3쌍에서 활성 job p90은 46초였고, 쌍별 증가 p90은 38초였다.
  첫 운영 반복 실행의 job p90은 34초였다. 주간 운영 기록에 브랜치 보호·리뷰·릴리스와 선택 기능의 의존성 범위를 남긴다.
  현재 및 이전 저장소 이름에서 기존 OpenSSF 공개 결과가 없어 읽기 전용 주간 workflow를 유지한다.
  [측정과 판단 기록](../validation/ci-scorecard-pilot-3104.md#비활성-기준군-대조와-유지-결정)

## SBOM (#3103, advisory)

Windows x64 실제 설치 트리와 SBOM의 대조는 [#3103 측정 기록](../validation/ci-windows-desktop-sbom-3103.md)에 있다.

- 상태: `advisory`. 필수 체크가 아니고, coverage 차이가 있어도 PR 을 막지 않는다. 소유자 승인 2026-12-03.
- workflow: `.github/workflows/quality-sbom.yml`. `dev`, `prerelease` 대상 PR 에서 lockfile/manifest(`Cargo.lock`, `Cargo.toml`,
  루트와 `desktop/` 의 `package.json`, `package-lock.json`), `scripts/ci-quality-sbom*`, 정책, 이 workflow 가 바뀔 때 실행한다.
  매주 월요일 03:47 UTC 에 정기 실행한다.
- 도구: Syft 1.56.0 (2026-11-02, 약 한 달 전 release), Linux x64 압축의 sha256 으로 고정한다. 다른 도구를 더하지 않는다.
  Syft 하나로 Cargo.lock 과 npm lockfile 을 모두 읽고, 공식 checksum 이 있다.
- 형식: CycloneDX JSON 하나만 만든다 (spec 1.5~1.7 만 허용). SPDX 는 실제 소비자가 생길 때 추가한다.
- 범위: 아래 lockfile 의 **source inventory** 이다. 배포물의 runtime SBOM 이 아니다. 문서 metadata 에
  `akra:inventory=source-lockfile`, `akra:runtime-claim=false` 를 넣는다.

  | scope | lockfile | 내용 |
  |---|---|---|
  | `rust-workspace` | `Cargo.lock` | 모든 target 과 feature, build 와 dev 의존성을 포함한다. workspace member 는 component 가 아니다 |
  | `desktop` | `desktop/package-lock.json` | npm `scope`: runtime `required`, optional `optional`, dev 전용 `excluded` |
  | `repo-tooling` | `package-lock.json` | 저장소 개발 도구. 배포하지 않는다 |

  `npm/` wrapper 는 lockfile 이 없고 제3자 runtime 의존성이 없다 (platform 패키지는 자기 자신의 alias). `assets/admin/game` 은 배포물이 아니다.
- 신뢰 경계: harness 와 정책은 base commit 에서 읽는다. 각 lockfile(과 manifest)만 빈 임시 디렉터리에 복사해서 검사한다.
  그래서 `.git`, `node_modules`, cache, log, Vault 같은 로컬 상태가 검사 범위에 들어가지 않는다.
  경로의 어느 단계든 link 이면 그 lockfile 을 읽지 않는다 (도구 실패). Syft 설정은 harness 의 고정 설정을 `-c` 로 준다.
  업데이트 확인과 원격 license 조회를 끈다. `SYFT_*` 환경 변수와 GitHub token 을 지우고, `HOME` 을 빈 임시 디렉터리로 바꾼다.
- 정규화: `serialNumber`, `timestamp` 를 지우고, 검사 경로 대신 scope 이름을 쓰고, component 를 purl·source 순으로 정렬한다.
  root `bom-ref` 를 바꿀 때 `dependencies` 의 `ref`/`dependsOn` 도 같이 바꾼다. 그다음 구조를 확인한다: `bom-ref` 가 모두 있고 겹치지 않음,
  component 마다 `type`·`name`, 모든 dependency 참조가 실제 `bom-ref` 를 가리킴. 하나라도 틀리면 도구 실패이다.
  provenance 속성: scope, lockfile 경로와 sha256, source SHA, Syft 버전. 같은 입력이면 byte 단위로 같은 파일이 나온다.
- source: Syft 의 CycloneDX 출력은 npm 의 `resolved` 를 버린다. 같은 실행에서 `syft-json` 도 만들어서 package id 로 `resolved` 를 찾고,
  npm component 에 `externalReferences` (`distribution`) 로 넣는다. Cargo 는 Syft 가 lockfile `source` 를 이미 넣는다.
- 로컬 경로 검사: SBOM 의 문자열 값마다, 임시 경로·source 절대 경로·`HOME` 이 경로 경계(앞: 시작/공백/따옴표/`=`/`:`, 뒤: 끝/`/`/`\`/공백)로
  나타나는지 본다. `/Users/`, `/home/`, `/root/`, `C:\Users\` 로 시작하는 경로도 찾는다. `pkg:npm/root@1.0.0` 같은 purl 이나 URL 경로는 경로가 아니다.
- coverage 판정 (`scripts/ci-quality-sbom.mjs scan`):
  - lockfile 을 직접 읽어서 기대 목록을 만든다: Cargo.lock 의 registry/git 패키지, npm lockfile v2/v3 의 `packages` (link 제외).
    npm lockfile v1 은 지원하지 않는다 (도구 실패).
  - 패키지 identity 는 이름 + 버전 + source(Cargo `source`, npm `resolved`)이다. 같은 이름·버전이라도 registry 와 git 처럼 source 가 다르면
    다른 패키지이고, 하나가 빠지면 `missing` 이다. npm 이 같은 identity 를 여러 `node_modules` 경로에 설치한 것은 component 하나이다 (Syft 도 하나로 낸다).
    scope 는 그중 가장 runtime 에 가까운 것(`required` > `optional` > `excluded`)을 쓴다.
  - SBOM 에 없는 lockfile 패키지(`missing`), lockfile 에 없는 SBOM 패키지(`extra`, scope 자신의 root 패키지 제외),
    중복 identity 는 finding 이다. `missing` 이 있으면 `coverage: partial` 이다. 모두 맞으면 `coverage: source-inventory` 이다.
    `complete` 는 쓰지 않는다. runtime 범위를 증명하지 않기 때문이다.
  - license 가 없는 component 수(`no license`)를 따로 센다. Cargo.lock 에는 license 정보가 없어서 Rust component 는 모두 여기에 들어간다.
    finding 은 아니다. license 판정은 cargo-deny(#3096)와 `THIRD_PARTY_NOTICES` 가 맡는다.
- 게시: 출력 디렉터리는 새로 만들거나 비어 있어야 한다 (이전 실행 파일이 섞이지 않게). 구조·경로 검사를 통과한 SBOM 만 쓴다.
  `manifest.json` 에 scope 마다 파일(없으면 `null`), 실행 상태, missing/extra/중복 수, 오류를 쓰고, `complete` 로 전체 inventory 여부를 밝힌다.
  CI 에서 source commit SHA 를 읽지 못하면 검사하지 않고 도구 실패로 기록한다. 로컬 실행은 `unknown` 으로 기록할 수 있다.
- 자체 시험: 합성 Cargo.lock(registry 2, 같은 이름·버전의 git 1, workspace member 1)과 npm lockfile(runtime, dev, optional,
  같은 identity 의 중첩 설치, 같은 이름·버전의 git source)로 실제 binary 를 실행한다. 정확한 identity 목록, npm source 와 scope,
  두 번 실행한 결과의 동일성, git source 하나만 지운 SBOM 의 검출을 확인한다. 단위 시험은 Syft 1.56.0 실제 출력
  (`scripts/fixtures/ci-quality-sbom/`)도 정규화한다.
  include-dev-dependencies 를 끄거나 `serialNumber` 를 지우지 않으면 자체 시험이 실패하는 것을 확인했다.
- 결과: job summary 표, SBOM 3개, `manifest.json`, `runs.jsonl` 은 artifact `quality-sbom-<run_id>-<attempt>` (7일 보관).
- 기준선 (dev `953daee4c`, macOS 같은 버전 binary, 로컬 1회):

  | scope | component / lockfile | missing | extra | 중복 | license 없음 | npm scope |
  |---|---:|---:|---:|---:|---:|---|
  | rust-workspace | 496 / 496 | 0 | 0 | 0 | 496 | - |
  | desktop | 281 / 280 (+root) | 0 | 0 | 0 | 0 | required 59, excluded 221 |
  | repo-tooling | 7 / 6 (+root) | 0 | 0 | 0 | 0 | excluded 6 |

  Syft 실행 합계 1.7초, wrapper 전체 1.9초. SBOM 크기 합계 약 1.6 MB. 두 번 실행한 결과가 같았다. desktop npm component 280개 모두 source 가 있다.
- npm 배포물: release workflow는 래퍼와 플랫폼 세 종을 `npm pack`으로 각각 한 번 만든다. 게시 경로에서 쓰는
  같은 `.tgz`의 `package.json`을 읽고 SHA-512를 `npm pack` 영수증에 대조한다. CycloneDX 1.6 파일에 SHA-256·SHA-512,
  릴리스 태그·커밋, 대상과 래퍼가 선언한 선택 플랫폼 의존성을 넣는다. `incomplete`는 링크된 Rust 라이브러리와 설치
  트리가 이 목록의 범위 밖임을 나타낸다. 게시된 버전과 bytes가 같은 재실행에서도 같은 파일을 만든다.
  게시 작업이 성공하면 결과를 Actions artifact에 7일간 보관한다. 생성과 업로드 실패는 경고로 기록한다.
  [CycloneDX 1.6 JSON 명세](https://cyclonedx.org/docs/1.6/json/)
- 아직 하지 않은 것 (제안):
  - native release 3 target의 최종 `.tar.gz`에 대한 SBOM 생성. 공개 릴리스 자산에 sidecar를 첨부하기 전 별도 인수.
  - Rust 의 target/feature 별 runtime graph (`cargo metadata --locked` + release flags) 와 `THIRD_PARTY_NOTICES` 교차 검증.
  - Electron 배포물에 실제로 들어간 파일 기준 inventory. 지금 `desktop` scope 는 source lockfile 이다.
  - Attestation(#3102)의 `sbom-path` 연결, cargo-deny/Dependency Review 와 inventory 일관성 비교, A/B 실측 (예산 후보: release p90 추가 `max(60초, 3%)`).

## cargo-mutants (#3105, advisory, 수동·주간)

테스트가 코드 변경(mutant)을 잡는지 측정한다. mutant 마다 crate 를 다시 build 하므로 PR, Dev Gate, CI Gate
에는 넣지 않는다. `Quality Mutation` workflow(`.github/workflows/quality-mutation.yml`)가 수동 실행과 매주
화요일 04:41 UTC 에만 실행된다. 필수 체크가 아니다.

- 범위(pilot): `akra-issue-core`, `akra-verification`. OS, 네트워크, provider 를 쓰지 않고 테스트가 빠르고
  결정적인 crate 이다. 그 밖의 package 는 wrapper 가 거부한다. root crate 의 kernel/vault 로 넓히는 것은
  proposed 이다.
- 실행 방식 (`scripts/ci-quality-cargo-mutants.mjs`):
  - cargo-mutants 27.1.0 을 sha256 으로 고정한다. 옵션은 `--no-config --no-shuffle --baseline run --jobs 1`
    이다. 트리의 `.cargo/mutants.toml` 은 읽지 않는다.
  - toolchain 은 `rust-toolchain.toml` 의 정확한 channel 을 `RUSTUP_TOOLCHAIN` 으로 강제한다. `CARGO_HOME` 은
    temp 아래 전용 디렉터리이고, 물려받은 `CARGO*`, `RUSTC*`, `RUSTFLAGS` 와 GitHub token 은 지운다.
    트리에 `.cargo/config(.toml)` 가 있으면 실행하지 않는다. 기존 CI cache 와 target 은 읽거나 바꾸지 않는다.
  - 예약 실행은 package 마다 이번 주의 shard 1개(round-robin, 4개 중 1개, 0부터 셈)만 실행한다. 4주에
    모든 mutant 를 한 번씩 실행한다. 수동 실행은 package 와 shard(`k/n` 또는 `all`)를 고를 수 있다.
  - 예산: 정책 `timeoutSeconds` 1800초를 package 수로 똑같이 나눈다. job 상한은 30분이다. workflow 는 시작
    시각 + 27분을 deadline(`AKRA_CI_MUTANTS_DEADLINE`)으로 넘기고, 각 package 예산은 deadline 까지 남은 시간
    (2분 예비)을 남은 package 수로 나눈 값보다 크지 않다. 자체 시험은 fixture 마다 최대 3분이다. 그래서 요약과
    artifact 는 job 종료 전에 남는다. 60초보다 적게 남으면 그 package 는 "not run" 기록만 남긴다.
  - 메모리: 끝나지 않는 loop 가 buffer 를 키우는 mutant 가 있다. 프로세스마다 가상 메모리를 8 GiB 로 제한하고
    mutant 의 시험은 20초 뒤 멈춘다. 2026-12-16 과 2026-12-22 예약 실행은 검사 중에
    runner 가 멈춰 artifact 를 남기지 못했다. 메모리 고갈로 추정하지만 확인하지는 못했다. 제한을 넣은 뒤
    shard 4개는 따로 실행하면 모두 끝난다(2026-12-25). 같은 날의 수동 `all` 실행은 8분 뒤 runner 가 다시
    멈췄고 원인을 찾지 못했다. 모든 mutant 가 필요하면 `all` 대신 shard 를 하나씩 실행한다.
  - mutated code 는 cargo-mutants 의 temp 복사본에만 있다. `mutants.out` 원본(log, diff)은 실행 뒤 항상
    지우고, 기록에는 정제한 결과만 남긴다.
- 결과 판정:
  - caught, missed, timeout, unviable, failure(분류되지 않은 결과)를 따로 센다. 점수는 완료한 mutant 의
    caught / (caught + missed) 이다. timeout 은 caught 로 세지 않는다.
  - 분모는 `mutants.json` 의 발견 목록이다 (upstream `total_mutants` 는 완료한 수만 센다). 기록에는
    `discovered`, `completed`, `notRun` 과 점수 범위(`scoreScope`: package / shard / partial)를 남긴다.
    발견 목록과 결과의 중복·누락, 정상 종료인데 미완료 mutant 가 있는 경우는 도구 실패이다.
  - failure 가 하나라도 있으면 도구 실패이다. upstream 은 이 경우에도 exit 0 을 낼 수 있다.
  - provenance: 기록마다 source commit, tree, checkout clean 여부, 발견 mutant 집합 digest
    (`mutantSetDigest`), toolchain, shard 를 남긴다. 주간 shard 는 commit, tree, digest 가 같을 때만 한
    package 의 전체 결과로 합칠 수 있다. 기본 브랜치가 전진하면 합치지 않는다.
  - missed mutant 가 finding 이다. 파일과 줄에 warning annotation 을 남긴다. advisory 라서 job 을
    실패시키지 않는다.
  - 다음은 도구 실패이다: mutation 전 baseline 실패(exit 4), `outcomes.json` 이 없거나 형식이 다름,
    종료 코드와 결과가 맞지 않음. 고정 binary 로 확인한 규칙: timeout 이 하나라도 있으면 missed 가 있어도
    exit 3 이다.
  - 예산을 다 쓰거나 취소되면 execution 은 `timeout`/`cancelled`, coverage 는 `partial` 이다. 실행한 부분의
    수치와 남은 수(`notRun`)를 남기고, package 전체 점수를 주장하지 않는다. shard 실행과 timeout 이 있는
    실행도 `partial` 이다.
- 자체 시험: 격리 fixture crate 에서 강한 테스트(caught), 아무것도 확인하지 않는 테스트(missed), 무한
  loop 를 만드는 mutant(timeout)가 모두 나와야 한다. baseline 이 실패하는 fixture 는 도구 실패여야 한다.
- 결과 확인: Actions → `Quality Mutation` 실행의 job Summary 표, annotation, artifact
  `quality-mutation-<run_id>-<attempt>` 의 `runs.jsonl`(missed mutant 목록 포함).
- 로컬 기준선 (dev `953daee4c`, macOS, cargo-mutants 27.1.0 x86_64 binary, Rust 1.95.0):

  | 범위 | mutant | caught | missed | timeout | unviable | 점수 | 시간 |
  |---|---:|---:|---:|---:|---:|---:|---:|
  | 자체 시험 fixture | 9 | 4 | 4 | 1 | 0 | 0.50 | 14초 (두 fixture) |
  | `akra-verification` shard 0/8 | 32 | 16 | 15 | 0 | 1 | 0.52 | 101초 |
  | `akra-issue-core` shard 0/2, 예산 70초 (소진 시험) | 33 / 175 완료 | 21 | 8 | 0 | 4 | 0.72 (partial) | 70초 |

  - 전체 mutant 수: `akra-issue-core` 350, `akra-verification` 254.
  - missed 15개는 대부분 validate 함수의 경계 비교(`>` → `>=`)와 `Ok(())` 대체이다. 테스트 보강 후보이며,
    제품 소스와 테스트는 별도 review PR 에서만 고친다.
  - 제한: cargo-mutants 는 mutant 가 있는 package 의 테스트만 실행한다. root crate 의 테스트가
    `akra-verification` 코드를 확인하는 경우도 missed 로 나온다. 그래서 missed 는 "그 crate 자신의 테스트가
    잡지 못함"을 뜻한다. root 테스트까지 포함한 비교(`--test-package`)는 비용을 측정한 뒤 정한다 (proposed).
- 생존 mutant 테스트 보강과 재검증 (2026-12-08, Windows 로컬, cargo-mutants 27.1.0 Windows binary, Rust 1.95.0,
  `--no-config --no-shuffle --baseline run --jobs 1 --file crates/verification/src/verification/validation.rs`):

  | 상태 | mutant | caught | missed | 점수 | 시간 |
  |---|---:|---:|---:|---:|---:|
  | 보강 전 (dev `f6bdc0446`) | 39 | 30 | 9 | 0.77 | 87초 |
  | 보강 뒤 | 39 | 39 | 0 | 1.00 | 67초 |

  - missed 9개: `validate_time` 의 128 bytes 경계 2, `TaskVerificationAttempt::validate` 의 `Ok(())` 대체 1과 `||`→`&&` 1,
    `duration_ms` 경계 2, `evidence_revision` 의 `||`→`&&` 1과 경계 2.
  - `crates/verification/src/verification/tests.rs` 에 경계값(정확히 상한, 상한 + 1, 0)과 잘못된 attempt 식별자 시험을 더했다.
    제품 코드는 바꾸지 않았다. equivalent mutant 는 없었다.
- Linux 실측 (2026-12-11): `prerelease@bd998c869d02`에서 두 crate의 `0/128` 샤드를 실행했다.
  Rust 1.95.0과 cargo-mutants 27.1.0을 사용했다. 두 baseline이 통과했고 작업은 51초에 끝났다.
  `akra-issue-core`의 3개 변이 중 1개를 검출했고 1개가 남았다. `akra-verification`은 3개 중 2개를
  검출했다. 각 crate에서 컴파일할 수 없는 변이는 1개였다. 이 값은 실행한 샤드에 해당한다.
  [실행과 결과 파일](https://github.com/RefinedStone/akra-desktop/actions/runs/48706534510)
- 위 실행에서 남은 `IssueRepositoryReference::contains` 변이에는 공급자, 서버, 저장소, 프로젝트를 각각
  바꾸는 테스트를 추가했다. `8005213596bb`에서 `akra-issue-core` 테스트 55개가 모두 통과했다.
  WSL2 Linux에서 같은 Rust와 cargo-mutants 버전으로 같은 변이 집합을 14.12초에 다시 검사했다.
  컴파일 가능한 2개를 모두 검출했고 컴파일할 수 없는 1개를 기록했다.
  GitHub 러너와 WSL2의 시간은 별도 관측값이다.
- 아직 하지 않은 것 (proposed): 같은 SHA 의 A/B 3쌍(cold/warm), `--in-diff` 로 PR diff 만 보는 모드,
  equivalent mutant 예외(이유, 리뷰, 만료) 관리.

## Dependabot version updates (#3101, advisory)

`.github/dependabot.yml` 은 의존성 버전 업데이트 PR 을 `dev` 로 연다. Dependabot 은 PR 을 열기만 하고 머지하지 않는다.
사람이 리뷰하고 `Dev Gate` 를 통과한 PR 만 일반 dev 경로로 머지한다.

- 적용 시점: GitHub 은 이 파일을 default branch(`prerelease`)에서 읽는다. dev 에 머지한 뒤 `Promote Prerelease` 로 승격되어야 동작한다.
- 대상과 일정 (모두 weekly, Asia/Seoul 09:00, 요일을 나눈다):

  | ecosystem | directory | 요일 | 그룹 (minor + patch) |
  |---|---|---|---|
  | cargo | `/` (workspace 와 `Cargo.lock` 하나) | 월 | `cargo-minor-patch` |
  | npm | `/` (저장소 개발 도구) | 화 | `repo-tooling-minor-patch` |
  | npm | `/desktop` | 수 | runtime 과 development 를 따로 묶는다 |
  | github-actions | `/` | 목 | `actions-minor-patch` |

- PR 수: ecosystem 항목마다 열린 PR 은 최대 2개이다. major 업데이트는 그룹에 넣지 않아서 각각 따로 PR 이 열리고, 각각 리뷰한다.
- 버전 갱신 PR의 자동 rebase는 비활성화한다. 충돌이 생기면 검토자가 필요한 PR의 rebase를 요청한다. 변경 전에 열린 PR에는 GitHub의 30일 전환 기간이 적용된다. [Dependabot rebase 설정](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference#rebase-strategy)
- cooldown: 새 버전이 나온 뒤 기다리는 날짜이다. major 30일, minor 14일, patch 7일, 그 밖 7일, GitHub Actions 14일. 저장소가 도구를 약 한 달 된 버전으로 고정하는 관행에 맞춘다. cooldown 은 보안 업데이트에 적용되지 않는다.
- label 은 쓰지 않는다 (`labels: []`). 기본 `dependencies` label 이 저장소에 새로 생기지 않는다.
- commit 접두사는 `chore(deps)` 이다.
- 제외:
  - `npm/`: optional platform package 는 release staging 에서 만든다. 수동 lockfile 도 없다.
  - `assets/admin/game`: 비공개 build 도구이다. 필요하면 나중에 추가한다 (제안).
- GitHub Actions 업데이트는 commit SHA 고정과 같은 줄의 tag 주석을 유지한다. 리뷰할 때 새 SHA 가 해당 release 의 commit 인지, 새 권한이 생겼는지 확인한다.
- Dependabot security updates 는 켜지 않는다. 보안 PR 은 default branch(`prerelease`)를 대상으로 열리는데, 이것은 승격 정책과 맞지 않는다. 취약점 수정은 dev 의 일반 PR → main 확인 → 승격 경로로 한다. Dependabot alerts 는 켜져 있다.
- 상위 패키지가 수정 버전을 아직 허용하지 않으면 npm `overrides` 로 취약한 범위만 올린다. `desktop/packaging` 은 `electron-builder` 26.18 이 쓰는 `tar` 7, `minimatch` 9와 10, `semver` 7.7 을 이렇게 올린다. `electron-builder` 가 수정 버전을 직접 요구하면 해당 항목을 지운다. 바꾸면 `npm run package:tunnel` 로 설치 파일을 만들어 확인한다. 이 경로는 PR CI 에 없다. `node-gyp` 12.4 의 내려받기는 `tar` 8 에서 실패한다(스트림 추출). 지금은 `npmRebuild: false` 라서 쓰지 않는다. native 모듈을 다시 빌드하도록 바꾸면 이 항목을 먼저 해결한다.
- bot PR 과 gate:
  - `Dev PR Checks` 는 secret 을 쓰지 않고 `contents: read` 이다. 그래서 Dependabot PR 에서도 그대로 실행되고, `Dev Gate` 는 필수 체크로 남는다.
  - Sonar PR 분석과 CodeQL 업로드는 Dependabot PR 에서 건너뛴다 (기존 동작).
  - `pull_request_target` 으로 우회하지 않는다.
- 정책: `placement: "settings"` 도구는 binary 를 실행하지 않는다. `validatePolicy` 는 승인 기록, `config` 경로, `benchmark: false` 를 요구하고 version, pin, 종료 코드는 요구하지 않는다.
- 측정 계획 (제안):
  - 첫 실제 PR 묶음과 재검증 비용은 [#3101 관측 기록](../validation/ci-dependabot-pilot-3101.md)에 있다.
  - 승격 뒤 첫 2주 동안 PR 수/주, 그 PR 들이 일으킨 CI runner 시간, 중복 PR, 리뷰 부담을 기록한다.
  - 제안 예산: 주당 PR 3개 이하, 또는 기존 runner 시간 +10% 이하.
  - 넘으면 그룹, 주기, limit 을 조정한다. 가치가 낮은 ecosystem 은 version update 만 끈다.
  - `node scripts/ci-quality-dependabot-report.mjs RefinedStone/akra-desktop <시작 UTC> <종료 UTC>`로 조회한다. 시각은 `YYYY-MM-DDTHH:mm:ssZ`로 지정한다. 시작은 포함하고 종료는 제외한다.
    보고서는 기간에 생성된 Dependabot PR과 `Dev PR Checks` 실행을 보여 준다. 실행의 최초 생성 시각을 기준으로 매칭하고, 조회 시점까지 확인한 각 재실행 attempt도 합산한다.
    열린 PR 수는 관측 종료 시각 전에 만들어졌으며 조회 시점에도 열린 PR을 센다.
    실행 중이거나 job 시간이 빠진 attempt와 연결되지 않은 bot 실행은 따로 표시한다. runner 초는 job 실행 시간의 합이다. 별도 자문 workflow, 병합 뒤 CI, 사람의 리뷰 시간, 보안 경고 중복은 이 합에 포함하지 않는다.

## Artifact Attestation (#3102, advisory)

`Release Native Assets` 의 `build-native-assets` job 이 native 배포물의 build provenance 를 발급한다.

- 대상(subject): target 3개(linux-x86_64, windows-x86_64, macos-aarch64) 각각의 최종 `tar.gz` 와 `.sha256` 파일.
  `verify_native_release.sh` 와 smoke 시험을 통과한 바로 그 파일이고, upload 전에 발급한다.
  다운로드한 파일을 다시 증명하지 않는다. 재압축과 추가 build 는 없다.
- action: `actions/attest-build-provenance` v4.2.2 를 commit SHA 로 고정한다(내부 `actions/attest` 도 SHA 고정).
  정책 항목 `attestation` 의 `pin` 과 workflow 의 SHA 가 같은지 시험이 확인한다.
- 실행 조건: `v*` tag push 로만 실행되고, `validate-release` 가 tag 가 `prerelease` 의 commit 인지 먼저 확인한다.
  PR, fork, branch push 에서는 실행되지 않는다.
- 권한: `id-token: write` 와 `attestations: write` 는 build job 에만 있다. 이 job 에는 npm token 과
  `contents: write` 가 없다. publish job 의 권한은 바꾸지 않았다.
- 재실행: 플랫폼별 아티팩트 이름에 빌드 시도를 넣는다. 별도 읽기 전용 job이 현재 실행의 job 기록에서
  플랫폼마다 가장 최근에 성공한 빌드 시도를 확인한다. 가장 최근 시도가 실패했거나 해당 아티팩트가
  없으면 발행을 중지한다. 이전 시도에서 성공한 플랫폼은 같은 실행과 소스 SHA에 속할 때 재사용할 수 있다.
  GitHub가 재사용한 작업의 기록을 복제하면 러너 ID와 작업·업로드 시각을 대조해 실제 업로드 시도를 찾는다.
  [GitHub 재실행 계약](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs)
- npm과 GitHub Release job은 선택한 세 아티팩트 ID를 내려받는다. 발행용 디렉터리를 만들기 전에 내부
  영수증의 태그, 소스 SHA, 실행 ID, 플랫폼과 생산 시도를 확인한다. 압축 파일과 체크섬 파일의 SHA-256도 대조한다.
  발행 폴더에는 기존 압축 및 체크섬 파일만 둔다. 선택 job 로그에 아티팩트 ID와 GitHub가 제공한 SHA-256을 남긴다.
  [아티팩트 ID 다운로드](https://github.com/actions/download-artifact/blob/d3f86a106a0bac45b974a628896c90dbdf5c8093/README.md#download-artifacts-by-id)
- advisory: attestation step 은 `continue-on-error: true` 이다. 실패하면 warning annotation 과 job summary 에
  `not attested` 로 남고, release 는 계속된다. 필수(fail-closed)로 바꾸는 것은 A/B 측정 뒤 소유자 승인 사항이다.
- 검증 (release 뒤, 내려받은 파일에서):

  ```bash
  bash scripts/verify_native_attestation.sh --tag v1.2.3 --commit <release commit SHA> \
    akra-ade-1.2.3-x86_64-unknown-linux-gnu.tar.gz akra-ade-1.2.3-x86_64-unknown-linux-gnu.tar.gz.sha256
  ```

  GitHub CLI 2.102.0 이상이 필요하다. 이 버전부터 workflow 경로와 `source-ref`를 정확히 대조한다. [GitHub CLI 2.102.0 릴리스](https://github.com/cli/cli/releases/tag/v2.102.0)
  내부적으로 `gh attestation verify` 를 `--repo`, `--signer-workflow`(release workflow), `--source-ref refs/tags/<tag>`,
  `--source-digest <commit>`, `--deny-self-hosted-runners` 로 실행한다. 한 바이트라도 바뀐 파일은 거부된다.
- 공개 범위: 공개 저장소의 attestation 은 Sigstore 공개 투명성 로그에 남고 지울 수 없다. 내용은 파일 digest,
  저장소, workflow, commit, tag, run 정보이다. OS 코드 서명이나 macOS notarization 을 대신하지 않는다.
- 아직 하지 않은 것 (proposed):
  - 실제 발급과 `gh attestation verify` 성공은 승인된 정상 release 에서 한 번 확인한다. PR 에서는 발급하지 않는다.
  - 변조 fixture(한 바이트, 다른 signer workflow, 다른 tag/commit) 검증, release A/B 3쌍 pilot
    (제안 예산: p90 추가 시간 <= max(60초, release 시간의 3%)), SBOM(#3103) predicate 연결.

### npm 배포물의 출처 검증

`publish-npm`은 새 npm tarball을 `--provenance`로 발행한다. 다음 명령은 발행 후
공개 npm 레지스트리에서 래퍼와 Linux, macOS, Windows 세 플랫폼의 정확한 버전을 검증한다.
태그와 커밋에는 검증하려는 GitHub 릴리스의 값을 사용한다.

```bash
node npm/scripts/verify-npm-release-provenance.mjs --tag v1.2.3 --commit "<release commit SHA>"
```

이 명령은 `--include-attestations`를 지원하는 npm CLI가 필요하다. 검증기는 임시 디렉터리에
라이프사이클 스크립트 없이 패키지를 내려받는다. `npm audit signatures`가 검증한 publish 및
provenance 증명의 SHA-512를 설치한 tarball의 무결성 값과 대조한다. GitHub OIDC 발급자,
GitHub 호스팅 러너, 릴리스 워크플로, 태그, 커밋을 확인한다. 네 버전 중 하나라도 검증에
실패하면 종료 코드 1을 반환한다. [npm 출처 증명 검증](https://docs.npmjs.com/viewing-package-provenance/)

공개 `v1.3.5`의 네 npm 버전에는 출처 증명이 없다. 네 패키지의 실제 발급과 검증 성공은
첫 승인된 정상 릴리스에서 확인한다.

## 1차 실측과 판정 초안 (#3107, proposed)

2026-12-03 에 PR 실행 기록으로 첫 Linux A/B 증거를 모았다. 원자료와 표본 한계는
[ci-quality-ab-20261203](../validation/ci-quality-ab-20261203.md) 에 있다. 기준선은 같은 head SHA 의
`Dev PR Checks` 이다 (runner 중앙값 3.3분). 아래 판정은 초안이다. 최종 KEEP/REMOVE 는 소유자가 정한다.

| 도구 | 추가 runner 분 (중앙값) | 증거 | 초안 |
| --- | --- | --- | --- |
| actionlint | 0.25 | 기존 shellcheck 5개 반복 (style/info) | KEEP. 기존 5개를 고치면 신호가 깨끗해진다 |
| zizmor | 0.25 | 기존 finding 12개 반복, 위험 미판정 | KEEP. 12개 검토가 남았다 |
| cargo-deny | 0.52 | 실제 탐지 19개 → 7개 (#3139, #3148) | KEEP |
| jscpd | 0.41 | 신규 복제 실제 탐지 (#3138 근거), 오탐 0 | KEEP |
| Dependency Review | 0.22 | 오탐 2건 (`akra-tunnel-core` unlicensed) | KEEP. 내부 git 의존성 예외가 필요하다 |
| SBOM | 0.36 | inventory 일치, Rust 라이선스 496/496 미확인 | KEEP. 라이선스 공백은 후속 |
| Gitleaks | 0.33 | PR 범위 0건, 전체 history 실행 표본 없음 | KEEP. 주간 전체 실행 표본이 남았다 |
| CodeQL | 14.8 (Rust 11.8) | 기존 alert 15개 반복, 11/11 run 이 Dev Gate 보다 중앙값 7분 늦게 끝남 | 보류. Rust 를 주간·승격 전용으로 옮기는 안을 검토한다 |
| Scorecard, cargo-mutants, benchmark | 없음 | 기본 branch 에서만 실행. 승격 전 run 0 | 판정 보류 |
| Dependabot, Attestation | 없음 | 승격과 첫 release 전 증거 없음 | 판정 보류 |

#3142 이전의 Gitleaks 18건, CodeQL 8건 실패는 모두 수정 전 run 이다. 수정 뒤 실패는 0건이다.

## 아직 하지 않은 것

- v3 A/B/C의 실제 반복 pilot, 필요한 최소 쌍과 cold/warm 증거. harness 구현과 단위 시험만으로 baseline 수치나 최종 KEEP을 확정하지 않는다.
- 예산과 실험 상한의 소유자 승인.
- 실제 실행이 확인되지 않은 benchmark/Scorecard/cargo-mutants pilot과 Dependabot 2주 관찰. 등록/실행 가능 여부는 각 workflow에서 다시 확인한다.
- 소유자의 KEEP/REMOVE 최종 판정, 예산 승인, rollback 연습.
