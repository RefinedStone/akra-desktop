# CodeQL 진단 증거 기록

관련 이슈: #3095. 이 문서는 `ci-quality-codeql.mjs`와
`ci-quality-codeql-sarif.mjs`가 분석 결과를 기록하는 계약이다.
[전체 품질 도구 운영](ci-quality.md#codeql-3095-advisory)과 함께 읽는다.

## 분석 상태와 관측 자료

기록기는 고정한 `github/codeql-action/analyze`가 runner에 쓴 로컬 SARIF를 읽는다.
PR diff나 code scanning REST 응답으로 이 입력을 대체하지 않는다. 분석 성공·추출 범위·
finding·업로드는 별도 상태다.

- analyze 실패·취소·skip은 `execution: failed`, `findings: unknown`이며 기록 step도 실패한다.
  읽을 수 있는 진단이 있으면 실패 상태와 함께 보존한다. 실패를 `0 alerts`나 `none`으로 표시하지 않는다.
- SARIF가 없거나 구조가 잘못됐거나 입력 상한을 넘으면 전체 관측은 불완전하다.
  처리한 부분의 관측 수와 전체 수가 알려졌는지를 구분한다.
- 정상 분석의 finding은 rule/level별로 집계한다. advisory 기록기는 finding만으로 실패하지 않는다.
  GitHub 자체 code scanning check의 alert 판정은 별개이며 변경하지 않는다.
- 업로드를 요청했다면 action의 `sarif-id`와 analyze 성공이 있어야 `publish: succeeded`다.
  fork/Dependabot의 `upload: never`는 `not-attempted`다.
- summary의 알 수 없는 수는 `unknown`으로 표시한다. 입력 누락을 숫자 0으로 바꾸지 않는다.

## Source와 실행 주체의 연결

두 checkout의 실제 `commit` 출력을 사용한다. PR의 제품 source는 GitHub가 선택한 merge
checkout이며, recorder/policy는 기존처럼 신뢰한 base SHA의 `.quality-harness`에서 실행한다.
schedule/manual 실행에서는 검사할 ref의 SHA가 두 checkout의 기대값이다.

| 값 | 검증 |
| --- | --- |
| source checkout SHA | `CODEQL_SHA`와 `CODEQL_EXPECTED_SHA`의 정확한 일치 |
| harness checkout SHA | `CODEQL_HARNESS_SHA`와 `CODEQL_EXPECTED_HARNESS_SHA`의 정확한 일치 |
| action commit | `CODEQL_ACTION_SHA`와 신뢰한 정책의 pin 일치 |
| producer | repository ID/name, event, run ID/attempt, workflow ref/SHA와 ref의 제한된 형식 |
| SARIF 입력 | 공개 파일명 없이 순번·바이트 수·원본 SHA-256 |

`CODEQL_SOURCE_ROOT`는 위치 정규화에만 쓰며 결과에 저장하지 않는다. source/harness
불일치나 잘못된 producer 정보는 고정 오류 코드로 처리한다. SARIF에 없는 VCS provenance를
만들어 붙이지 않으며, 이 연결을 SARIF 내부의 서명이나 독립적인 코드 실행 증명으로 설명하지 않는다.

Action 버전 `4.39.3`/pin과 실제 SARIF의 CodeQL CLI 버전은 다르다. 실제 CLI 버전을 별도로
기록하고 여러 입력에서 버전이 다르면 그 사실을 유지한다. 버전이 없거나 형식이 잘못된 run도
별도로 센다. 모든 run의 유효한 버전이 같을 때만 단일 CLI 버전을 기록하며, 첫 run의 버전만
전체의 버전으로 간주하지 않는다.

## 진단, descriptor와 위치

notification의 descriptor는 `notifications`, associated rule/result/metric의 참조는
`rules`에서 찾는다. driver와 extension의 index, ID와 index의 일치 여부를 확인한다.
지원하지 않거나 모순되는 참조를 임의의 첫 rule로 대체하지 않는다.

notification과 fail result에 level이 없으면 검증한 descriptor의 `defaultConfiguration.level`,
그마저 없으면 SARIF 기본값 `warning`을 사용한다. non-fail result는 alert 집계와 분리하고,
명시한 level은 `none`이어야 한다. 비어 있지 않은 invocation configuration override는
현재 지원하지 않으므로 고정 오류 코드와 불완전/unknown 상태로 남긴다.

집계는 진단 ID·level·수, 실패 invocation이 있는 run 수, 유효한 저장소 상대 경로와 행·열만 남긴다.
artifact의 index-only 참조와 URI/index 결합도 실제 참조 대상을 확인한다. 참조 순환이나
과도한 연결은 제한하며, 같은 연결을 매번 처음부터 탐색하지 않는다.

`%SRCROOT%`는 실제 source checkout root에 연결한다. 명시한 base도 같은 root인지 검사한다.
저장소 안의 유효한 absolute file URI는 상대 경로로 정규화할 수 있지만 원래 absolute
URI를 출력하지 않는다. 알 수 없는 base, 외부 위치, UNC, 다른 drive, 경로 탈출, 제어 문자
또는 모호한 encoded 구분자는 위치 자료에서 제외한다. 위치가 없는 진단도 집계 대상이다.
정규화는 SARIF 문자열을 해석하는 과정이며, 참조된 소스 파일을 열지 않는다.

다음 원문은 결과·summary·오류에 넣지 않는다: message, formattedMessage, snippet,
attributes, exception, commandLine, 환경 값, 입력 파일명, 원래 URI와 로컬 절대 경로.
읽기·쓰기 실패도 raw stderr나 uncaught stack 대신 고정 코드로 보고한다.

## Rust 추출 파일 수

Rust는 아래 두 scalar metric의 숫자 `value`를 구분한다.

| Query ID | 의미 |
| --- | --- |
| `rust/summary/number-of-successfully-extracted-files` | 상대 경로가 있는 파일 중 추출 오류·경고가 없는 파일 수 |
| `rust/summary/number-of-files-extracted-with-errors` | 추출된 파일 중 위 성공 집합에 속하지 않는 파일 수; 경고도 포함 |

근거는 고정한 upstream의
[성공 파일 query](https://github.com/github/codeql/blob/ddc0325ff08acb437bfaf503904ab96360fb169a/rust/ql/src/queries/summary/NumberOfSuccessfullyExtractedFiles.ql)와
[오류 파일 query](https://github.com/github/codeql/blob/ddc0325ff08acb437bfaf503904ab96360fb169a/rust/ql/src/queries/summary/NumberOfFilesExtractedWithErrors.ql)다.
`rust/diagnostics/successfully-extracted-files` notification은 `ExtractedFile` 전체를 고르는
[별도 진단 query](https://github.com/github/codeql/blob/ddc0325ff08acb437bfaf503904ab96360fb169a/rust/ql/src/queries/diagnostics/ExtractedFiles.ql)이므로
그 개수를 무오류 추출 파일 수로 사용하지 않는다.

두 값은 음수가 아닌 safe integer여야 한다. 누락·null·문자열·범위 초과·충돌하는 중복은
unknown이며 `baseline`이나 message로 보충하지 않는다. 여러 run의 값을 같은 source의
서로 다른 파일 집합이라고 가정해 합산하지 않는다. 필요한 metric이 없으면 Rust coverage를
complete로 올리지 않고, 오류·경고 파일이 있으면 partial로 남긴다. 성공 추출 수가 0인 run은
유효한 0 관측으로 보존하되 complete로 승격하지 않는다. 잘못된 명시 level은 고정 오류를
기록하고 관측된 집계만 남긴다. 임의의 전체 파일 수나 성공률을 만들지 않는다.

## 입력과 출력 상한

입력 상한은 별도 언급이 없는 한 모든 파일·run의 합계다.

| 항목 | 상한 |
| --- | --- |
| SARIF 파일 | 4개, 각각 16 MiB, 합계 32 MiB |
| run / invocation | 8개 / 16개 |
| artifacts + results | 합계 100,000개 |
| notifications + descriptors | 합계 50,000개 |
| metric rows | 128개 |
| 공개 위치 표본 | 200개 |
| 공개 증거 record | 256 KiB |

ID·경로·참조 깊이에도 고정 상한을 둔다. 입력 상한 초과는 불완전/unknown으로 처리한다.
출력 상세만 줄이는 경우에는 먼저 계산한 전체 집계 수와 생략된 상세 수를 함께 남긴다.
출력 표본을 자른 사실과 입력 전체를 검증하지 못한 상황을 같은 상태로 숨기지 않는다.

## 실제 자료와 합성 회귀

[정제 fixture 출처](../../scripts/fixtures/ci-quality-codeql/provenance.json)는 공식
`github/codeql-action`의 JavaScript diagnostic-export 결과다. 원본 run `47611083306`,
attempt `1`, artifact `15971711011`, CLI `2.27.6`에 연결한다. 원본 585,782 bytes의 SHA-256은
`5a32aa4ef3c150cc864d76494c191bab7ef3a1d4cb388e61d896aac376aeab6e`다.

저장소에는 필요한 구조만 남긴 정제 사본과 출처·변환 내역·LICENSE를 둔다. 실제 descriptor,
artifact URI/index, scalar metric 형태를 보존하되 원문 메시지·속성·실제 경로는 제거한다.
이 자료를 실제 Rust 분석 결과라고 부르지 않는다. Rust 두 metric, 오류/실패, 과도한 입력,
참조 모순, 경로 탈출과 개인정보 비반사 사례는 별도 합성 회귀로 검증한다.

PR의 hosted CodeQL은 신뢰한 base recorder를 실행하므로 그 성공만으로 이번 head recorder의
Rust 실관측을 주장할 수 없다. 새 recorder의 실제 검증은 해당 코드가 실행된 source/harness
SHA와 run/attempt의 artifact가 있어야 한다. 등록된 workflow ID가 보인다는 것만으로
default branch의 수동 실행 정의가 준비됐다고 판단하지 않는다.

이 변경은 Rust extractor 자체의 macro/build-script 문제 해결, query의 검출 품질,
Sonar/zizmor와의 고유 finding 비교 또는 조건을 맞춘 A/B 성능 인수 완료를 주장하지 않는다.
