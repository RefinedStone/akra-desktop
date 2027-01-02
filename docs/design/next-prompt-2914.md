# 다음 입력 제안 (#2914)

공통 Gateway 보조 추론 계약에 의존한다. 명시적으로 선택한 Codex 인증 기반 독립 ephemeral structured request 또는 Responses API를 사용한다. 기존 Codex native prediction은 계속 opt-out 상태이며 full-history thread/sample은 미지원이다. 보조 경로를 설정하지 않으면 자동 추론 요청이 없다. Codex 경로에서 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1로 명시한 경우만 다음 입력을 예측하며 제목 기능의 활성화 여부와 독립이다.

- 로컬 Desktop이 직접 접수한 plain-text 턴의 live 성공 완료 알림만 사용한다. 재생/목록 복원, 실패·중단, 외부 작성, steer, 예약/첨부, 종료 전 접수 ID를 확인하지 못한 경우는 생략한다. 첫 단계는 해당 턴의 정확한 사용자 입력과 final_answer 문자열만 사용한다. 이전 목표/수정 요약은 추가 수집하지 않는다. 내부 reasoning/도구 결과/첨부 및 원문 복원을 읽지 않는다. Gateway는 해당 연결에서 관측된 정확한 단일 사용자 메시지와 현재 final_answer digest를 모두 요구한다.
- 제안은 현재 Composer가 mount된 동안만 처리한다. 준비되지 않은 입력, 승인 대기, 예약, 읽기 전용, 문맥 압축, 화면/연결 변경, 초안 revision 변경, 이미지/파일 첨부, IME 조합, 모델 설정 변경이 있으면 버린다. 사용자/최종 메시지의 item ID와 실제 텍스트를 표시/수락까지 대조하며 같은 turn ID의 보강 알림도 반영한다. 제안은 최초 offer부터 60초 뒤 만료되고 표시 및 수락에서 단조 시계와 동일 guard를 사용한다. 취소는 로컬 수락을 금지하는 fencing이며 전송된 API 요청/비용을 취소한다고 보장하지 않는다.
- 최대 240자 단일 plain-text 제안. 빈 입력의 placeholder/별도 버튼으로 표시하며 Tab 또는 사용자의 버튼 클릭으로 초안에만 넣는다. Enter는 수락하지 않는다. Shift+Tab/IME와 slash/mention 입력을 우선한다. 제안 수락 자체는 전송/실행/승인이 아니다.
- 공통 계약의 opt-in 인증/모델/사용량 안내를 따른다. 실제 모델 및 과금 검증, 다중 창/재시작 전체 인수와 고급 문맥 조합은 아직 미완료다.

- 제목과 다음 입력의 Gateway 프로세스별 관측 집계 및 설정 화면 조회는 [공통 계약](conversation-auxiliary-2913.md)을 따른다.

## Claude 대화의 native 제안 (#3392)

Claude host의 대화는 Claude Code가 만든 제안만 쓴다. host가 `claude -p`에 `--prompt-suggestions`를 주고, stream-json의 `prompt_suggestion` 메시지를 턴이 성공으로 끝난 뒤 `akra/claude/promptSuggestion` 알림으로 한 번 보낸다. Desktop은 이 host에 `akra/auxiliary/generate`를 보내지 않는다. 로컬 Codex 대화는 반대로 자체 생성만 쓴다. 그래서 한 대화에서 두 경로가 같이 돌지 않는다.

- 기본은 꺼짐이다. 사용자의 Claude 요금제로 요청이 늘 수 있기 때문이다. 켜는 방법은 [현재 제품](../reference/current-product.md)의 Claude conversations에 있다.
- 표시와 수락의 조건은 위와 같다: 60초 만료, 240자, 초안·첨부·승인·IME가 있으면 버림, Tab은 초안에만 넣음. 생성 요청의 크기 제한(입력 4,096자, 답 8,192자)은 보내는 요청이 없으므로 적용하지 않는다.
- [공식 문서](https://code.claude.com/docs/en/cli-reference)는 `result`와 `prompt_suggestion`의 순서를 정하지 않는다. host는 두 순서를 모두 받는다. 답이 끝난 뒤 5초 안에 제안이 없으면 프로세스를 끝내고 턴은 성공으로 남는다. 5초는 제안을 기다리는 시간이다. 프로세스 정리는 그 뒤에 따로 최대 5초 걸린다.
- 시험은 가짜 `claude`와 가짜 Gateway로 했다. 실제 Claude 턴의 제안 품질과 지연은 측정하지 않았다.

## 관측된 이전 사용자 문맥 (후속)

새로 시작한 일반 root 대화에 한해 다음 입력 기능 opt-in 상태의 동일 로컬 Gateway 연결에서 성공 완료 및 user/final 증거가 일치한 이전 직접 입력을 순서대로 보존한다. 최초 목표와 최신 정정을 함께 전달하며 이전 assistant 응답이나 도구/추론/증거 원문은 보관·전달하지 않는다. 최대 이전 사용자 메시지 8개, JSON 4 KiB, 전체 보조 입력 JSON 16 KiB 제한을 적용한다. 제한 또는 비밀 탐지·첨부·추가 문맥·steer/interrupt·관측 불연속에 걸린 추적 대화는 과거 제한을 잘라내는 대신 해당 연결에서 제안을 생략한다. 기존 대화 재개/다른 연결에는 과거 기록을 읽지 않으며 기존 최신 턴 경로만 사용한다. 저장된 원본 대화나 계정 전체의 문맥 지원을 의미하지 않는다.

Gateway 내부에서만 priorUserMessages를 구성한다. 외부 RPC에 새 필드를 허용하지 않는다. 예측 응답을 내보내기 전에도 현재 관측된 turn/user/final과 이전 문맥 invalidation 상태를 재검사한다. 이 관측 revision은 provider의 원자적 history revision이 아니며 실제 작업 상태/CI 근거·이전 assistant 답변의 검증 및 장기 문맥 요약은 별도이다. 연결 종료·구독 해제 시 plaintext를 보존하지 않는다. 입력 자체가 이미 기존 Gateway 원본 대화 기록 정책의 대상일 수 있으나 새 보조 문맥/결과는 별도 로그나 파일에 쓰지 않는다.

문맥 무효화는 Gateway 연결 단위로 관리한다. 추적 후 유실된 root는 차단 tombstone을 유지하며, 읽지 못한 프레임이나 추적 한도 초과가 있으면 같은 연결의 다음 입력 제안을 차단한다. 큰 프레임도 읽을 수 있으면 차단하지 않는다: 보관하는 글에는 각각 한도가 있다. 이름 변경은 문맥을 지우지 않는다. rollback/compaction/settings/goal 등 문맥 변경 및 이전 턴 변경은 Gateway가 원문 없이 무효화 알림을 보내 Renderer의 표시·대기 후보를 즉시 폐기한다. 결과 게시 시 수락 당시 턴 generation과 문맥 상태도 다시 검사한다.
