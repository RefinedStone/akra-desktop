# CI 품질 측정 첫 실행 (#3094)

2026년 12월 10일 KST에 `prerelease`의 `Quality Benchmark`를 수동 실행했다. 기존 Dev Gate와 별도의 작업에서 정적 검사만 실행했다. Rust 컴파일과 개발 PR 재실행은 없었다.

## 동일성

- 측정 하네스 `bd998c869d0200224469e01901acf870408b0b66`
- 제품 소스 `13a99d0539d1c177e537b4e8321eacf6367b1e98`, 기준 `44c1d253110423b623942223d573468db33eaecc`, 트리 `d2b437963594c5600f8fdc8a5022a294194c9c10`
- `workflow` 변경, `cold` 캐시, Linux x64 `ubuntu26` 이미지 `20261129.15.1`, Node `22.23.5`

## A/B 관측

| 모드 | 선택 | 후보 준비 | 후보 검사 | 후보 전체 | GitHub job 전체 | 실행 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| A | 기준 | 0초 | 0초 | 0초 | 16초 | [48429430213](https://github.com/RefinedStone/akra-desktop/actions/runs/48429430213) |
| B | actionlint와 ShellCheck | 0.362초 | 0.834초 | 1.196초 | 16초 | [48429599002](https://github.com/RefinedStone/akra-desktop/actions/runs/48429599002) |

두 실행 모두 attempt 1에서 성공했다. `ci-quality-bench.mjs compare`는 소스, 기준, 정책, runner와 실행 문맥이 일치하는 한 쌍으로 인정했다. 후보 전체 시간은 단조 시계로 측정했고, job 전체 시간은 GitHub jobs API의 시작과 종료 시각의 차이다.

## A/C 관측

| 모드 | 선택 | 후보 준비 | 후보 검사 | 후보 전체 | GitHub job 전체 | 실행 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| A | 기준 | 0초 | 0초 | 0초 | 18초 | [48429710411](https://github.com/RefinedStone/akra-desktop/actions/runs/48429710411) |
| C | `static-candidates-v1` | 12.745초 | 4.920초 | 17.665초 | 36초 | [48429856756](https://github.com/RefinedStone/akra-desktop/actions/runs/48429856756) |

정적 검사 조합에는 actionlint와 ShellCheck, Gitleaks, jscpd, zizmor가 들어 있다. 두 실행 모두 attempt 1에서 성공했다. 비교 도구는 한 쌍을 인정했다. 하네스 단위 시험은 Windows에서 52개 통과했고 3개를 건너뛰었다.

## 재현과 판정 범위

같은 하네스에서 `scenario=workflow`, `cache_cohort=cold`, `order=AB`와 `tool=actionlint`를 지정한다. 같은 pair ID와 두 소스 SHA를 전달하고 A 완료 뒤 B를 시작한다. 각 실행의 `observation.json`을 배열로 저장해 비교에 사용한다. [운영 절차](../reference/ci-quality.md#측정-workflow)

```sh
node scripts/ci-quality-bench.mjs compare observations.json comparison.json summary.md
node scripts/ci-quality-bench.mjs compare observations-ac.json comparison-ac.json summary-ac.md --modes A,C
```

A/C에서는 `order=AC`와 `candidate_set=static-candidates-v1`을 사용한다. 최초 A/B와 A/C의 표본은 각각 한 쌍이다. 추가 A/B 결과는 아래에 기록한다. warm 캐시, 대표 PR 관측과 최종 조합 판정은 #3092의 하위 이슈 및 #3107에 남아 있다.

## Actionlint와 ShellCheck cold 반복 측정 (#3098)

2026-12-10 KST에 위와 같은 소스·기준·하네스·정책·lockfile 및 runner 이미지에서 cold 4쌍을 추가했다. 첫 A/B를 재사용해 총 5쌍이다. `ci-quality-bench.mjs`는 AB 3쌍과 BA 2쌍을 모두 인정했다. Linux x64 `ubuntu26` 이미지 `20261129.15.1`과 Node `22.23.5`를 사용했다. 각 실행은 attempt 1이었다. 이 하네스는 정적 검사와 측정만 실행한다.

| 순서 | A 실행 | B 실행 | B 준비와 검사 | job 전체 A / B |
| --- | --- | --- | ---: | ---: |
| AB | [48429430213](https://github.com/RefinedStone/akra-desktop/actions/runs/48429430213) | [48429599002](https://github.com/RefinedStone/akra-desktop/actions/runs/48429599002) | 1.196초 | 16 / 16초 |
| AB | [48512287225](https://github.com/RefinedStone/akra-desktop/actions/runs/48512287225) | [48512400212](https://github.com/RefinedStone/akra-desktop/actions/runs/48512400212) | 1.247초 | 24 / 19초 |
| BA | [48512764611](https://github.com/RefinedStone/akra-desktop/actions/runs/48512764611) | [48512670416](https://github.com/RefinedStone/akra-desktop/actions/runs/48512670416) | 1.250초 | 21 / 20초 |
| AB | [48512871794](https://github.com/RefinedStone/akra-desktop/actions/runs/48512871794) | [48512976964](https://github.com/RefinedStone/akra-desktop/actions/runs/48512976964) | 1.007초 | 23 / 19초 |
| BA | [48513206293](https://github.com/RefinedStone/akra-desktop/actions/runs/48513206293) | [48513065959](https://github.com/RefinedStone/akra-desktop/actions/runs/48513065959) | 0.971초 | 23 / 33초 |

- 후보 준비와 검사의 중앙값은 1.196초, p90은 1.250초였다. 준비 p90은 0.466초, 검사 p90은 0.853초였다. B job 전체 p90은 33초이고 쌍별 job 증가량 p90은 10초였다. 대기시간 차이의 p90은 2초였다. 대기는 GitHub run 생성부터 job 시작까지로 계산했다. cold 예산 45초의 범위 안이다. 표본이 5쌍이므로 p90은 이 표본의 최대값과 같다.
- 추가로 실행한 BA 한 쌍은 각 job이 성공했다. runner 이미지는 [B의 `20261129.15.1`](https://github.com/RefinedStone/akra-desktop/actions/runs/48511781489)과 [A의 `20261207.23.1`](https://github.com/RefinedStone/akra-desktop/actions/runs/48512016002)로 달랐다. 비교 도구가 이 쌍을 거절했고 위 집계에서 제외했다. 이번 새 실행 10건에서 소비한 runner 시간은 제외한 두 실행을 포함해 총 224초였다.
- B의 다섯 검사에서 신규 보고는 0건이었다. 같은 소스의 [정적 검사 조합](https://github.com/RefinedStone/akra-desktop/actions/runs/48429856756)에서 zizmor는 경고를 보고했고 actionlint는 0건이었다. [기존 자체 시험](https://github.com/RefinedStone/akra-desktop/actions/runs/48445321559/job/148807303108)에서는 잘못된 needs·표현식·이벤트·출력과 ShellCheck 인용 오류를 검출했고 정상 대조군은 0건이었다. [문서 전용 PR #3373](https://github.com/RefinedStone/akra-desktop/pull/3373)은 Quality Fast를 건너뛰었다.

현재 하네스는 확인된 공유 캐시 복원이 없어 warm 비교를 거절한다. 생산 PR의 gate 증가량, warm 15초 예산, 통합 유지 판정은 [#3098](https://github.com/RefinedStone/akra-desktop/issues/3098)과 [#3107](https://github.com/RefinedStone/akra-desktop/issues/3107)에 남아 있다.

## 로컬에서 바이너리를 재사용한 반복 측정 (#3098)

2026-12-10 KST에 Ubuntu 24.04.2 x64 WSL2에서 위 소스 트리와 하네스 커밋을 다시 사용했다. Node `24.14.1`과 WSL2 커널 `6.18.58.1`에서 실행했다. `ci-quality-actionlint.mjs install`로 actionlint `1.7.12`와 ShellCheck `0.11.0`을 한 번 설치했다. 준비 실행 한 회를 제외한 뒤 같은 Node 프로세스에서 A는 검사를 건너뛰고 B는 `scan(policy, source, binaries)`를 실행했다. 각 호출의 전후 시각을 `performance.now()`로 측정했다.

| 순서 | A (ms) | B (ms) |
| --- | ---: | ---: |
| AB | 0.001 | 203.055 |
| BA | 0.000 | 169.138 |
| AB | 0.000 | 181.645 |
| BA | 0.001 | 183.091 |
| AB | 0.001 | 182.897 |

B 중앙값은 182.897ms, 이 표본의 p90은 203.055ms였다. 각 B 실행은 워크플로 20개를 읽고 ShellCheck 사용을 확인했다. 발견 사항은 0건이었다. 새 GitHub Actions 실행과 Rust 컴파일은 각각 0회였다.

정책 digest는 `sha256:ff387f0b0887278d9092c16a7b0182f7474f913771ded110c0b829bb894994c2`였다. 바이너리 SHA-256은 actionlint `c872d6db8c6bf83a8eaa704fc93999f027d55dffbc63b8a6abdccb47df5f4cd4`, ShellCheck `4da528ddb3a4d1b7b24a59d4e16eb2f5fd960f4bd9a3708a15baddbdf1d5a55b`였다.

측정 범위는 설치가 끝난 로컬 검사 호출이다. GitHub 공유 캐시의 복원 시간과 warm job 전체 시간은 별도 인수 항목이다. [#3098](https://github.com/RefinedStone/akra-desktop/issues/3098)
