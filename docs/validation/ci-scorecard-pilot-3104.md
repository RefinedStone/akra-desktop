# OpenSSF Scorecard 첫 호스팅 실행 (#3104)

2026년 12월 10일 KST에 기본 브랜치 `prerelease`의 `bd998c869d0200224469e01901acf870408b0b66`을 검사했다. OpenSSF Scorecard 5.6.0이 읽기 전용 workflow 토큰으로 실행됐다. 검사 15.003초, GitHub job 전체 23초였다. 기록 범위는 `complete`였고 공개 API 게시는 시도하지 않았다. [실행 48430363888, attempt 1](https://github.com/RefinedStone/akra-desktop/actions/runs/48430363888)

| 검사 | 점수 | 대조 결과 |
| --- | ---: | --- |
| Branch-Protection | 3 | GitHub 규칙 API에서 `dev`의 `Dev Gate`, `main`의 `Post-Merge Gate`, `prerelease`의 `CI Gate`를 확인했다. `main`에는 업데이트 제한이 있다. `dev`와 `prerelease`의 필수 승인 수는 0이다. |
| Code-Review | 0 | Scorecard가 확인한 최근 20개 changeset에는 승인 이벤트가 없었다. 이 검사는 필수 CI 확인과 별개로 승인 이벤트를 센다. |
| Dangerous-Workflow, Pinned-Dependencies, Token-Permissions | 각각 10 | 이 실행에서는 해당 세 범주의 경고를 보고하지 않았다. 워크플로 보안 세부 검사는 zizmor와 actionlint 기록을 사용한다. |
| License | 9 | 저장소 라이선스 파일의 존재를 확인한 점수다. |
| Signed-Releases | 0 | 이 실행에서 공개 릴리스의 서명 또는 provenance를 찾지 못했다. 배포물 출처 검증은 #3102에서 다룬다. |
| Vulnerabilities | 4 | 도구가 6건을 집계했다. 이 기록에는 advisory ID가 없어 개별 결과는 같은 소스의 의존성 검사 결과와 대조해야 한다. |

종합 점수는 6.7이었다. 보고서가 조치 후보로 표시한 한 항목은 `Branch-Protection`이었다. 현재 규칙과 일치하는 점수 차이를 기록했다. 이 검사에서 별도 이슈로 분리할 보호 규칙 불일치는 확인하지 못했다.

Scorecard 하네스의 단위 시험 16개가 통과했다. 이 workflow는 주간 일정과 수동 실행만 받는다. PR의 필수 작업은 추가하지 않았다. 비용과 고유 탐지 신호에 대한 최종 판정은 추가 관측을 사용한다.

## 반복 호스팅 시험

2026년 12월 10일 KST에 동일한 `prerelease` 소스 `bd998c869d0200224469e01901acf870408b0b66`와 정책 digest `sha256:ff387f0b0887278d9092c16a7b0182f7474f913771ded110c0b829bb894994c2`로 세 번 더 실행했다. 모두 Ubuntu 26.04 x64 이미지 `20261129.15.1`의 표준 러너에서 Scorecard `5.6.0`을 사용했다. 스냅샷 수집 구간은 약 2분이었다. GitHub API의 실시간 메타데이터는 고정하지 않았고 보고서의 18개 검사 점수와 사유를 실행 간 대조했다.

| 실행 | 대기 | 설치 | 검사 | 업로드 | 전체 job | artifact |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [48565272489](https://github.com/RefinedStone/akra-desktop/actions/runs/48565272489) | 5초 | 1초 | 22.247초 | 1초 | 34초 | 1,258 B |
| [48565358505](https://github.com/RefinedStone/akra-desktop/actions/runs/48565358505) | 17초 | 1초 | 19.569초 | 0초 | 28초 | 1,264 B |
| [48565507566](https://github.com/RefinedStone/akra-desktop/actions/runs/48565507566) | 5초 | 1초 | 20.026초 | 1초 | 29초 | 1,258 B |

대기와 job 시간은 GitHub API의 초 단위 시각으로 계산했다. 검사 시간은 도구 영수증의 단조 시계 값이다. 전체 job 중앙값은 29초이고 p90은 표본 최대인 34초로 5분 예산 이내였다. 검사 p90은 22.247초였다. 세 실행은 러너 91초와 artifact 3,780 B를 사용했다. 같은 중앙값으로 매주 한 번 실행하면 월 약 2.1분이다. 공유 캐시 복원, Rust 빌드와 공개 API 게시는 0회였다. Scorecard의 API 호출 수는 계측하지 않았다. 주간 및 수동 트리거 구성으로 PR에는 Scorecard job이 추가되지 않는다.

세 보고서의 검사별 점수와 사유가 같았다. 모두 검사 범위 `complete`, 총점 6.7이며, 실행당 시도는 한 번이었다. 조치 후보는 `Branch-Protection` 하나였다. 기존 규칙 대조에 비추어 이 보고의 원인은 다시 최대 보호라는 Scorecard 기준으로 분류했다. 워크플로와 도구 탐지 범주는 zizmor, CodeQL 및 Dependabot의 기존 범위와 겹쳤다. 취약점 집계 6건에는 advisory ID가 없어 개별 중복은 판정할 수 없었다. 서명·provenance 항목의 실제 후보는 #3102에서 추적한다.

반복 관측과 아래 기준군 비교의 러너 이미지는 각각 Ubuntu 26.04와 24.04다. 두 묶음의 시간을 하나의 표본으로 합치지 않았다.

## 비활성 기준군 대조와 유지 결정

[수동 비교 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987)에서 설치와 검사를 하지 않는 A, 읽기 전용 Scorecard를 실행하는 B를 따로 측정했다. 세 쌍에는 같은 `prerelease` SHA·트리, 정책 파일, Rust와 Desktop lockfile을 사용했다. Ubuntu 24.04 x64 이미지 `20261129.29.1`과 Node `22.23.5`가 모두 일치했다. 각 job에서 저장소 공개 상태, 기본 브랜치와 `dev`·`main`·`prerelease` 적용 규칙을 조회했다. 여섯 번의 메타데이터 해시는 `d261fcb9f0af90bfb66e223addedcbb6378f1915d41c5fea49cf5839d3301bd3`이었다. 실시간 외부 데이터 전체는 스냅샷으로 저장하지 않았다.

| 순서 | A 전체 job | B 설치 | B 검사 | B 업로드 | B 전체 job | 증가 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| AB | [11초](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987/job/149233774507) | 1초 | 16.710초 | 1초 | [27초](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987/job/149234411428) | 16초 |
| BA | [8초](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987/job/149234411395) | 1초 | 17.762초 | 1초 | [46초](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987/job/149233774220) | 38초 |
| AB | [21초](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987/job/149233773493) | 1초 | 15.401초 | 1초 | [36초](https://github.com/RefinedStone/akra-desktop/actions/runs/48569624987/job/149234411293) | 15초 |

B job p90은 이 세 쌍의 최대인 46초였다. 쌍별 증가 p90은 38초였다. 주간 검사 예산은 5분이다. 실행 전체는 92초였고 여섯 job이 러너 149초를 사용했다. B artifact 세 개는 총 3,823바이트였다. A에서는 도구 호출과 artifact 생성이 없었다. 공유 캐시, Rust 빌드, 공개 결과 게시도 0회였다. B는 18개 검사에서 모두 같은 결과를 보고했다.

[별도 B 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48570304593/job/149236214492)의 검사 전후에 GitHub REST core 사용량은 40건, GraphQL 사용량은 1포인트 증가했다. Search 한도 창은 측정 중 바뀌었다. 각 job의 소스와 규칙 확인에는 검사 전에 GitHub API를 5회 호출했다. [REST 한도 응답](https://docs.github.com/en/rest/rate-limit/rate-limit) · [GraphQL 포인트](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api)

Scorecard 주간 검사를 `KEEP`으로 결정했다. 읽기 전용 브랜치 보호·리뷰·릴리스 요약과 선택 기능의 의존성 신호를 주간 기록에 사용한다. 이번 실행은 새 보호 규칙 불일치를 보고하지 않았다. RustSec 6건 중 5건은 기존 대응에 포함됐다. 나머지 하나는 기본 기능에서 빠지는 `console-subscriber` 경로의 `humantime` 유지보수 중단 알림이었다. 현재 이름과 이전 이름의 공개 OpenSSF 결과가 모두 HTTP 404여서 기존 공개 결과로 주간 기록을 대체할 수 없었다. 점수는 필수 체크의 입력으로 사용하지 않는다. [RustSec 대조](https://github.com/RefinedStone/akra-desktop/issues/3104#issuecomment-7589307339) · [OpenSSF 결과 API](https://origin.scorecard.dev/)
