// 뜻으로 찾는 검색 모델을 받고, 멈추고, 지우는 자리이다 (plan 65 V2, #4664). 설정의 프로젝트 맥락 안에 있다.
// main 은 파일만 받고 지운다. 모델을 쓰거나 놓으라는 말은 여기서 Gateway 에 한다.
import { useEffect } from "react";
import { create } from "zustand";

import type { SearchModelState } from "../../shared/bridge";
import { locale, t } from "../../shared/i18n";
import { MODEL_STATES, PROJECT_CHANGED, PROJECT_DISABLED, PROJECT_METHODS, type ModelParams, type ModelStatus } from "../../shared/projectContext";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { type ContextLink, useContextLink } from "./projectContextSettings";

const WAIT_MS = 25_000;
const AGAIN_MS = 10_000;
const COUNT_MS = 5_000;

/** `file` 은 이 PC 에 받은 것이고, `use` 는 Gateway 가 그것을 쓰는 상태이다. 이 요청을 모르는 Gateway 이면 `use` 가 없다. */
const useModel = create<{ file: SearchModelState | null; use: ModelStatus | null }>(() => ({ file: null, use: null }));

async function askModel({ client }: ContextLink, params: ModelParams): Promise<void> {
  const use = await client.requestBounded<ModelStatus>(PROJECT_METHODS.model, params, WAIT_MS);
  if (!MODEL_STATES.includes(use?.state) || ![use.made, use.total].every(Number.isSafeInteger)) throw new Error("invalid search model status");
  if (useContextLink.getState().link?.client === client) useModel.setState({ use });
}

/** 다 받은 모델은 쓰라고 한다. 지우기로 한 것은 놓았다는 답을 받은 뒤에 지운다. 되지 않으면 `ended` 가 참이 될 때까지 다시 한다. */
export async function settleSearchModel(link: ContextLink, use: boolean, ended: () => boolean): Promise<void> {
  while (!ended()) {
    try {
      await askModel(link, { use });
      break;
    } catch (error) {
      // 모델을 모르거나 맥락이 꺼진 Gateway 는 그 파일을 쓰지 않는다.
      if (error instanceof JsonRpcError && (error.code === -32601 || error.message === PROJECT_DISABLED)) break;
    }
    await new Promise((done) => setTimeout(done, AGAIN_MS));
  }
  if (!use && !ended()) await window.akra.searchModel.remove();
}

/** 앱에 한 번 둔다. 설정을 닫은 뒤에 다 받아도 Gateway 가 알고, 도중에 멈춘 지우기도 다음 접속에서 이어서 한다. */
export function useSearchModelFile(): void {
  const link = useContextLink((state) => state.link);
  const state = useModel(({ file }) => file?.state);
  useEffect(() => {
    let told = false;
    const stop = window.akra.searchModel.onChanged((file) => { told = true; useModel.setState({ file }); });
    void window.akra.searchModel.get().then((file) => { if (!told) useModel.setState({ file }); }, () => undefined);
    return () => { told = true; stop(); };
  }, []);
  useEffect(() => {
    if (!link || (state !== "ready" && state !== "removing")) return;
    let ended = false;
    void settleSearchModel(link, state === "ready", () => ended);
    return () => { ended = true; };
  }, [link, state]);
}

const FAILED = {
  network: "projectContext.model.failed.network",
  space: "projectContext.model.failed.space",
  mismatch: "projectContext.model.failed.mismatch",
  files: "projectContext.model.failed.files",
} as const;
const megabytes = (bytes: number) => Math.round(bytes / 1e6).toLocaleString(locale());

