import { useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../design/icons";
import { isPanelId, type PanelId, type panels } from "../extensions/panelDefinitions";
import { togglePanel, useUiStore } from "../session/uiStore";

const storage = "akra.topbar.pins";
function savedPins(): PanelId[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(storage) ?? "[]");
    return Array.isArray(ids) ? [...new Set(ids.filter(isPanelId))] : [];
  } catch { return []; }
}

export function useToolPins() {
  const [pins, update] = useState(savedPins);
  return { pins, toggle(id: PanelId) {
    const next = pins.includes(id) ? pins.filter(pin => pin !== id) : [...pins, id];
    update(next);
    try { localStorage.setItem(storage, JSON.stringify(next)); } catch { /* 이 창에서만 고정 */ }
  } };
}

type Tool = typeof panels[number];
export function ToolMenu({ tools, pinned, visible }: {
  tools: Tool[]; pinned: ReturnType<typeof useToolPins>; visible(tool: Tool): boolean;
}) {
  const id = useId();
  const popup = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const [filter, search] = useState("");
  const panel = useUiStore(state => state.panel);
  const entries = tools.filter(tool => tool.label.toLowerCase().includes(filter.trim().toLowerCase()));
  function close() {
    popup.current?.hidePopover();
    opener.current?.focus();
  }
  return <>
    <button type="button" className="chip-button" ref={opener} popoverTarget={id} aria-haspopup="dialog"
      data-testid="tools-more"><Icon name="grid" size={14} />더보기</button>
    {createPortal(<div className="tool-menu" role="dialog" aria-label="도구 더보기" ref={popup}
      id={id} popover="auto" onToggle={event => {
        if (event.currentTarget.matches(":popover-open")) event.currentTarget.querySelector("input")?.focus();
        else search("");
      }}>
      <div className="palette-input"><Icon name="search" />
        <input value={filter} onChange={event => search(event.target.value)} placeholder="도구 검색" aria-label="도구 검색"
          onKeyDown={event => {
            if (!event.nativeEvent.isComposing && event.key === "Enter" && !event.repeat && entries.length) {
              event.preventDefault();
              popup.current?.querySelector<HTMLButtonElement>(".tool-launch")?.click();
            }
          }} />
      </div>
      {entries.map(tool => {
        const fixed = tool.id === "review" || tool.id === "tunnel";
        const saved = pinned.pins.includes(tool.id);
        return <div className="tool-row" key={tool.id}>
          <button type="button" className="tool-launch" data-testid={visible(tool) ? undefined : tool.testId}
            aria-pressed={panel === tool.id} onClick={() => { close(); togglePanel(tool.id); }}>
            <Icon name={tool.icon} />{tool.label}
          </button>
          {!fixed && <button type="button" className="subtle-button" aria-pressed={saved}
            aria-label={tool.label + (saved ? " 고정 해제" : " 고정")} onClick={() => pinned.toggle(tool.id)}>
            {saved ? "고정 해제" : "고정"}
          </button>}
        </div>;
      })}
      {!entries.length && <p className="empty-row">일치하는 도구가 없습니다.</p>}
      <button type="button" className="tool-launch manage-tools" data-testid="extensions-manage"
        onClick={() => { close(); useUiStore.setState({ overlay: "settings" }); }}>
        <Icon name="sliders" />확장 관리
      </button>
    </div>, document.body)}
  </>;
}
