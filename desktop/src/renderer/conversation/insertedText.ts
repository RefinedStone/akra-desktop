/**
 * 단추나 후보로 입력창에 넣은 글을 `Ctrl/⌘+Z` 로 뺀다. 코드가 값을 바꾸면 브라우저는 그 앞의 되돌리기 기록을 버린다.
 * 넣은 뒤에 친 글은 브라우저가 되돌리고, 넣은 그대로가 되면 여기에서 이어받는다.
 */
export class InsertedText {
  private steps: { before: string; after: string }[] = [];
  private undone: { before: string; after: string }[] = [];

  /** 사람이 마지막으로 새로 친 글이다. 브라우저의 되돌리기로 바뀐 글은 아니다. */
  private written: string;

  constructor(private last: string) {
    this.written = last;
  }

  /** `byHistory` 는 브라우저의 되돌리기와 다시 실행이다. 새로 친 글은 되돌린 것을 다시 넣을 수 없게 한다. */
  typed(text: string, byHistory: boolean): void {
    this.last = text;
    if (byHistory) return;
    this.written = text;
    this.undone = [];
  }

  /** 그린 글이 사람이 친 글과 다르면 코드가 넣은 것이다. 비운 것은 보낸 것이므로 되돌리지 않는다. 보낸 글은 ↑ 키로 부른다. */
  shown(text: string): void {
    if (text === this.last) return;
    this.steps = text === "" ? [] : [...this.steps, { before: this.last, after: text }];
    this.undone = [];
    this.written = this.last = text;
  }

  undo(text: string): string | null {
    const step = this.steps.at(-1);
    if (step?.after !== text) return null;
    this.steps.pop();
    // 넣은 글 뒤에 친 글을 브라우저가 이미 되돌렸다. 값을 바꾸면 그 기록이 사라지므로 여기에서 이어서 다시 넣는다.
    if (this.written !== text) this.undone.push({ before: text, after: this.written });
    this.undone.push(step);
    return this.written = this.last = step.before;
  }

  redo(text: string): string | null {
    const step = this.undone.at(-1);
    if (step?.before !== text) return null;
    this.undone.pop();
    this.steps.push(step);
    return this.written = this.last = step.after;
  }
}