/** 모델을 아는 Gateway 가 답했을 때만 있다. 맥락을 끈 뒤에도 받은 모델은 지울 수 있다. */
export function SearchModel({ link, enabled }: { link: ContextLink; enabled: boolean }) {
  const { file, use } = useModel();
  const shown = file !== null && (enabled || file.state !== "absent");
  useEffect(() => {
    if (!shown) return;
    const read = () => { askModel(link, {}).catch(() => undefined); };
    useModel.setState({ use: null });
    read();
    return link.client.onNotification((method) => { if (method === PROJECT_CHANGED) read(); });
  }, [link, enabled, shown]);
  // Gateway 는 상태가 바뀔 때만 알린다. 만든 수는 이 화면만 보므로 여기서 묻는다.
  const making = shown && enabled && use?.state === "making";
  useEffect(() => {
    if (!making) return;
    const timer = setInterval(() => { askModel(link, {}).catch(() => undefined); }, COUNT_MS);
    return () => clearInterval(timer);
  }, [link, making]);
  if (!use || !shown) return null;
  return <div className="context-model" data-state={file.state} data-testid="context-model">
    {file.state === "absent" ? <Offer file={file} /> : file.state === "downloading" ? <Bar label={t("projectContext.model.downloading")} value={file.received} max={file.total}
      count={t("projectContext.model.received", { received: megabytes(file.received), size: megabytes(file.total) })}
      action={<button type="button" onClick={() => window.akra.searchModel.stop()} data-testid="context-model-stop">{t("projectContext.model.stop")}</button>} />
      : <Received file={file} use={use} enabled={enabled} />}
  </div>;
}

function Offer({ file: { failure, total, needed } }: { file: SearchModelState }) {
  const size = megabytes(total);
  const download = async () => {
    // 같은 것을 다시 받을 때는 다시 묻지 않는다.
    if (failure || await askConfirm(t("projectContext.model.confirm", { size }), t("projectContext.model.confirmAction"))) window.akra.searchModel.download();
  };
  return <div className="context-bar">
    {failure ? <p role="alert">{t(FAILED[failure], { needed: megabytes(needed) })}</p>
      : <p><strong>{t("projectContext.model.title")}</strong> {t("projectContext.model.why")}</p>}
    <button type="button" onClick={() => void download()} data-testid="context-model-download">{failure ? t("common.retry") : t("projectContext.model.download", { size })}</button>
  </div>;
}

function Received({ file: { state, failure, total }, use, enabled }: { file: SearchModelState; use: ModelStatus; enabled: boolean }) {
  if (state === "removing") return <p role={failure ? "alert" : "status"}>{failure ? `${t("projectContext.model.notDeleted")} ${t("projectContext.model.deleteLater")}` : t("projectContext.model.deleting")}</p>;
  const remove = async () => {
    if (await askConfirm(t("projectContext.model.deleteConfirm", { size: megabytes(total) }), t("projectContext.model.delete"))) await window.akra.searchModel.discard();
  };
  const action = <button type="button" onClick={() => void remove()} data-testid="context-model-delete"><Icon name="trash" size={14} />{t("projectContext.model.delete")}</button>;
  if (enabled && use.state === "making") return <Bar label={t("projectContext.model.making")} value={use.made} max={use.total}
    count={t("projectContext.model.made", { count: use.made.toLocaleString(locale()), total: use.total.toLocaleString(locale()) })} action={action} />;
  const text = failure ? t("projectContext.model.notDeleted") : !enabled ? t("projectContext.model.unused") : use.state === "ready" ? t("projectContext.model.ready")
    : use.state === "broken" ? t("projectContext.model.broken") : t("projectContext.model.starting");
  return <div className="context-bar"><p role={failure || (enabled && use.state === "broken") ? "alert" : "status"}>{text}</p>{action}</div>;
}

function Bar({ label, count, value, max, action }: { label: string; count: string; value: number; max: number; action: React.ReactNode }) {
  return <section className="context-reading" data-phase="reading" aria-label={label}>
    <div className="context-bar">
      <div><strong role="status">{label}</strong><p data-testid="context-model-count">{count}</p></div>
      {action}
    </div>
    <progress max={max || 1} value={value} aria-label={label} />
  </section>;
}
