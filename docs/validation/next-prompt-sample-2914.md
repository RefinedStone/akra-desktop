# #2914 Codex thread/sample 검증 경로

## 실제 0.171.0 계약

- [공개 구현](https://github.com/openai/codex/blob/rust-v0.171.0/codex-rs/app-server/src/thread_sample.rs#L76-L229): experimental 요청이며 persistent root의 최신 완료 턴을 요구하고, 부모 설정/유효 모델 문맥을 상속한다. ephemeral 원본은 거절한다. 0.171.0은 per-sample model override가 없고 프롬프트는 4,000 bytes 이하이다. disableMcp는 Responses Lite의 특정 inherited tool 조건에서만 적용되므로 일반적인 MCP 격리를 증명하지 않는다. 원본 history revision은 server가 다시 비교하고 sample interceptor는 도구 결과를 실행하지 않고 null로 반환하지만, 전체 hook/lifecycle과 숨겨진 문맥까지 안전하다고 가정하지 않는다.
- 제품 Gateway의 보조 모델은 현재 제한된 안전 텍스트만 받는다. 일반 사용자 thread의 숨겨진 history, injected context, Vault 복원, hooks를 안전하게 증명하지 못한 상태에서 arbitrary source ID를 받아 sample을 호출하지 않는다. 그래서 이 PR은 **검증 전용 native RPC probe**이며 제품 capability를 켜지 않는다.

## 이번 구현 및 시험

- private synthetic persistent root / 최신 완료 턴 증거의 모델/부모/상태/환경/정확한 사용자와 final 텍스트, 명령/도구 item 부재를 검사하고 thread/read before/after snapshot의 동등성을 요구한다.
- 0.171.0 sample request에 sourceTurnId 계약, disableMcp/interruptOnCancel, 4,000 bytes 제한 및 model override 부재를 적용한다. sample 결과의 sourceTurnId, responseId, bounded text/nullable text 및 보고 토큰을 검증한다. timeout 시 정확한 requestId로 cancel을 best effort 전송하고 caller가 독립 server를 정리하는 계약을 명시한다. before/sample/after는 단일 절대 deadline을 공유하고, cancel은 별도 250ms 예산의 best effort다. 성공 snapshot 이후에만 후보를 반환하고 source 변경/후속 read 실패 시 이미 받은 사용량은 오류와 함께 보존한다. nullable text는 tool attempt와 textless를 구분할 수 없어 명시적 JSON null과 구분되는 incomplete로 기록한다. 실제 제품 strict parser·Gateway admission 연동은 아직 하지 않는다.
- Windows Rust sample 집중 시험 3/3 통과. 합성 JSONL server로 source invariant, late source change, malformed usage, timeout cancel/no retry를 확인했다.
- stock Codex 0.171.0 빈 임시 CODEX_HOME 실제 no-turn 시험 1/1 통과: sampleMethodPresent=true, ephemeralRejected=true, JSON-RPC error -32600, modelTurns=0. 기존 사용자 계정 또는 대화는 사용하지 않았다.

## 남은 조건

실제 성공한 persistent synthetic sample과 lifecycle mock test, 원본 문맥 redaction/격리의 신뢰 가능한 provider 계약, production Gateway의 source admission/capability 및 strict parser 연결, 실제 품질·비용 비교가 필요하다. 기존 profile의 글로벌 instructionSources가 독립 native 요청에도 로드되는 blocker는 별도 live 검증 PR에 기록한다. `thread/sample`을 일상 대화에서 사용 가능하다고 표시하지 않는다. #2914는 open 유지.
