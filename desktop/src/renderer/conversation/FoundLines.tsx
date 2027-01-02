import { useEffect, useRef } from "react";

import { t } from "../../shared/i18n";
import { type ChangedLine, excerpt } from "./changeSearch";

/** 화면에 두는 찾은 줄의 수이다. Enter 는 그 뒤의 줄에도 간다. */
const FOUND_SHOWN = 200;

/** 바뀐 줄에서 찾은 곳이다. 파일을 하나씩 펼치지 않고 어디에 있는지 본다. */
export function FoundLines({ lines, at, query, truncated, error, onPick }: {
  lines: readonly ChangedLine[]; at: number; query: string; truncated: boolean; error: string | null; onPick(index: number): void;
}) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => { list.current?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" }); }, [at]);
  if (error) return <p className="error diff-hint" role="alert">{t("conversation.linesNotFound", { reason: error })}</p>;
  if (lines.length === 0) return truncated ? <p className="muted diff-hint" role="status">{t("conversation.searchedPart")}</p> : null;
  return <section className="found-lines" aria-label={t("conversation.foundPlaces")} data-testid="found-lines">
    <p className="muted" role="status">
      {[t("conversation.foundLines", { at: at >= 0 ? `${at + 1}/` : "", count: lines.length }), t("conversation.fileCount", { count: new Set(lines.map(({ path }) => path)).size }), truncated && t("conversation.searchedPartShort")].filter(Boolean).join(" · ")}
    </p>
    <ul ref={list}>{lines.slice(0, FOUND_SHOWN).map((line, index) => {
      const { before, hit, after } = excerpt(line.text, query), name = `${line.path.slice(line.path.lastIndexOf("/") + 1)}:${line.line}`;
      return <li key={`${line.side}:${line.path}:${line.line}`}>
        <button type="button" className="found-line" title={`${line.path}:${line.line}`} aria-current={index === at || undefined} onClick={() => onPick(index)}>
          <span className="found-place">{name}</span>
          <span className={line.side === "old" ? "diff-count-del" : "diff-count-add"} aria-label={line.side === "old" ? t("conversation.removedLine") : t("conversation.addedLine")}>{line.side === "old" ? "−" : "+"}</span>
          <code>{before}<mark>{hit}</mark>{after}</code>
        </button>
      </li>;
    })}</ul>
  </section>;
}
