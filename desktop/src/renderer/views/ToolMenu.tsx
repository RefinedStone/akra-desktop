import { Fragment, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { matchZoom } from "../design/matchZoom";
import { typedFilter } from "../design/typedFilter";
import { isPanelId, type Panel, panelGroups, type PanelId, panelText } from "../extensions/panelDefinitions";
import { openSettings, togglePanel, useUiStore } from "../session/uiStore";

const storage = "akra.topbar.pins";
function savedPins(): PanelId[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(storage) ?? "[]");
    return Array.isArray(ids) ? [...new Set(ids.filter(isPanelId))] : [];
  } catch { return []; }
}

export function useToolPins() {
  const [pins, update] = useState(savedPins);
  // 다른 창이 고정한 것도 보인다. 옛 목록을 들고 있으면 여기서 고정할 때 그것을 지운다.
  useEffect(() => {
    const sync = (event: StorageEvent) => { if (event.key === storage) update(savedPins()); };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  return { pins, toggle(id: PanelId) {
    const next = pins.includes(id) ? pins.filter(pin => pin !== id) : [...pins, id];
    update(next);
    try { localStorage.setItem(storage, JSON.stringify(next)); } catch { /* 이 창에서만 고정 */ }
  } };
}

const MENU_WIDTH_PX = 300;
const EDGE_PX = 8;

/** 묶은 도구 목록이다. 위 막대의 "도구" 와 패널 머리의 "+N" 이 같이 쓴다. `top` 은 위 막대에만 있는 것이다: 고정과 확장 관리. */
export function ToolMenu({ tools, label, name, testId, className, top }: {
  tools: readonly Panel[]; label: ReactNode; name: string; testId: string; className?: string;
  top?: { pinned: ReturnType<typeof useToolPins>; visible(tool: Panel): boolean };
}) {
  const id = useId();
  const popup = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const [filter, search] = useState("");
  const panel = useUiStore(state => state.panel);
  const entries = typedFilter(tools, filter, tool => panelText(tool).toLowerCase().includes(filter.trim().toLowerCase()), panelText);
  function close() {
    popup.current?.hidePopover();
    opener.current?.focus();
  }
  return <>
    <button type="button" className={className} ref={opener} popoverTarget={id} aria-haspopup="dialog" title={name}
      data-testid={testId}>{label}</button>
    {createPortal(<div className="tool-menu" role="dialog" aria-label={name} ref={popup}
      id={id} popover="auto" onBeforeToggle={event => {
        // 누른 단추의 바로 아래에 연다. 창의 왼쪽 끝을 넘지 않는다.
        const zoom = matchZoom(event.currentTarget, opener.current!), from = opener.current!.getBoundingClientRect();
        const right = Math.min(window.innerWidth - from.right, window.innerWidth - MENU_WIDTH_PX * zoom - EDGE_PX);
        Object.assign(event.currentTarget.style, { top: `${(from.bottom + 6) / zoom}px`, right: `${Math.max(EDGE_PX, right) / zoom}px` });
      }} onToggle={event => {
        if (event.currentTarget.matches(":popover-open")) event.currentTarget.querySelector("input")?.focus();
        else search("");
      }}>
      <div className="palette-input"><Icon name="search" />
        <input value={filter} onChange={event => search(event.target.value)} placeholder={t("views.findTools")} aria-label={t("views.findTools")}
          onKeyDown={event => {
            if (!event.nativeEvent.isComposing && event.key === "Enter" && !event.repeat && entries.length) {
              event.preventDefault();
              popup.current?.querySelector<HTMLButtonElement>(".tool-launch")?.click();
            }
          }} />
      </div>
      {panelGroups.map(group => {
        const items = entries.filter(tool => group.ids.includes(tool.id));
        return items.length > 0 && <Fragment key={group.name}><h4>{group.name}</h4>{items.map(tool => {
        const saved = top?.pinned.pins.includes(tool.id);
        return <div className="tool-row" key={tool.id}>
          <button type="button" className="tool-launch" data-testid={!top || top.visible(tool) ? undefined : tool.testId}
            aria-pressed={panel === tool.id} onClick={() => { close(); togglePanel(tool.id); }}>
            <Icon name={tool.icon} />{tool.label}
          </button>
          {top && tool.id !== "review" && <button type="button" className="subtle-button" aria-pressed={saved}
            aria-label={tool.label + (saved ? ` ${t("common.unpin")}` : ` ${t("common.pin")}`)} onClick={() => top.pinned.toggle(tool.id)}>
            {saved ? t("common.unpin") : t("common.pin")}
          </button>}
        </div>;
        })}</Fragment>;
      })}
      {!entries.length && <p className="empty-row">{t("views.noTools")}</p>}
      {top && <button type="button" className="tool-launch manage-tools" data-testid="extensions-manage"
        onClick={() => { close(); openSettings("extensions"); }}>
        <Icon name="sliders" />{t("views.manageExtensions")}
      </button>}
    </div>, document.body)}
  </>;
}
