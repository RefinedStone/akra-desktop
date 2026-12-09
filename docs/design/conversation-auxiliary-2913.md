# 대화 보조 생성: 제목과 다음 입력 (#2913, #2914)

## 지원 범위 및 명시적 활성화
공식 Codex Desktop의 내부 기능이나 사용량 면제와 공개 프로토콜의 보조 요청은 동일하지 않다. #3291/#3292/#3294의 별도 Responses API, 제목 후보, 다음 입력 UI 및 공통 안전/사용량 계약에 Codex 인증을 재사용하는 독립 보조 추론 경로를 추가한다. ChatGPT 위임, PR 검토용 키, 미공개 인증 API는 사용하지 않는다.

- 기본 OFF. Gateway 환경의 `AKRA_CONVERSATION_AUXILIARY_BACKEND`=codex는 Codex 인증 경로를 선택할 뿐 두 기능을 켜지는 않는다. `AKRA_CONVERSATION_CODEX_TITLE`=1 및 `AKRA_CONVERSATION_CODEX_NEXT_PROMPT`=1을 각각 명시한 기능만 활성화한다. 다른 값/미지정은 해당 기능 OFF이며 둘 다 OFF이면 보조 서비스/capability를 만들지 않는다. 선택적 `AKRA_CONVERSATION_CODEX_MODEL`을 지정하지 않으면 해당 Codex 계정/설정의 모델을 사용한다. 인증·모델·격리 검증에 실패하면 후보 없이 종료한다.
- 별도 인증을 이미 완료한 보조 전용 Codex 프로필이 있다면 Gateway의 `AKRA_CONVERSATION_CODEX_HOME`으로 해당 절대 디렉터리를 명시할 수 있다. 본 대화 실행기의 `CODEX_HOME`과 분리된 선택이며, Akra가 프로필을 만들거나 인증을 복사·이전·변경하지 않는다. 빈 값/상대 경로/존재하지 않는 디렉터리/일반 파일은 기능 비활성으로 처리하고 기존 프로필 또는 API 경로로 자동 전환하지 않는다. 별도 프로필도 실제 ChatGPT 계정 유형 및 모든 기존 격리 검사를 통과해야 한다. 기존 전역 지시문이 남은 프로필을 이 옵션만으로 격리할 수는 없으며 실제 구독 추론 검증은 별도다.
- `AKRA_CONVERSATION_AUXILIARY_BACKEND=responses`는 기존 별도 키 경로이다. backend 미지정 시 기존 명시적 Responses 모델 설정만 적용하여 업그레이드 동작을 보존한다. `off` 또는 잘못된 값이면 꺼진다. 같은 Gateway 프로세스에서 두 경로를 함께 실행하거나 실패 후 다른 과금 경로로 자동 대체하지 않는다. 변경은 Gateway 재시작부터 적용한다.
- Codex 경로는 설치된 upstream 버전이 정확히 `codex-cli 0.171.0`인 경우만 설정 가능하다. 별도 app-server의 initialize 응답에서도 정확한 버전과 CODEX_HOME을 확인하고 `experimentalApi:true`를 별도 연결에서만 협상한다. UI의 설정됨은 인증/실모델 성공을 의미하지 않는다.
- Responses 경로에서는 해당 authority profile의 Gateway 실행 환경에 `AKRA_CONVERSATION_TITLE_MODEL` 및/또는 `AKRA_CONVERSATION_NEXT_PROMPT_MODEL`을 지정할 수 있다. 비어 있으면 각 기능은 꺼진다. 키는 별도 OS keyring service `akra-conversation-auxiliary-openai`, 계정은 현재 profile ID에 저장한다.
- 키를 명령행 인수, 로그, 환경 변수, Desktop 설정 파일에 넣지 않는다. 사용자 비밀 관리자에서 stdin으로 전용 `akra-gateway auxiliary-key-set` 명령에 전달한다. 각 프로필에서 직접 구성해야 한다. 키 교체는 같은 set 명령, 삭제는 `akra-gateway auxiliary-key-clear`로 한다. 설정 제거와 Gateway 재시작으로 새 요청을 중단한다. 실제 키 생성/설정과 API 비용은 사용자 선택이며 이번 개발 검증에서 호출하지 않는다. Codex 구독과 별도 비용이 발생할 수 있다.
- API 모델명은 사용자 설정값이다. 지원하지 않거나 인증에 실패하면 후보를 생성하지 않는다. 설정됨은 인증·모델 검증 성공을 의미하지 않는다.

