# CI·Sonar·품질 도구 실운영 관측 (2026-12-08)

관련: #2690, #2911, #3085, #3090, #3091, #3190, #3092, #3094–#3107.

- 수집: 2026-12-07T22:00:05.064Z (UTC), 기준 dev c619e5fd0f526d6569fb0cade2b6022548ed6c29. GitHub Actions API 읽기 전용.
- 선정: 작업 전 최신 성공 Dev PR Checks의 서로 다른 PR 10개, 성공한 Dev After-Merge의 서로 다른 source 3개. 실패를 제외한 표본이므로 전체 실패율의 분모가 아니다.
- 정확한 head SHA, source tree, workflow run/attempt, job ID 및 결론/시각을 [정규화 JSON](ci-live-observation-20261208.json)에 보존했다. PR base는 조회 시점 값이며 역사적 실행 checkout의 base/harness로 단정하지 않는다.
- GitHub labels는 실제 runner image/version을 증명하지 않는다. cache hit, historical harness revision, queue, 실제 청구량 미확인. matched A/B/C 및 기준선 대비 증분은 계산하지 않는다. 기존 2026-12-03의 관측과 2026-12-07의 고정 후보 검증 기록은 변경하지 않는다.

## 1. 실제 gate 및 scanner 관측

초 단위. gate wall은 attempt 1 생성부터 성공 gate 완료까지(대기 포함), scanner job은 시작부터 종료까지, runner 합은 완료된 job 점유 시간의 합이다. Scan finish − gate finish는 두 독립 workflow 종료 시각 차이이며 **Dev Gate 지연의 인과 효과가 아니다**.

| 범위 | Gate wall (n) 중앙값 / p95 | Gate runner (n) 중앙값 / p95 | 최신 same-head Sonar job (n) 중앙값 / p95 | 최신 scan finish − gate finish (n) 중앙값 / p95 |
| --- | ---: | ---: | ---: | ---: |
| dev PR | (10) 411.5 / 492.0 | (10) 439.0 / 566.0 | (3) 276.0 / 339.0 | (3) 66.0 / 144.0 |
| dev push | (3) 164.0 / 460.0 | (3) 156.0 / 567.0 | (3) 347.0 / 378.0 | (3) 398.0 / 430.0 |

이 표의 Sonar는 최신 동일-head 실행에서 실제 제출에 성공한 표본만 사용한다. PR 7개의 eligibility-only 실행은 scan timing에서 제외한다. 앞선 실제 성공 제출까지 포함한 PR 10개 표본은 아래 별도 표에 있다.

| PR / push | Source | Dev run | Gate wall | Sonar run | Scan job | 종료 차이 |
| --- | --- | --- | ---: | --- | ---: | ---: |
| #3286 | 5d3c79ecffd1 | [47917038459/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47917038459/attempts/1) | 136.0 | [47917038360/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47917038360/attempts/1) | 276.0 | 144.0 |
| #3285 | 5845e43eafdd | [47910818438/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47910818438/attempts/1) | 156.0 | [47910818412/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47910818412/attempts/1) | 219.0 | 66.0 |
| #3283 | 8840941cfaba | [47887196768/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47887196768/attempts/1) | 118.0 | [47891572779/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47891572779/attempts/1) | — | — |
| #3260 | d717b678f1b7 | [47877998678/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877998678/attempts/1) | 479.0 | [47882289229/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47882289229/attempts/1) | — | — |
| #3271 | 9846732d0c6d | [47877985114/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877985114/attempts/1) | 492.0 | [47883610901/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47883610901/attempts/1) | — | — |
| #3282 | a6938f2ee323 | [47877837186/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877837186/attempts/1) | 454.0 | [47877837629/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877837629/attempts/1) | 339.0 | -111.0 |
| #3281 | 3508abfeebec | [47876172211/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47876172211/attempts/1) | 463.0 | [47879423503/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47879423503/attempts/1) | — | — |
| #3280 | d8448705370d | [47871385769/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47871385769/attempts/1) | 432.0 | [47875864431/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47875864431/attempts/1) | — | — |
| #3279 | df434d11dc1e | [47820983285/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47820983285/attempts/1) | 391.0 | [47882137465/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47882137465/attempts/1) | — | — |
| #3278 | 204c02347bbc | [47820020643/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47820020643/attempts/1) | 138.0 | [47823863452/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47823863452/attempts/1) | — | — |
| dev push | c619e5fd0f52 | [47921815185/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47921815185/attempts/1) | 129.0 | [47921815232/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47921815232/attempts/1) | 378.0 | 430.0 |
| dev push | 43d999e24708 | [47916323651/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47916323651/attempts/1) | 164.0 | [47916323632/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47916323632/attempts/1) | 347.0 | 398.0 |
| dev push | 37f5b341a6d4 | [47891291687/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47891291687/attempts/1) | 460.0 | [47891291697/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47891291697/attempts/1) | 333.0 | 37.0 |

