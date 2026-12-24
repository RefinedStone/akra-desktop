import { Icon } from "../../src/renderer/design/icons";
import type { StartCheck } from "./core";
import "./start.css";

const MARK = { ok: "완료", todo: "할 일", blocked: "막힘", wait: "기다림" } as const;

export function Mark({ check }: { check: StartCheck }) {
  return <span className={`c57-mark c57-${check.state}`} role="img" aria-label={MARK[check.state]}>{check.state === "ok" && <Icon name="check" size={11} />}</span>;
}

export function Command({ text }: { text: string }) {
  return <span className="c57-command"><code>{text}</code><button type="button" className="button">복사</button></span>;
}

export function Row({ check, primary }: { check: StartCheck; primary: boolean }) {
  return <li className="c57-row" data-state={check.state}>
    <Mark check={check} />
    <span className="c57-text"><strong>{check.title}</strong><span>{check.detail}</span>{check.command && <Command text={check.command} />}</span>
    {check.action && <button type="button" className={primary ? "button primary" : "button"}>{check.action}</button>}
  </li>;
}
