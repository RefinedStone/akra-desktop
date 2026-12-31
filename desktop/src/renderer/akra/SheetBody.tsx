import type { ChunkState, RowMark, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { type ContextSnapshot, hidesText } from "./contextView";

const CHUNK_LABEL = { waiting: "akra.chunk.waiting", building: "akra.chunk.building", checking: "akra.chunk.checking", fixing: "akra.chunk.fixing", merged: "akra.chunk.merged", dropped: "akra.chunk.dropped" } as const;
const MARK_LABEL = { open: "akra.mark.open", yes: "akra.mark.yes", no: "akra.mark.no", attention: "akra.mark.attention" } as const;

type ObjectValue = Record<string, unknown>;
const object = (value: unknown): ObjectValue | null =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value as ObjectValue : null;
const text = (value: unknown): string => typeof value === "string" ? value : "";
const rows = (value: unknown): unknown[] => Array.isArray(value) ? value : [];
const CHUNK_TONE: Record<ChunkState, string> = { waiting: "plain", building: "run", checking: "run", fixing: "warn", merged: "ok", dropped: "off" };
const MARK_TONE: Record<RowMark, string> = { open: "plain", yes: "ok", no: "off", attention: "warn" };
const mark = (value: unknown): RowMark | null => typeof value === "string" && Object.hasOwn(MARK_TONE, value) ? value as RowMark : null;

/** Only a public text field is a forward-compatible fallback. Never stringify an internal payload. */
function Fallback({ value }: { value: unknown }) {
  return <p className="akra-text">{text(object(value)?.text) || t("akra.unsupported")}</p>;
}

function ListItem({ value, view, context }: { value: unknown; view: WorkView; context: ContextSnapshot | null }) {
  const row = object(value);
  if (row?.kind === "chunk") {
    const chunk = view.work.chunks.find((each) => each.id === row.chunkId);
    if (!chunk) return <li><Fallback value={null} /></li>;
    const hidden = hidesText(context, view, chunk.id);
    return <li data-tone={CHUNK_TONE[chunk.state]}>
      <span className="akra-grow"><span>{hidden ? t("akra.partHidden") : chunk.title}</span>{!hidden && chunk.note && <span className="akra-note">{chunk.note}</span>}</span>
      <span className="akra-state">{t(CHUNK_LABEL[chunk.state])}{chunk.pull && ` · ${t("akra.chunk.pull", { number: chunk.pull.number })}`}</span>
    </li>;
  }
  if (row?.kind !== "text") return <li><Fallback value={row} /></li>;
  const status = mark(row.mark);
  return <li data-tone={status ? MARK_TONE[status] : "plain"}>
    <span className="akra-grow">{text(row.text)}{text(row.note) && <span className="akra-note">{text(row.note)}</span>}</span>
    {status && <span className="akra-state">{t(MARK_LABEL[status])}</span>}
  </li>;
}

function FactItem({ value, view, context }: { value: unknown; view: WorkView; context: ContextSnapshot | null }) {
  const row = object(value);
  if (row?.kind === "decision") {
    const decision = view.work.decisions.find((each) => each.id === row.decisionId);
    if (!decision) return <li><Fallback value={null} /></li>;
    // 빌린 뒤에 그 프로젝트를 잠그거나 잊을 수 있다. 물음은 그 답을 본 봇의 글이다. 사람이 한 답은 보인다.
    if (hidesText(context, view, decision.id)) return <li>
      <span className="akra-fact-name">{t("akra.askHidden")}</span>
      {decision.by === "person" ? <span className="akra-grow">{decision.answer ?? t("akra.decide")}</span> : <span className="akra-grow akra-dim">{t("akra.pastHidden")}</span>}
    </li>;
    return <li data-tone={decision.answer !== null ? "plain" : decision.by === "person" ? "warn" : "run"}>
      <span className="akra-fact-name">{decision.ask}</span>
      <span className="akra-grow">{decision.answer ?? t(decision.by === "person" ? "akra.decide" : "akra.researching")}</span>
      {decision.source && <span className="akra-dim">{decision.source}</span>}
    </li>;
  }
  if (row?.kind !== "value") return <li><Fallback value={row} /></li>;
  const status = mark(row.mark);
  return <li data-tone={status ? MARK_TONE[status] : "plain"}>
    <span className="akra-fact-name">{text(row.name)}</span><span className="akra-grow">{text(row.value)}</span>
    <span className="akra-dim">{text(row.source)}</span>
    {status && <span className="akra-state">{t(MARK_LABEL[status])}</span>}
  </li>;
}

/** Common renderer: it knows four parts, never feature/research/bug categories. Strings stay text, not HTML. */
export function SheetBody({ body, view, context, hidden = false }: { body: unknown; view: WorkView; context: ContextSnapshot | null; hidden?: boolean }) {
  const part = object(body);
  if (hidden) {
    // 결정은 줄마다 보일 수 있는지 안다. 나머지는 봇이 쓴 글이다.
    const decisions = part?.kind === "facts" ? rows(part.rows).filter((row) => object(row)?.kind === "decision") : [];
    if (!decisions.length) return <p className="akra-text akra-dim">{t("akra.partHidden")}</p>;
    return <ul className="akra-facts">{decisions.map((row, index) => <FactItem key={index} value={row} view={view} context={context} />)}</ul>;
  }
  switch (part?.kind) {
    case "text": return <p className="akra-text">{text(part.text)}</p>;
    case "list": return <ol className="akra-list">{rows(part.rows).map((row, index) => <ListItem key={index} value={row} view={view} context={context} />)}</ol>;
    case "facts": return <ul className="akra-facts">{rows(part.rows).map((row, index) => <FactItem key={index} value={row} view={view} context={context} />)}</ul>;
    case "table": return <div className="akra-table-scroll" tabIndex={0} role="region" aria-label={t("akra.table")}>
      <table className="akra-table"><thead><tr>{rows(part.columns).map((column, index) => <th key={index} scope="col">{text(column)}</th>)}</tr></thead>
        <tbody>{rows(part.rows).map((row, index) => <tr key={index}>{rows(row).map((cell, at) => <td key={at}>{text(cell)}</td>)}</tr>)}</tbody>
      </table>
    </div>;
    default: return <Fallback value={body} />;
  }
}