p95는 nearest-rank 관측값으로 작은 표본에서는 최대값이다. Sonar 제출 성공은 서버 compute, PR decoration 성공 또는 품질 gate 통과와 동일하지 않다. 외부 Sonar check metadata가 완전 조회된 경우 JSON에 따로 남겼다.


### 같은 head의 선행 분석과 뒤따른 eligibility 실행 구분

최신 same-head workflow 기준 실제 scan 제출 성공은 PR 3/10개다. 나머지 7개는 eligibility job 성공·scan job 생략으로 관측됐다. 이것을 분석 실패 또는 분석 성공으로 바꾸지 않는다. 실제 분석의 역사 증거를 버리지 않기 위해 앞선 같은 repository/head SHA/head branch의 Sonar workflow와 exact attempt job까지 다시 조회했다. 제출 step 성공을 확인한 실행 중 Dev PR run 생성 시각에 가장 가까운 것을 선택하고, 동률은 run ID로 결정했다. 최신 생략 실행과 모든 앞선 후보의 결과를 JSON에 함께 보존했다.

실제 제출을 확인한 서로 다른 PR: **10/10**. Scan job 중앙값 / p95는 274.5 / 339.0초, 제출 step은 253.5 / 315.0초, scan 종료와 gate 종료 차이는 -134.5 / 184.0초다. 이는 동일 head의 관측이며, 동일 workflow revision·base·runner·cache 조건의 인과 비교가 아니다.

| PR | 실제 제출 run/attempt | Scan job (초) | 종료 차이 (초) | 최신 scan |
| --- | --- | ---: | ---: | --- |
| #3286 | [47917038360/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47917038360/attempts/1) | 276.0 | 144.0 | success |
| #3285 | [47910818412/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47910818412/attempts/1) | 219.0 | 66.0 | success |
| #3283 | [47887196813/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47887196813/attempts/1) | 273.0 | 159.0 | skipped |
| #3260 | [47877998759/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877998759/attempts/1) | 293.0 | -172.0 | skipped |
| #3271 | [47877985212/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877985212/attempts/1) | 330.0 | -158.0 | skipped |
| #3282 | [47877837629/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47877837629/attempts/1) | 339.0 | -111.0 | success |
| #3281 | [47876172187/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47876172187/attempts/1) | 97.0 | -363.0 | skipped |
| #3280 | [47871385617/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47871385617/attempts/1) | 113.0 | -316.0 | skipped |
| #3279 | [47820983053/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47820983053/attempts/1) | 141.0 | -247.0 | skipped |
| #3278 | [47820020629/1](https://github.com/RefinedStone/akra-desktop/actions/runs/47820020629/attempts/1) | 318.0 | 184.0 | skipped |

외부 SonarCloud Code Analysis check와 scan submission은 별도 상태다. 3개 dev push는 제출 성공이지만 조회된 외부 품질 check는 모두 실패다. 위 관측을 품질 gate 성공으로 바꾸지 않는다.

### 원본 exact-attempt 재현

아래 명령은 공개 Actions API를 읽을 뿐 새 실행을 만들지 않는다. JSON의 `primaryRun`, `workflows[].attempt`, `sonarActualObservation.id/attempt/jobId`를 실제 값으로 사용한다. 예시는 #3286이다.

