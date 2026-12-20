# Desktop 외부 CLI 사용

## 창에 연결

1. Windows 또는 macOS에서 연결할 로컬 Desktop 창을 엽니다.
2. 파일 메뉴에서 **외부 CLI 연결…**을 고릅니다. **터미널 명령 복사**를 눌러 같은 컴퓨터의 터미널에 붙여 넣습니다.
3. 터미널과 Desktop의 짝짓기 번호가 일치하면 Desktop에서 **허용**을 누릅니다. 터미널의 `session/pair` 응답이 `done`이면 요청을 보낼 수 있습니다.

## 요청 보내기

터미널에 JSON을 한 줄씩 입력합니다. Desktop은 응답의 `request_id`에 같은 값을 돌려줍니다.

```json
{"request_id":"1","method":"screen/read"}
{"request_id":"2","method":"panel/open","params":{"target_id":"<screen/read의 검토 패널 ID>"}}
{"request_id":"3","method":"review/read"}
{"request_id":"4","method":"review/navigate","params":{"target_id":"<항목 ID>","action":"select"}}
{"request_id":"5","method":"review/navigate","params":{"target_id":"<항목 ID>","action":"open"}}
{"request_id":"6","method":"review/read"}
{"request_id":"7","method":"review/navigate","params":{"target_id":"<새 항목 ID>","action":"line","side":"new","line":2}}
```

- `screen/read`는 창의 화면 종류와 검토 패널 ID를 반환합니다. `panel/open`의 `done`은 열린 패널 ID를 반환합니다.
- `review/read`는 현재 변경 목록의 처음 128개 항목에서 ID, 줄, 상태를 반환합니다. 파일을 펼쳐 비교 화면이 나타나면 목록을 다시 읽어 새 ID로 줄을 선택합니다. `side`는 `old` 또는 `new`입니다.
- `theme/read`는 `light` 또는 `dark`를 반환합니다. `theme/prepare`는 `params.theme`, `thread/prepare`는 Desktop에서 복사한 로컬 `params.thread_id`를 받습니다. `awaiting_user`에는 준비 ID와 만료 시각이 있습니다. 창에서 제안을 확인합니다. `session/status`에서 준비 결과를 봅니다.
- `stale`이면 현재 화면과 목록을 다시 읽습니다. `needs_user`와 `user_editing`이면 창에서 열어 둔 대화 상자나 편집을 마칩니다. `busy`이면 진행 중인 동작이 끝난 뒤 다시 요청합니다. `denied`이면 메서드와 줄 범위를 확인합니다. `timeout`이면 만료된 제안을 다시 준비합니다.

## 연결 끊기

파일 메뉴에서 **외부 CLI 연결 끊기**를 고릅니다. 터미널 입력을 끝내도 연결이 닫힙니다. 창을 숨기거나 닫거나 스레드를 바꾸면 Desktop이 기존 연결을 끝냅니다. 이후 작업할 창에서 다시 연결합니다.
