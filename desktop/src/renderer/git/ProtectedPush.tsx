// 강제 push 와, 강제 push 를 막는 브랜치의 목록이다. 펼칠 때마다, 그리고 명령이 거절할 때 목록을 다시 읽는다: 다른 작업 트리나
// 터미널이 목적지와 목록을 바꿀 수 있다. 목록을 바꾸는 일과 강제 push 는 Akra 의 명령이
// 시스템 창을 띄워 이름을 다시 받은 뒤에 한다. 화면은 그 확인을 대신하지 못한다.
import { useState } from "react";

import type { AkraBridge } from "../../shared/bridge";
import { type Protection, protectionError, protectionFrom, type ProtectionRow } from "./protection";
import "./protectedPush.css";

type Action = "review" | "add" | "remove" | "force-push";

const ROW_NOTE: Record<ProtectionRow["kind"], string> = { automatic: "자동으로 보호", added: "직접 추가", off: "보호를 해제함" };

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
      setNote({ text: `보호 목록을 읽지 못했습니다. ${protectionError(error)}`, failed: true });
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
      setNote({ text: `origin 의 ${name} 을(를) 덮어썼습니다.`, failed: false });
      setBusy(null);
      refresh();
      return;
    }
    if (action === "add") setRule("");
    setNote({ text: "보호 목록을 저장했습니다.", failed: false });
    await read();
  };

  return (
    <details className="protected-push" data-testid="protected-push" onToggle={(event) => { if (event.currentTarget.open && !busy) { setNote(null); void read(); } }}>
      <summary>강제 push 와 보호 브랜치</summary>
      {busy === "read" && !protection && <p className="muted">보호 목록을 읽는 중…</p>}
      {!protection && busy === null && note && <button type="button" className="button" onClick={() => { setNote(null); void read(); }}>다시 읽기</button>}
      {protection && <>
        <p className="muted">아래 브랜치는 Akra 가 강제 push 를 막습니다. GitHub 의 보호 설정과는 다릅니다. 바꿀 때마다 시스템 창에서 이름을 다시 입력합니다.</p>
        {!protection.reviewed && (
          <div className="protected-push-line">
            <span className="warning">목록을 아직 검토하지 않아서 강제 push 를 쓸 수 없습니다.</span>
            <button type="button" className="button" disabled={busy !== null} onClick={() => void run("review")}>이 목록으로 검토 완료</button>
          </div>
        )}
        <ul aria-label="보호 브랜치">
          {protection.rows.map(({ name, kind }) => (
            <li key={name} className="protected-push-line" data-testid="protected-branch" data-kind={kind}>
              <span><code>{name}</code> <span className="muted">{ROW_NOTE[kind]}</span></span>
              <button type="button" className="button" disabled={busy !== null} aria-label={`${name} ${kind === "off" ? "다시 보호" : "보호 해제"}`}
                onClick={() => void run(kind === "off" ? "add" : "remove", name)}>{kind === "off" ? "다시 보호" : "보호 해제"}</button>
            </li>
          ))}
        </ul>
        <form className="protected-push-line" onSubmit={(event) => { event.preventDefault(); void run("add", rule.trim()); }}>
          <input aria-label="보호할 브랜치나 패턴" placeholder="보호할 브랜치나 패턴 (release/*)" value={rule} maxLength={255} onChange={(event) => setRule(event.target.value)} />
          <button type="submit" className="button" disabled={busy !== null || rule.trim() === ""}>보호 추가</button>
        </form>
        <p className="muted">지금 브랜치 {branch} 로 origin 의 브랜치를 덮어씁니다. 시스템 창이 사라지는 커밋을 먼저 보입니다.</p>
        <form className="protected-push-line" onSubmit={(event) => { event.preventDefault(); void run("force-push", destination.trim()); }}>
          <input aria-label="강제로 push 할 origin 의 브랜치" title={protection.url} value={destination} maxLength={255} onChange={(event) => setDestination(event.target.value)} />
          <button type="submit" className="button protected-push-force" disabled={busy !== null || !protection.reviewed || destination.trim() === ""}>
            {busy === "force-push" ? "확인을 기다리는 중…" : "강제 push…"}
          </button>
        </form>
      </>}
      {note && <p className={note.failed ? "error" : "muted"} role={note.failed ? "alert" : "status"}>{note.text}</p>}
    </details>
  );
}
