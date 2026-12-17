# CodeQL 실행·추출·업로드 실측 (#3095)

2026-12-17 KST. **세 실행에서 세 언어의 분석은 모두 성공했지만 Rust 추출은 모두 부분 성공이다.**
주간 실행과 일반 PR에서는 GitHub 업로드를 확인했다. Dependabot PR의 업로드 생략은 정책대로다.
이것은 [증거 계약](../reference/ci-quality-codeql-evidence.md)의 실제 동작 확인이며 최종 채택 판정은 아니다.

## 무엇을 분석했나

전부 attempt 1, GitHub-hosted Ubuntu, CodeQL CLI 2.27.7이다. 작업마다
`quality-codeql-<language>-<run>-1` 증거 ZIP의 SHA-256과 GitHub artifact digest를 대조했다.
9개 기록 모두 source·harness·action SHA가 각 기대값과 일치했다. PR에서는 실행 목록의
head가 아니라 합성 merge를 분석하며 기록기는 base에서 읽는다. 아래는 SHA 앞 12자리다.

| 실행 | PR head | 검사한 source | 기록기 | CodeQL Action | SARIF 게시 |
| --- | --- | --- | --- | --- | --- |
| [prerelease 주간](https://github.com/RefinedStone/akra-desktop/actions/runs/49686290009) | 해당 없음 | `bd998c869d02` | `bd998c869d02` | 4.39.3 | 3건 성공 |
| [일반 PR #3830](https://github.com/RefinedStone/akra-desktop/actions/runs/49875356000) | `d784ac6509b8` | `41c33da7b2da` | `98a6efb4944a` | 4.39.5 | 3건 성공 |
| [Dependabot #3832](https://github.com/RefinedStone/akra-desktop/actions/runs/49938851479) | `35dc4ca021c8` | `8da6cf24fa50` | `36fa9bdd8412` | 4.39.5 | 3건 미시도 |

업로드를 요청한 6건은 `publish: succeeded`와 `sarifId`를 GitHub code scanning 분석 목록의
`sarif_id`, `commit_sha`, `category`와 대조했다. #3832는
[`upload: never` 조건](https://github.com/RefinedStone/akra-desktop/blob/36fa9bdd8412ad86300e8dee227fb76c2f0b5df1/.github/workflows/quality-codeql.yml#L55-L58)에 해당하며
`uploadRequested: false`, `publish: not-attempted`, `sarifId: null`이다.
분석 성공을 업로드 성공으로 대신하지 않는다.

## 추출 지표와 결과 수

순서는 Rust / JavaScript·TypeScript / Actions다. `alertCount`는 각 러너가 읽은 SARIF의
수치이고 `results_count`는 GitHub 분석 목록의 수치다. 어느 쪽도 검증된 고유 결함 수가 아니다.

| 실행 | artifact ID | GitHub 분석 ID | alertCount | results_count |
| --- | --- | --- | --- | --- |
| 주간 | 16948474039 / 16947458348 / 16949321171 | 2410620081 / 2410564985 / 2410557903 | 31 / 10 / 0 | 31 / 10 / 0 |
| #3830 | 17037526217 / 17035599284 / 17035773791 | 2418494646 / 2418382919 / 2418376500 | 8 / 7 / 0 | 0 / 0 / 0 |
| #3832 | 17065835295 / 17064087083 / 17064396306 | 해당 없음 | 8 / 7 / 0 | 해당 없음 |

#3830에서 GitHub의 0건만 보고 전체 소스에 경고가 없었다고 판단하면 안 된다.
주간 실행과 PR은 소스·버전·정책이 달라 두 숫자의 차이를 해결된 경고 수로 쓸 수도 없다.

| 실행 | Rust 무경고 추출 파일 | Rust 오류·경고 포함 파일 | JS·TS 추출 진단 건수 | Actions 추출 진단 건수 |
| --- | ---: | ---: | ---: | ---: |
| 주간 | 1,878 | 5 | 815 | 20 |
| #3830 | 1,792 | 7 | 936 | 21 |
| #3832 | 1,792 | 7 | 936 | 21 |

Rust는 `extraction.runs[0].metrics`의 두 파일 수가 근거다. `extractionErrors`는 각 실행 1건으로
파일 수와 다르다. JS·TS와 Actions는 `*/diagnostics/successfully-extracted-files` 진단 건수만 적었다.
기록기의 판정은 두 언어 모두 `coverage: unknown`이다.

#3830의 진단 위치 표본에서 실제 경로도 확인했다.

- Rust 위치 200개 중 경고 11개를 제외한 추출 진단은 `src/` 97개, `crates/` 76개, `tests/` 16개다.
  이 진단만으로 개별 파일의 무경고 추출을 증명하지는 않는다.
- JS·TS 위치 200개에서 `desktop/src/main/` 78개, `desktop/src/preload/` 3개, `desktop/src/renderer/` 24개,
  `desktop/scripts/` 18개, `assets/admin/game/` 16개 등을 확인했다.
- Actions 추출 진단 위치 21개 모두 `.github/workflows/`에 속한다.

위치 표본은 최대 200개다. 표본에 없는 경로를 분석 누락으로 분류하지 않는다.
PR을 시작하는 [경로 필터](https://github.com/RefinedStone/akra-desktop/blob/36fa9bdd8412ad86300e8dee227fb76c2f0b5df1/.github/workflows/quality-codeql.yml#L9-L25)는
실행 후 추출 경로와 다르다. 예를 들어 `assets/admin/game/`만 바꾸면 해당 필터에 걸리지 않지만
다른 경로로 시작된 분석에 이 폴더의 파일이 포함된 표본이 있다.

## 실행 비용과 남은 판정

GitHub jobs API의 `started_at`부터 `completed_at`까지 초 단위다. 합계는 병렬 job의 점유 시간으로,
Dev Gate 대기 시간이나 과금 시간이 아니다.

| 실행 | Rust | JS·TS | Actions | 합계 |
| --- | ---: | ---: | ---: | ---: |
| 주간 | 737 | 125 | 53 | 915 |
| #3830 | 839 | 118 | 58 | 1,015 |
| #3832 | 805 | 123 | 35 | 963 |
| [#3831, 비용만 대조](https://github.com/RefinedStone/akra-desktop/actions/runs/49938844510) | 802 | 114 | 38 | 954 |

#3831과 #3832의 CodeQL 합계 1,917초는 [Dependabot의 Dev PR Checks 집계](ci-dependabot-pilot-3101.md) 밖이다.
두 PR의 워크플로 변경은 현재 Rust 생략 허용 목록만으로 설명되지 않는다.
측정만으로 생략 목록을 넓히거나 게이트를 바꾸지 않는다.

증거 artifact 보존 기간은 7일이다. 같은 측정을 할 때는 각 run의 attempt와 job, artifact 목록부터
확인하고 압축 파일의 digest 및 기록기 출처를 검증한 뒤 위 항목을 대조한다. 만료된 자료를
0건으로 채우지 않는다. 동일 소스·환경의 반복 A/B, Rust 경고·오류 파일과 플랫폼별 조건부 코드의
범위, Sonar·zizmor 중복과 고유 검출 가치, 장애·복구 검증은 남아 있다. 이 표본으로 p90 예산이나
최종 KEEP 여부를 확정하지 않는다.
