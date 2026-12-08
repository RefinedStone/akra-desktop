# 다음 입력 제안 (#2914)

공통 Gateway 보조 추론 계약에 의존한다. 명시적으로 선택한 Codex 인증 기반 독립 ephemeral structured request 또는 Responses API를 사용한다. 기존 Codex native prediction은 계속 opt-out 상태이며 full-history thread/sample은 미지원이다. 보조 경로를 설정하지 않으면 자동 추론 요청이 없다. Codex 경로에서 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1로 명시한 경우만 다음 입력을 예측하며 제목 기능의 활성화 여부와 독립이다.

- 로컬 Desktop이 직접 접수한 plain-text 턴의 live 성공 완료 알림만 사용한다. 재생/목록 복원, 실패·중단, 외부 작성, steer, 예약/첨부, 종료 전 접수 ID를 확인하지 못한 경우는 생략한다. 첫 단계는 해당 턴의 정확한 사용자 입력과 final_answer 문자열만 사용한다. 이전 목표/수정 요약은 추가 수집하지 않는다. 내부 reasoning/도구 결과/첨부 및 원문 복원을 읽지 않는다. Gateway는 해당 연결에서 관측된 정확한 단일 사용자 메시지와 현재 final_answer digest를 모두 요구한다.
- 제안은 현재 Composer가 mount된 동안만 처리한다. 준비되지 않은 입력, 승인 대기, 예약, 읽기 전용, 문맥 압축, 화면/연결 변경, 초안 revision 변경, 이미지/파일 첨부, IME 조합, 모델 설정 변경이 있으면 버린다. 사용자/최종 메시지의 item ID와 실제 텍스트를 표시/수락까지 대조하며 같은 turn ID의 보강 알림도 반영한다. 제안은 최초 offer부터 60초 뒤 만료되고 표시 및 수락에서 단조 시계와 동일 guard를 사용한다. 취소는 로컬 수락을 금지하는 fencing이며 전송된 API 요청/비용을 취소한다고 보장하지 않는다.
- 최대 240자 단일 plain-text 제안. 빈 입력의 placeholder/별도 버튼으로 표시하며 Tab 또는 사용자의 버튼 클릭으로 초안에만 넣는다. Enter는 수락하지 않는다. Shift+Tab/IME와 slash/mention 입력을 우선한다. 제안 수락 자체는 전송/실행/승인이 아니다.
- 공통 계약의 opt-in 인증/모델/사용량 안내를 따른다. 실제 모델 및 과금 검증, 다중 창/재시작 전체 인수와 고급 문맥 조합은 아직 미완료다.

- 제목과 다음 입력의 Gateway 프로세스별 관측 집계 및 설정 화면 조회는 [공통 계약](conversation-auxiliary-2913.md)을 따른다.
