// Notion 업무 패널이다 (plan 21 3단계). Gateway 의 MCP hub 로 Notion 을 읽는다. 로그인은 hub 가 하므로 패널에는
// 연결 화면이 없다. 등록이나 로그인이 필요하면 `akra mcp` 명령을 보여 준다. 열 때 최근 페이지를 읽고, 검색은
// 사용자가 요청할 때만 한다. "스레드로 넘기기" 는 페이지 내용으로 새 스레드를 만들고 입력창만 채운다.
import { type FormEvent, useEffect, useMemo, useState } from "react";

import type { NotionBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { type GatewayRequest, NOTION_SERVER, NotionHub, type NotionHubState, type NotionPage, type NotionTools } from "./notionHub";
import { useAction } from "./useAction";

const ADD_COMMAND = `akra mcp add ${NOTION_SERVER} --url https://mcp.notion.com/mcp`;
const LOGIN_COMMAND = `akra mcp login ${NOTION_SERVER}`;
const JSON_RPC_METHOD_NOT_FOUND = -32601;

type HubView = { phase: "loading" } | { phase: "unsupported" } | { phase: "error"; message: string } | { phase: "state"; state: NotionHubState };
type ListState =
  | { phase: "idle" }
  | { phase: "loading" }
  | { phase: "loaded"; title: string; pages: NotionPage[] }
  | { phase: "failed"; message: string };

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function Commands({ commands, note }: { commands: string[]; note: string }) {
  return (
    <div className="work-section" data-testid="notion-setup">
      <p className="muted">{note}</p>
      {commands.map((command) => (
        <pre key={command} className="work-command">
          {command}
        </pre>
      ))}
      <p className="muted">{t("work.notionLogin")}</p>
    </div>
  );
}

/** Notion MCP 가 주는 종류의 이름이다. 모르는 종류는 그대로 보인다. */
const TYPE_LABEL = new Map([["page", t("work.page")], ["database", t("work.database")]]);

function PageRow({
  page,
  notion,
  onHandOff,
}: {
  page: NotionPage;
  notion: NotionBridge;
  onHandOff(page: NotionPage): Promise<void>;
}) {
  const { busy, error, run } = useAction();
  const handOff = () => run(async () => onHandOff(page));
  return (
    <li className="work-item" data-testid="notion-page">
      <button type="button" className="work-link" onClick={() => notion.openExternal(page.url)} title={page.url}>
        {page.title}
      </button>
      <div className="work-meta">
        {page.type && <span className="muted">{TYPE_LABEL.get(page.type) ?? page.type}</span>}
        <button type="button" onClick={() => void handOff()} disabled={busy} data-testid="notion-hand-off">
          {busy ? t("common.loading") : t("work.toThread")}
        </button>
      </div>
      {error && <div className="error">{error}</div>}
    </li>
  );
}

export function NotionPanel({
  request,
  notion,
  onHandOff,
}: {
  request: GatewayRequest;
  notion: NotionBridge;
  onHandOff(prompt: string): Promise<void>;
}) {
  const hub = useMemo(() => new NotionHub(request), [request]);
  const [view, setView] = useState<HubView>({ phase: "loading" });
  const [list, setList] = useState<ListState>({ phase: "idle" });
  const [query, setQuery] = useState("");
  const tools: NotionTools | null = view.phase === "state" && view.state.kind === "ready" ? view.state.tools : null;

  const check = () => {
    setView({ phase: "loading" });
    hub.state().then(
      (state) => setView({ phase: "state", state }),
      (error: unknown) =>
        setView(
          error instanceof JsonRpcError && error.code === JSON_RPC_METHOD_NOT_FOUND
            ? { phase: "unsupported" }
            : { phase: "error", message: message(error) },
        ),
    );
  };

  const load = (title: string, read: (ready: NotionTools) => Promise<NotionPage[]>) => {
    if (!tools) return;
    setList({ phase: "loading" });
    read(tools).then(
      (pages) => setList({ phase: "loaded", title, pages }),
      (error: unknown) => setList({ phase: "failed", message: message(error) }),
    );
  };

  useEffect(check, [hub]);
  useEffect(() => {
    if (tools?.recent) load(t("work.recentPages"), (ready) => hub.recent(ready));
  }, [tools]);

  const search = (event: FormEvent) => {
    event.preventDefault();
    const words = query.trim();
    if (words) load(t("work.search", { words }), (ready) => hub.search(ready, words));
  };
  const handOff = async (page: NotionPage) => {
    if (!tools) return;
    await onHandOff(await hub.pagePrompt(tools, page.url));
  };

  return (
    <aside className="work-panel" data-testid="notion-panel">
      <div className="work-header">
        <strong>Notion</strong>
        <span className="muted">MCP hub</span>
        <span className="work-actions">
          <button type="button" onClick={check} disabled={view.phase === "loading"} data-testid="notion-recheck">
            {view.phase === "loading" ? t("common.checking") : t("common.checkAgain")}
          </button>
        </span>
      </div>
      {view.phase === "unsupported" && (
        <div className="error work-section" data-testid="notion-unsupported">
          {t("work.hubUnsupported")}
        </div>
      )}
      {view.phase === "error" && (
        <div className="error work-section" data-testid="notion-error">
          {view.message}
        </div>
      )}
      {view.phase === "state" && view.state.kind === "unregistered" && (
        <Commands commands={[ADD_COMMAND, LOGIN_COMMAND]} note={t("work.hubNoNotion")} />
      )}
      {view.phase === "state" && view.state.kind === "needsLogin" && (
        <Commands commands={[LOGIN_COMMAND]} note={t("work.notionSignIn")} />
      )}
      {view.phase === "state" && view.state.kind === "failed" && (
        <div className="error work-section" data-testid="notion-error">
          {view.state.detail}
        </div>
      )}
      {tools && (
        <div className="work-scroll">
          <form className="work-section publish-buttons" onSubmit={search} data-testid="notion-search">
            <input value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t("work.notionSearch")} aria-label={t("work.notionSearch")} />
            <button type="submit" disabled={!query.trim() || list.phase === "loading"}>
              {t("work.searchButton")}
            </button>
          </form>
          {list.phase === "loading" && <p className="muted work-section">{t("common.loading")}</p>}
          {list.phase === "failed" && (
            <div className="error work-section" data-testid="notion-error">
              {list.message}
            </div>
          )}
          {list.phase === "loaded" && (
            <section className="work-section">
              <h3>
                {list.title} ({list.pages.length})
              </h3>
              {list.pages.length === 0 && <p className="muted">{t("work.noPages")}</p>}
              <ul>
                {list.pages.map((page) => (
                  <PageRow key={page.url} page={page} notion={notion} onHandOff={handOff} />
                ))}
              </ul>
            </section>
          )}
        </div>
      )}
    </aside>
  );
}
