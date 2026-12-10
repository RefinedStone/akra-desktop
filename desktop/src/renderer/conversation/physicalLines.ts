/** Retains LF, CRLF, and an unterminated final line without adding an empty row at EOF. */
export function splitPhysicalLines(text: string): string[] {
  const lines: string[] = [];
  let start = 0;
  let newline = text.indexOf("\n");
  while (newline !== -1) {
    lines.push(text.slice(start, newline + 1));
    start = newline + 1;
    newline = text.indexOf("\n", start);
  }
  if (start < text.length) lines.push(text.slice(start));
  return lines;
}
