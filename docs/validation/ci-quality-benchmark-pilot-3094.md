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

A/C에서는 `order=AC`와 `candidate_set=static-candidates-v1`을 사용한다. 각 비교에서 표본은 한 쌍이다. 백분위, 비용 절감, 후보 도입 효과는 표본이 더 필요하다. 후보별 반복, warm 캐시, 대표 PR 관측과 최종 조합 판정은 #3092의 하위 이슈 및 #3107에 남아 있다.
