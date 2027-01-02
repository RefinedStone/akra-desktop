// 값 하나를 고르는 작은 메뉴이다. 실제 앱과 UX 블루프린트가 함께 쓴다.
import { type KeyboardEvent, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "./icons";
import { typedFilter } from "./typedFilter";

/** 항목이 이보다 많으면 찾는 칸을 보인다. */
const SEARCH_ABOVE = 8;

/** `label` 은 값을 그리는 방법이다. 없으면 값을 그대로 쓴다. `search` 는 찾는 칸의 이름이고, `last` 는 찾아도 맨 아래에 남는 항목이다. */
export function Picker({ icon, value, options, onChange, label = (option) => option, search, last }: {
  icon?: React.ReactNode; value: string; options: readonly string[]; onChange(value: string): void; label?(option: string): React.ReactNode; search?: string; last?: string;
}) {
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const opener = useRef<HTMLButtonElement>(null);
  const words = filter.trim().toLowerCase();
  const shown = typedFilter(options, filter, (option) => option.toLowerCase().includes(words), (option) => option);
  const choose = (option: string) => {
    onChange(option);
    setOpen(false);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (!open || event.nativeEvent.isComposing) return;
    if (event.key === "Escape") {
      event.stopPropagation();
      setOpen(false);
      opener.current?.focus();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const stops = [...event.currentTarget.querySelectorAll<HTMLElement>(".menu :is(input, button)")];
      stops[stops.indexOf(document.activeElement as HTMLElement) + (event.key === "ArrowDown" ? 1 : -1)]?.focus();
    }
  };
  return (
    <span className="picker" onKeyDown={onKeyDown}>
      <button type="button" className="chip-button" ref={opener} title={value} onClick={() => { setFilter(""); setOpen(!open); }} aria-expanded={open}>
        {icon}
        {label(value)}
        <Icon name="chevronDown" size={11} />
      </button>
      {open && (
        <>
          <div className="backdrop" onClick={() => setOpen(false)} />
          <div className="menu">
            {search && options.length > SEARCH_ABOVE && <div className="palette-input">
              <Icon name="search" />
              <input autoFocus value={filter} placeholder={search} aria-label={search} onChange={(event) => setFilter(event.target.value)} onKeyDown={(event) => {
                if (event.key === "Enter" && !event.nativeEvent.isComposing && words && shown[0]) {
                  event.preventDefault();
                  choose(shown[0]);
                }
              }} />
            </div>}
            <ul role="listbox" aria-label={search}>{shown.map((option) => (
              <li key={option}>
                <button type="button" role="option" title={option} aria-selected={option === value} onClick={() => choose(option)}>
                  <span className="menu-check">{option === value && <Icon name="check" size={12} />}</span>
                  {label(option)}
                </button>
              </li>
            ))}</ul>
            {shown.length === 0 && words && <p className="empty-row">{t("common.nothingFound")}</p>}
            {last && <button type="button" onClick={() => choose(last)}><span className="menu-check" />{label(last)}</button>}
          </div>
        </>
      )}
    </span>
  );
}
