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
