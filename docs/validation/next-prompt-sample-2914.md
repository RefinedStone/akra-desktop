# #2914 Codex thread/sample 검증 경로

## 실제 0.171.0 계약

- [공개 구현](https://github.com/openai/codex/blob/rust-v0.171.0/codex-rs/app-server/src/thread_sample.rs#L76-L229): experimental 요청이며 persistent root의 최신 완료 턴을 요구하고, 부모 설정/유효 모델 문맥을 상속한다. ephemeral 원본은 거절한다. 0.171.0은 per-sample model override가 없고 프롬프트는 4,000 bytes 이하이다. disableMcp는 Responses Lite의 특정 inherited tool 조건에서만 적용되므로 일반적인 MCP 격리를 증명하지 않는다. 원본 history revision은 server가 다시 비교하고 sample interceptor는 도구 결과를 실행하지 않고 null로 반환하지만, 전체 hook/lifecycle과 숨겨진 문맥까지 안전하다고 가정하지 않는다.
- 제품 Gateway의 보조 모델은 현재 제한된 안전 텍스트만 받는다. 일반 사용자 thread의 숨겨진 history, injected context, Vault 복원, hooks를 안전하게 증명하지 못한 상태에서 arbitrary source ID를 받아 sample을 호출하지 않는다. 그래서 이 PR은 **검증 전용 native RPC probe**이며 제품 capability를 켜지 않는다.

## 이번 구현 및 시험

- private synthetic persistent root / 최신 완료 턴 증거의 모델/부모/상태/환경/정확한 사용자와 final 텍스트, 명령/도구 item 부재를 검사하고 thread/read before/after snapshot의 동등성을 요구한다.
- 0.171.0 sample request에 sourceTurnId 계약, disableMcp/interruptOnCancel, 4,000 bytes 제한 및 model override 부재를 적용한다. sample 결과의 sourceTurnId, responseId, bounded text/nullable text 및 보고 토큰을 검증한다. timeout 시 정확한 requestId로 cancel을 best effort 전송하고 caller가 독립 server를 정리하는 계약을 명시한다. before/sample/after는 단일 절대 deadline을 공유하고, cancel은 별도 250ms 예산의 best effort다. 성공 snapshot 이후에만 후보를 반환하고 source 변경/후속 read 실패 시 이미 받은 사용량은 오류와 함께 보존한다. nullable text는 tool attempt와 textless를 구분할 수 없어 명시적 JSON null과 구분되는 incomplete로 기록한다. 실제 제품 strict parser·Gateway admission 연동은 아직 하지 않는다.
- Windows Rust sample 집중 시험 3/3 통과. 합성 JSONL server로 source invariant, late source change, malformed usage, timeout cancel/no retry를 확인했다.
- stock Codex 0.171.0 빈 임시 CODEX_HOME 실제 no-turn 시험 1/1 통과: sampleMethodPresent=true, ephemeralRejected=true, JSON-RPC error -32600, modelTurns=0. 기존 사용자 계정 또는 대화는 사용하지 않았다.

## 0.171.0 검증 뒤 남은 조건

실제 성공한 persistent synthetic sample과 lifecycle mock test, 원본 문맥 redaction/격리의 신뢰 가능한 provider 계약, production Gateway의 source admission/capability 및 strict parser 연결, 실제 품질·비용 비교가 필요하다. 기존 profile의 글로벌 instructionSources가 독립 native 요청에도 로드되는 blocker는 별도 live 검증 PR에 기록한다. `thread/sample`을 일상 대화에서 사용 가능하다고 표시하지 않는다. #2914는 open 유지.

## 2026-12-10 Windows Codex 0.175.0 확인 (#3392)

Windows의 `codex-cli 0.175.0`을 빈 임시 프로필에서 실행했다. 지원 여부는 `codex app-server generate-json-schema`의 기본 출력과 `--experimental` 출력을 비교했다. 성공·취소 경로는 별도 임시 프로필과 로컬 HTTP Responses 대역을 연결한 `codex app-server --listen stdio://`에서 실행했다. 외부 모델 호출은 0회였다.

| 확인 항목 | 관찰 결과 |
| --- | --- |
| 지원 및 협상 | `ClientRequest`에 `thread/sample`이 실험 스키마에서만 나타났다. `initialize`에서 `experimentalApi=false`를 주면 `-32600`과 함께 실험 기능 협상을 요구했다. `true`를 주면 메서드에 들어갔고 임시 원본 스레드를 `-32600`으로 거부했다. |
| 모델 지정 | 실험 스키마가 요청의 `model`을 받는다. persistent root를 `gpt-5.4`로 실행했다. 이어 `gpt-5.3-codex`를 지정한 sample 요청을 보냈다. 로컬 대역은 두 요청에서 각각 지정한 모델 이름을 받았다. |
| 입력 바이트 | `가` 1,334개로 만든 UTF-8 4,002바이트 프롬프트를 로컬 대역이 원문 그대로 받았다. 기존 Akra 0.171.0 시험 도구의 4,000바이트 상한은 별도 검증 규칙이다. |
| 부모 기록 | sample이 원본 사용자 문장을 상속했다. `thread/turns/list`의 1개 턴 전체가 sample 실행 전과 성공 뒤에 일치했다. sample 결과의 `sourceTurnId`도 원본의 완료 턴과 일치했다. |
| 취소 | 로컬 대역이 두 번째 sample의 스트림을 열고 기다리는 동안 `thread/sample/cancel`을 보냈다. 취소 요청은 성공했고 sample은 `-32603`과 `sample canceled`로 종료됐다. 부모 턴 목록은 그대로였고 총 provider 요청은 부모 1건과 sample 2건이었다. |

0.175.0 구현은 부모의 모델 문맥을 읽어 샘플에 전달한다. `disableMcp`는 Responses Lite와 상속된 도구 조건에 의존한다. 제품 Gateway는 현재 제한된 평문만 전달하는 독립 경로를 사용한다. [Codex 0.175.0 sample 구현](https://github.com/openai/codex/blob/rust-v0.175.0/codex-rs/app-server/src/thread_sample.rs#L166-L282)

### Hook과 MCP 실행 관찰

같은 Windows Codex 버전에 로컬 Responses 대역과 stdio MCP 대역을 연결했다. MCP 대역은 읽기 전용 도구 하나를 제공하고 프로세스 시작과 호출 메서드 이름을 기록했다. 빈 임시 프로필에 시험용 사용자 hook 7개를 정의했다. `hooks/list`의 출처를 확인하고 이 정의의 해시만 같은 프로필의 `hooks.state`에 등록했다. 각 hook은 이벤트 이름, 세션과 턴 식별자, 시작 방식을 임시 파일에 기록했다.

| 시험 | 관찰 결과 |
| --- | --- |
| 부모 턴 | `SessionStart` → `UserPromptSubmit` → `Stop`이 실행됐다. |
| 텍스트 결과와 취소 | 두 sample의 자식 세션에서 각각 `SessionStart` → `UserPromptSubmit` → `Interrupt` → `SessionEnd`가 실행됐다. 텍스트 sample은 RPC 결과를 반환했고, 취소한 sample은 `sample canceled`를 반환했다. 두 경우 모두 부모 턴 목록이 그대로였다. |
| MCP 선언 | `disableMcp: true`를 보냈으며, 이 로컬 Responses 공급자가 받은 sample 요청에도 MCP 도구 선언이 있었다. MCP 프로세스 시작은 1회였고 도구 목록 조회가 성공했다. |
| MCP 도구 응답 | 대역이 등록된 도구의 호출 항목을 반환했다. sample 결과는 `text: null`이었고 MCP의 `tools/call`, `PreToolUse`, `PostToolUse` 관찰은 각각 0건이었다. 자식 세션의 시작·종료 hook은 실행됐고 부모 턴 목록은 그대로였다. |

확인 범위는 해당 버전의 로컬 Responses 공급자와 사용자 hook이다. 관리형 hook과 다른 공급자에서의 동작은 별도다. 외부 모델 호출은 0회였다. 기존 대화의 원문 격리와 외부 모델의 품질·비용 비교는 제품 도입 전 검증 범위로 남긴다. [Codex 0.175.0 응답 가로채기 구현](https://github.com/openai/codex/blob/rust-v0.175.0/codex-rs/app-server/src/thread_sample.rs#L423-L452)
