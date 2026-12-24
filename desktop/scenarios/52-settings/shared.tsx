// plan 52 의 시안들이 같이 쓰는 것이다. 항목과 단추는 제품의 것이라 눌러 보면 실제로 바뀐다. 묶음과 짧은 설명만 새로 정한다.
import { isValidElement, type ReactNode, useState } from "react";

import { Icon, type IconName } from "../../src/renderer/design/icons";
import { matchesSetting } from "../../src/renderer/session/settingsView";
import type { SettingRow, SettingsListProps } from "../../src/renderer/views/SettingsDialog";
import "./settings.css";

export interface Group { id: string; name: string; icon: IconName; has(id: string): boolean }
const inList = (...ids: string[]) => (id: string) => ids.includes(id);
/** 지금의 아홉 묶음을 다섯으로 나눈다. */
export const GROUPS: readonly Group[] = [
  { id: "screen", name: "화면", icon: "sun", has: (id) => id === "theme" || id === "zoom" || id.startsWith("font-") },
  { id: "chat", name: "대화와 AI", icon: "message", has: inList("conversation-detail", "agent-ui", "auto-title", "next-prompt", "auxiliary-usage") },
  { id: "connect", name: "연결", icon: "globe", has: (id) => id === "delegated-chat" || id.startsWith("remote-write-") },
  { id: "notify", name: "알림과 전원", icon: "clock", has: inList("notify-mode", "notify-sound", "keep-awake") },
  { id: "extensions", name: "확장", icon: "grid", has: (id) => id.startsWith("akra.") },
];

/** 늘 보이는 한 문장이다. 비용과 권한의 경고는 여기에 남긴다. 없으면 지금 설명이 이미 짧다. */
const SHORT: Record<string, string> = {
  zoom: "영역마다 배율이 따로 있습니다.",
  "conversation-detail": "자세히는 도구 호출과 결과를 펼쳐 둡니다.",
  "agent-ui": "AI 가 이 앱의 허용한 칸을 채우고 화면을 엽니다.",
  "auto-title": "대화 제목을 AI 가 제안합니다. 사용량이나 API 비용이 들 수 있습니다.",
  "next-prompt": "다음에 쓸 말을 제안합니다. 사용량이나 API 비용이 들 수 있습니다.",
  "auxiliary-usage": "제목과 다음 입력이 쓴 토큰과 시간입니다.",
  "delegated-chat": "고른 지시를 이 PC 의 ChatGPT 계정으로 보냅니다.",
  "remote-write-chatgpt-poc": "대화와 목표를 보냅니다. 도구는 Akra 의 승인과 sandbox 없이 실행됩니다.",
  "remote-write-claude": "claude CLI 로 대화합니다. 그 계정의 사용량을 쓰고, 파일은 묻지 않고 고칩니다.",
  "akra.tech-blog": "이 저장소의 작업으로 기술 블로그 글을 만듭니다. 모델 사용량을 씁니다.",
  "akra.storage-analysis": "이 PC 의 저장 공간을 봅니다. 같은 사용자의 다른 창에도 적용됩니다.",
};
/** 설명을 모두 접는 시안 B 에서도 남기는 경고이다. */
const WARNING: Record<string, string> = {
  "auto-title": "비용이 들 수 있습니다", "next-prompt": "비용이 들 수 있습니다", "akra.tech-blog": "모델 사용량을 씁니다",
  "remote-write-chatgpt-poc": "승인과 sandbox 없이 도구를 실행합니다", "remote-write-claude": "묻지 않고 파일을 고칩니다",
};
const NAMES: Record<string, string> = {
  "remote-write-chatgpt-poc": "ChatGPT 대화와 목표", "remote-write-claude": "Claude Code 대화", "delegated-chat": "ChatGPT 위임",
};

/** 자리의 기존 화면에서 항목을 읽는다. */
export function entriesOf(children: ReactNode): readonly SettingRow[] {
  return isValidElement<SettingsListProps>(children) ? children.props.entries : [];
}
export const inGroup = (rows: readonly SettingRow[], group: Group) => rows.filter((row) => group.has(row.id));

/** 단계마다 처음에 볼 묶음과 찾는 글이다. */
export const startAt = (stage: string) => ({ group: stage === "connect" || stage === "extensions" ? stage : "screen", query: stage === "search" ? "알림" : "" });
/** 새 이름과 묶음으로도 찾는다. */
export const found = (rows: readonly SettingRow[], query: string) =>
  rows.filter((row) => matchesSetting({ ...row, label: `${row.label} ${NAMES[row.id] ?? ""} ${GROUPS.find((group) => group.has(row.id))?.name ?? ""}` }, query));

export function SearchField({ query, onChange }: { query: string; onChange(query: string): void }) {
  return <div className="palette-input"><Icon name="search" />
    <input aria-label="설정 찾기" placeholder="설정 찾기" value={query} onChange={(event) => onChange(event.target.value)} data-testid="c52-search" />
  </div>;
}

/** `dense` 이면 설명을 모두 접고 경고만 남긴다. */
export function SettingItem({ row, dense = false }: { row: SettingRow; dense?: boolean }) {
  const [open, setOpen] = useState(false);
  const short = SHORT[row.id];
  const line = dense ? WARNING[row.id] : short ?? row.hint;
  const more = dense || short !== undefined;
  const name = NAMES[row.id] ?? row.label;
  return <div className="settings-row" data-testid={`c52-row-${row.id}`}>
    <div className="settings-text">
      <span>{name}{more && dense && <button type="button" className="c52-info" aria-expanded={open} aria-label={`${name} 설명`} title="설명" onClick={() => setOpen(!open)}>?</button>}</span>
      {line && <span className={dense ? "c52-warning" : "muted"}>{line}{more && !dense && <> <button type="button" className="c52-more" aria-expanded={open} aria-label={`${name} ${open ? "접기" : "자세히"}`} onClick={() => setOpen(!open)}>{open ? "접기" : "자세히"}</button></>}</span>}
      {open && <span className="muted c52-full">{row.hint}</span>}
    </div>
    {row.control}
  </div>;
}

/** 찾은 항목을 묶음의 이름과 함께 보인다. 묶음을 고르지 않아도 모든 묶음에서 찾는다. */
export function Results({ rows, dense }: { rows: readonly SettingRow[]; dense?: boolean }) {
  if (!rows.length) return <p className="empty-row">찾는 설정이 없습니다</p>;
  return <>{GROUPS.map((group) => {
    const mine = inGroup(rows, group);
    return mine.length > 0 && <section key={group.id} data-group={group.id}><h3>{group.name}</h3>{mine.map((row) => <SettingItem key={row.id} row={row} dense={dense} />)}</section>;
  })}</>;
}