## 경계
로컬 Gateway의 private RPC만 받으며, 원격 호스트는 거절한다. Gateway는 해당 연결에서 전달한 단일 평문 turn/start와 성공 응답을 관찰하고, 제목은 같은 연결에서 새로 만든 이름 없는 일반 thread에 한 번만 허용한다. 다음 입력은 같은 턴의 관측된 단일 사용자 메시지, 실제 성공 완료 및 현재 final_answer와 일치할 때 한 번만 허용한다. 사용자 메시지 관측이 없거나 final item을 확정할 수 없으면 거절한다. Gateway는 Desktop의 최초 item 순서와 ID별 교체를 최대 256개 item digest/유형으로 추적하며, 오래된 중복 알림은 최신 final의 순서를 바꾸지 않는다. ack 이전 알림은 실제 접수 ID와 일치할 때만 사용하며 ack 이전 완료는 예측하지 않는다. 현재 턴의 ID/텍스트 digest를 보존하며 연결 종료, 출처 유실, 비정상/첨부/steer에서 fail-closed한다. 로컬 사용자 권한 자체를 제한하는 sandbox는 아니며, 로컬 클라이언트가 실제 턴을 보내는 권한은 기존대로 유지된다. malformed/배치/중복 method 등 private frame 보호를 기존 provider 보호 경계와 공유한다. payload/응답은 Gateway 녹화에서 제외한다. 입력은 bounded plain text로 제한하고 기존 비밀 탐지와 추가 보수적 제외 규칙을 적용한다. 구조화 첨부, 도구 출력, 복원 원문을 별도 읽지 않는다. 비밀 탐지는 완전한 비식별화를 보장하지 않으므로 사용자 opt-in이 전제다. 전달하는 데이터는 첫 사용자 입력(제목) 또는 최신 사용자 입력·최종 응답과 제한된 관측 이전 사용자 입력(제안)이다. 다음 입력 기능이 활성화된 새 root 대화의 동일 연결에만 이전 입력을 메모리에서 제한적으로 보존한다. 상세 정책은 [다음 입력 제안](next-prompt-2914.md)을 따른다. thread/turn ID, cwd 등은 외부 API 요청에 포함하지 않는다.

Responses 경로: 고정 HTTPS 호스트, 인증서 검증, tools=[], tool_choice=none, store=false, 단일 bounded 응답. 두 경로 모두 12초 deadline과 재시도/대체 경로 금지. Gateway 전체에 동시 호출 1개, 프로세스 수명 동안 제목 thread당 한 번/제안 turn당 한 번을 허용한다. 최대 4096개 이후 fail-closed. 두 기능 합산 rolling 1시간 최대 60회 provider 진입으로 제한하며 금액 한도나 재시작 후 영속 예산은 아니다. 같은 연결 또는 다른 연결의 busy 요청도 해당 출처의 기회를 소진하며 자동 재시도하지 않는다. 제목이 진행 중인 매우 빠른 첫 턴은 다음 입력 제안이 생략될 수 있다. OS keyring의 blocking 작업은 별도 단일 permit을 보유해 timeout 이후에도 중복 blocking 읽기를 막는다. 가용한 usage token 수는 별도 결과에 담으며 없는 수치는 null이다. 이 수치는 청구액이 아니다. Gateway 재시작을 넘는 영속 dedup 또는 원격 처리 중인 요청 취소/과금 취소를 보장하지 않는다.

## 제목
직접 새로 만든 일반 로컬 대화의 첫 접수된 의미 있는 메시지에 대해 즉시 임시 제목을 표시한다. 선택된 보조 모델 capability가 있으면 접수 성공 후 비동기 생성 후보를 적용한다. 예약·이미지·첨부 전송 및 구조화 문맥은 외부 제목 요청을 하지 않는다. 수동 이름 시도, 외부 이름, 보관/삭제, reconnect, 세션 종료 후의 결과는 버린다. 후보 길이는 최대 36 grapheme이며 서버 이름 자동 변경은 하지 않는다. 동일 renderer 연결에서 먼저 관측된 수동/외부 이름, lifecycle 종료 및 이미 소비한 생성 시도는 늦은 등록·중복 등록으로 재활성화되지 않는다. 이 메모리 경계는 Gateway나 앱 재시작을 넘는 영속 CAS가 아니며 다중 외부 writer를 직렬화하지 않는다. stable `thread/name/set`에는 compare-and-set이 없어서 기존 수동 검토·저장 흐름만 사용한다.

실제 계정/모델/비용 측정, Gateway 재시작을 넘는 사용량 집계와 자동 영속 이름 변경의 원자적 보호는 미완료다. 이 문서만으로 이슈를 완료 처리하지 않는다.

## 사용량 관측
설정의 보조 AI 사용량에서 사용자 명시 조회로 로컬 `akra/auxiliary/usage` 집계를 읽는다. Gateway 프로세스 수명 안에서만 제목/다음 입력별 요청·provider 진입·상태·확인된 토큰 합계와 표본 수·p50/p95 처리 시간을 집계한다. null과 보고된 0은 구분한다. cached 입력은 input의 부분집합이며 비용이 아니다. 타임아웃과 로컬 취소는 외부 과금 취소를 보장하지 않는다. 데이터 전송 경계와 잔여 인수: [검증 기록](../validation/ai-ux-acceptance-2913-2914.md).

