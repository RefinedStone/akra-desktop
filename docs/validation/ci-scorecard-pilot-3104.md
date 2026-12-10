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

반복 관측으로 실행 비용은 확인했다. 같은 메타데이터를 사용한 비활성 A 표본과 개별 advisory 대조가 남아 있다. [#3104](https://github.com/RefinedStone/akra-desktop/issues/3104)
