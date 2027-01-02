// 강제 push 와, 강제 push 를 막는 브랜치의 목록이다. 펼칠 때마다, 그리고 명령이 거절할 때 목록을 다시 읽는다: 다른 작업 트리나
// 터미널이 목적지와 목록을 바꿀 수 있다. 목록을 바꾸는 일과 강제 push 는 Akra 의 명령이
// 시스템 창을 띄워 이름을 다시 받은 뒤에 한다. 화면은 그 확인을 대신하지 못한다.
import { useState } from "react";

import type { AkraBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { type Protection, protectionError, protectionFrom, type ProtectionRow } from "./protection";
import "./protectedPush.css";

type Action = "review" | "add" | "remove" | "force-push";

const ROW_NOTE: Record<ProtectionRow["kind"], string> = { automatic: t("git.protectedAuto"), added: t("git.protectedAdded"), off: t("git.protectedOff") };

export function ProtectedPush({ cwd, branch, git, refresh }: { cwd: string; branch: string; git: Pick<AkraBridge, "gitOperator">; refresh(): void }) {
  const [protection, setProtection] = useState<Protection | null>(null);
  const [busy, setBusy] = useState<"read" | Action | null>(null);
  const [note, setNote] = useState<{ text: string; failed: boolean } | null>(null);
  const [rule, setRule] = useState("");
  const [destination, setDestination] = useState(branch);

  const read = async () => {
    setBusy("read");
    try {
      setProtection(protectionFrom(await git.gitOperator(cwd, "list")));
    } catch (error) {
      setProtection(null);
      setNote({ text: t("git.protectionUnreadable", { reason: protectionError(error) }), failed: true });
    } finally {
      setBusy(null);
    }
  };
  const run = async (action: Action, name?: string) => {
    setBusy(action);
    setNote(null);
    try {
      await git.gitOperator(cwd, action, name);
    } catch (error) {
      await read();
      setNote({ text: protectionError(error), failed: true });
      return;
    }
    if (action === "force-push") {
      setNote({ text: t("git.overwrote", { branch: name! }), failed: false });
      setBusy(null);
      refresh();
      return;
    }
    if (action === "add") setRule("");
    setNote({ text: t("git.protectionSaved"), failed: false });
    await read();
  };

  return (
    <details className="protected-push" data-testid="protected-push" onToggle={(event) => { if (event.currentTarget.open && !busy) { setNote(null); void read(); } }}>
      <summary>{t("git.forcePushTitle")}</summary>
      {busy === "read" && !protection && <p className="muted">{t("git.readingProtection")}</p>}
      {!protection && busy === null && note && <button type="button" className="button" onClick={() => { setNote(null); void read(); }}>{t("git.readAgain")}</button>}
      {protection && <>
        <p className="muted">{t("git.protectionHint")}</p>
        {!protection.reviewed && (
          <div className="protected-push-line">
            <span className="warning">{t("git.protectionUnreviewed")}</span>
            <button type="button" className="button" disabled={busy !== null} onClick={() => void run("review")}>{t("git.protectionReviewed")}</button>
          </div>
        )}
        <ul aria-label={t("git.protectedBranches")}>
          {protection.rows.map(({ name, kind }) => (
            <li key={name} className="protected-push-line" data-testid="protected-branch" data-kind={kind}>
              <span><code>{name}</code> <span className="muted">{ROW_NOTE[kind]}</span></span>
              <button type="button" className="button" disabled={busy !== null} aria-label={`${name} ${kind === "off" ? t("git.protectAgain") : t("git.unprotect")}`}
                onClick={() => void run(kind === "off" ? "add" : "remove", name)}>{kind === "off" ? t("git.protectAgain") : t("git.unprotect")}</button>
            </li>
          ))}
        </ul>
        <form className="protected-push-line" onSubmit={(event) => { event.preventDefault(); void run("add", rule.trim()); }}>
          <input aria-label={t("git.protectWhat")} placeholder={t("git.protectWhatExample")} value={rule} maxLength={255} onChange={(event) => setRule(event.target.value)} />
          <button type="submit" className="button" disabled={busy !== null || rule.trim() === ""}>{t("git.addProtection")}</button>
        </form>
        <p className="muted">{t("git.overwriteHint", { branch })}</p>
        <form className="protected-push-line" onSubmit={(event) => { event.preventDefault(); void run("force-push", destination.trim()); }}>
          <input aria-label={t("git.forceTarget")} title={protection.url} value={destination} maxLength={255} onChange={(event) => setDestination(event.target.value)} />
          <button type="submit" className="button protected-push-force" disabled={busy !== null || !protection.reviewed || destination.trim() === ""}>
            {busy === "force-push" ? t("git.waitingConfirm") : t("git.forcePush")}
          </button>
        </form>
      </>}
      {note && <p className={note.failed ? "error" : "muted"} role={note.failed ? "alert" : "status"}>{note.text}</p>}
    </details>
  );
}
