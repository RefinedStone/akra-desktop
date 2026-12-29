// 터미널 출력에서 글을 찾는다. 스크롤백까지 버퍼 전체를 본다.
import type { IBuffer, IBufferLine } from "@xterm/xterm";

import { findNeedle, matchOffsets } from "../conversation/find";

type Buffer = Pick<IBuffer, "getLine" | "length">;

/** 두 칸 글자가 `row` 의 마지막 한 칸에 들어가지 못해 다음 줄로 갔다. 그 빈칸은 글이 아니다. */
export function endsWithPadding(buffer: Pick<Buffer, "getLine">, row: number): boolean {
  const line = buffer.getLine(row), next = buffer.getLine(row + 1), last = line?.getCell(line.length - 1);
  // 폭이 0 인 칸은 두 칸 글자의 뒷부분이다.
  return last?.getChars() === "" && last.getWidth() === 1 && next?.isWrapped === true && next.getCell(0)?.getWidth() === 2;
}

/** 찾은 글의 첫 글자와 마지막 글자이다. `row` 는 버퍼의 줄이고 `at` 은 그 줄에서 몇째 글자인지이다. */
export interface Found {
  row: number;
  at: number;
  endRow: number;
  endAt: number;
}

/** 소문자로 바꾸면 길이가 달라지는 글자는 `İ` 하나이다. 길이가 달라지면 찾은 자리가 밀린다. */
const sameLength = (text: string): string => text.replaceAll("İ", "i");

/** 대소문자를 가리지 않는다. 화면 폭에서 넘친 줄은 한 줄로 본다. */
export function findInBuffer(buffer: Buffer, query: string): Found[] {
  const needle = findNeedle(sameLength(query)), found: Found[] = [];
  if (needle === "") return found;
  for (let row = 0; row < buffer.length;) {
    const first = row, starts: number[] = [];
    let text = "";
    do {
      starts.push(text.length);
      text += buffer.getLine(row)?.translateToString().slice(0, endsWithPadding(buffer, row) ? -1 : undefined) ?? "";
      row += 1;
    } while (buffer.getLine(row)?.isWrapped);
    let part = 0;
    for (const at of matchOffsets(sameLength(text).toLowerCase(), needle)) {
      const last = at + needle.length - 1;
      while (starts[part + 1]! <= at) part += 1;
      let end = part;
      while (starts[end + 1]! <= last) end += 1;
      found.push({ row: first + part, at: at - starts[part]!, endRow: first + end, endAt: last - starts[end]! });
    }
  }
  return found;
}

/** `at` 번째 글자의 칸과 폭이다. 한글은 두 칸이고, 한 칸에 글자가 여럿일 수 있다. */
function cellOf(line: IBufferLine | undefined, at: number): { x: number; width: number } {
  let passed = 0;
  for (let x = 0; line && x < line.length; x += 1) {
    const cell = line.getCell(x);
    if (!cell || cell.getWidth() === 0) continue;
    passed += cell.getChars().length || 1;
    if (at < passed) return { x, width: cell.getWidth() };
  }
  return { x: 0, width: 0 };
}

/** 찾은 글을 고를 칸과 길이이다. */
export function cellsOf(buffer: Buffer, columns: number, { row, at, endRow, endAt }: Found): { column: number; length: number } {
  const start = cellOf(buffer.getLine(row), at), end = cellOf(buffer.getLine(endRow), endAt);
  return { column: start.x, length: (endRow - row) * columns + end.x + end.width - start.x };
}
