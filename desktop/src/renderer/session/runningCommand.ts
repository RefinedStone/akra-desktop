/** Codex 의 `thread/backgroundTerminals/list` 의 한 줄이다. 실험 API 의 것이라서 생성한 타입에 없다. */
export interface RunningCommand {
  itemId: string;
  processId: string;
  command: string;
  cwd: string;
}