후보 실패/무제안과 토큰 관측은 독립이다. bounded HTTP 응답에 보고된 토큰은 incomplete/refusal/출력 검증 실패에도 유지하며, HTTP 429·기타 오류·transport 미확인·timeout을 구별한다. 유효한 local generate 접수는 spawn 이전에 집계해 첫 poll 전 취소도 기록한다. 설정 화면은 진입 전 대기, 진입 중, 종료, 생략 사유별, 실패 사유별로 표시한다. 조회는 5초 이내에 끝나거나 취소되며 해당 RPC의 pending 등록을 정리한다.


## Codex 독립 structured adapter (실험적)

공개 [temporary structured request](https://github.com/openai/codex/blob/1f9549e265e3ed7604710aae4d12eb82557a7a0c/codex-rs/tui/src/temporary_structured_request.rs)의 ephemeral/thread-start 및 outputSchema 계약을 참고한다. 별도 API 키를 읽거나 복사하지 않고 기존 Codex 로그인 디렉터리를 Codex 프로세스에 넘긴다. 실제 `account/read(refreshToken:false)`의 account type이 chatgpt일 때만 보조 턴을 시작한다. API key 유형이나 다른 계정 형태는 거절한다. 모델 지정 시 provider fallback을 거절하고 응답 모델이 일치해야 한다.

기존 subprocess containment/pinned binary/isolated HOME·빈 작업 폴더를 재사용하는 전용 app-server 프로세스에만 요청한다. Codex의 공용 사용자 로그인 설정은 읽되 raw credentials를 Akra에서 직접 읽지 않는다. MCP 서버와 shell/exec, browser/computer, hooks, plugin, memory, image, multi-agent 등 기능을 끈다. 일반 hooks flag로 차단되지 않는 legacy notify는 시작 시 CLI override와 thread config 모두에 빈 배열을 지정하고 effective config에서 빈 배열/미설정인지 확인한다. effective config, 공식 OpenAI provider/URL, ephemeral/no path/parent/fork, :read-only/no network/never approval, 빈 runtime roots/environments/instruction sources, 비활성 MCP inventory를 검증한 후에만 한 번의 structured turn을 시작한다. 외부 config의 신뢰되지 않은 정보가 포함되거나 필요한 격리를 확인하지 못하면 거절한다. 별도 프로세스의 연결에는 사용자 스레드/turn ID 또는 기존 thread history를 넘기지 않는다. 최대 256KiB JSONL 및 1024개 메시지, 최종 텍스트 4096바이트 상한. 승인·도구 서버 요청에 답하지 않으며 비허용 실행 항목/잘못된 turn 상관관계/불완전 응답을 후보로 채택하지 않는다. 동기 파일 읽기/프로세스 준비와 종료는 제한된 blocking worker가 소유한다. 호출자 취소/12초 timeout은 worker에 중단을 전달하며 실제 준비/회수 완료까지 worker permit을 유지한다. OS 작업이 늦어지는 동안 추가 native child는 시작하지 않으며 프로세스 tree 회수가 확인되지 않으면 Gateway 재시작 전까지 native worker를 닫는다. 격리 디렉터리 삭제는 기존 best-effort 정책을 따른다. 실제 외부 요청이나 과금까지 취소된다는 보장은 아니다. 설정된 경로 및 fresh child의 관측 토큰을 기존 Gateway 집계에 합산한다. native tokenUsage/updated의 누적 카운터는 요청별 최대 관측값을 유지하고 최종 receipt에 한 번만 합산한다. 완료 뒤 unsubscribe 응답까지 들어온 보고도 반영한다(최대 250ms). timeout·취소·불완전한 종료의 관측값은 partial=true 및 항목별 partialCalls로 표시하며, UI는 최소 관측값으로 표시한다. 아직 보고되지 않은 필드는 미확인이고 이미 확정된 receipt에 늦게 온 보고는 추가하지 않는다. 실제 Codex 사용량 차감/요금은 별도이며 공식 Composer Predictions의 혜택을 가정하지 않는다.

`thread/sample`은 원본 문맥을 상속하므로 본 bounded 보조 경로에서는 호출하지 않는다. 0.171.0의 실제 생성 타입에는 model override가 없고 공개 `thread/prediction/request`는 미구현이다. full-history sample의 Vault/모든 hook/MCP/lifecycle 보호 및 실사용 모델 동작은 후속 인수 조건이다. 실계정에서의 tool 노출 및 실행 전 차단은 이번 no-turn 검증만으로 보장했다고 주장하지 않는다. 공식 이름 자동 영속 쓰기 역시 CAS 부재로 미구현이다.