```bash
REPO=RefinedStone/akra-desktop
GATE_RUN=47917038459
GATE_ATTEMPT=1
SCAN_RUN=47917038360
SCAN_ATTEMPT=1
gh api "repos/$REPO/actions/runs/$GATE_RUN" --jq '{head_sha,event,run_attempt,created_at}'
gh api "repos/$REPO/actions/runs/$GATE_RUN/attempts/$GATE_ATTEMPT/jobs?per_page=100" --jq '{total_count,jobs:[.jobs[]|{id,name,conclusion,started_at,completed_at}]}'
gh api "repos/$REPO/actions/runs/$SCAN_RUN" --jq '{head_sha,event,run_attempt,created_at}'
gh api "repos/$REPO/actions/runs/$SCAN_RUN/attempts/$SCAN_ATTEMPT/jobs?per_page=100" --jq '{total_count,scan:[.jobs[]|select(.name=="Sonar Scan (advisory)")|{id,conclusion,started_at,completed_at,submission:[.steps[]|select(.name=="Submit Sonar analysis")|{conclusion,started_at,completed_at}]}]}'
```

응답의 `total_count`와 실제 job 수가 다르면 페이지 전체를 조회해야 한다. source SHA/event/attempt와 gate·scan·submit의 성공 상태를 확인하고, gate 완료 − primary 생성 시각, scan 완료 − scan 시작, submit 완료 − submit 시작, scan 완료 − gate 완료를 초로 계산한다. 재실행의 최초 생성 시각을 현재 attempt의 queue 시작으로 사용하지 않는다. 집계는 관측값을 정렬하여 중앙값과 nearest-rank 백분위를 다시 계산한다. 기존 기록은 API 접근/보존 기간에 따라 이후 재조회하지 못할 수 있다.

## 2. 품질 도구 실제 PR 관측

| 도구 | 관측 job | 성공 | 실패 | 기타 | 성공 job 중앙값 / p90 (초) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| #3095 CodeQL Rust | 10 | 10 | 0 | 0 | 724.0 / 861.0 |
| #3095 CodeQL JS/TS | 10 | 10 | 0 | 0 | 122.5 / 141.0 |
| #3095 CodeQL Actions | 10 | 10 | 0 | 0 | 48.0 / 57.0 |
| #3096 cargo-deny | 5 | 5 | 0 | 0 | 27.0 / 28.0 |
| #3097 zizmor | 5 | 5 | 0 | 0 | 14.0 / 19.0 |
| #3098 actionlint | 5 | 5 | 0 | 0 | 13.0 / 16.0 |
| #3099 Gitleaks | 10 | 10 | 0 | 0 | 20.0 / 26.0 |
| #3100 Dependency Review | 5 | 5 | 0 | 0 | 13.0 / 24.0 |
| #3103 SBOM | 1 | 1 | 0 | 0 | 17.0 / 17.0 |
| #3106 jscpd | 10 | 10 | 0 | 0 | 18.0 / 25.0 |

경로 필터로 각 도구의 표본이 다르다. 관측이 없는 경우 0건 탐지가 아니라 미관측이다. 기존 scanner 결과 artifact의 finding/false-positive/coverage와 cold/warm cohort는 이번 수집 범위에 없으며 KEEP/REMOVE 판정을 하지 않는다. Dependabot(#3101), release attestation(#3102), 주간 Scorecard(#3104), cargo-mutants(#3105)는 일반 PR timing job 대상이 아니므로 누락된 성공으로 세지 않는다.

## 3. 남은 인수와 운영 제한

- #2690/#2911: 같은 제품 SHA/runner/toolchain/features/profile/캐시 조건의 full/selected 측정과 시험 inventory 비교가 필요하다. dev gate 및 별개 full prerelease 실행을 직접 비교하지 않는다.
- #3085/#3190: 10개 PR + 3개 push의 관측을 추가했으나 독립 scan의 증분 +5% 여부는 동일 조건 기준선이 없어 미판정이다. coverage cache hit/miss, 실패 주입 매트릭스, 실제 OSS/청구 상태는 별도 증거가 필요하다.
- #3092/#3094/#3107: quality-benchmark.yml은 dev에 있으나 기본 prerelease 등록 전 dispatch 404로 차단되어 있다. 등록과 고정 SHA 승격은 기존 보호 정책을 따른다. 관측 자료를 version 3 A/B/C 성공 쌍으로 변환하지 않는다.
- #3284의 고정 후보는 과거 Desktop E2E 시작 실패로 전체 CI Gate가 실패했고, #3285 이후 dev에서 수정됐다는 사실을 동일 후보의 재검증 성공으로 해석하지 않는다.
- 이 PR은 읽기 전용 관측의 기록이며 외부 설정/실행/캐시/비용/도구 정책을 변경하지 않았다. acceptance.complete=false.
