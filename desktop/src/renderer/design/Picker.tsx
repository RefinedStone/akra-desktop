// 값 하나를 고르는 작은 메뉴이다. 실제 앱과 UX 블루프린트가 함께 쓴다.
import { useRef, useState } from "react";

import { Icon } from "./icons";

/** `label` 은 값을 그리는 방법이다. 없으면 값을 그대로 쓴다. */
export function Picker({ icon, value, options, onChange, label = (option) => option }: { icon?: React.ReactNode; value: string; options: readonly string[]; onChange(value: string): void; label?(option: string): React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  return (
    <span className="picker" onKeyDown={(event) => {
      if (event.key !== "Escape" || !open) return;
      event.stopPropagation();
      setOpen(false);
      opener.current?.focus();
    }}>
      <button type="button" className="chip-button" ref={opener} title={value} onClick={() => setOpen(!open)} aria-expanded={open}>
        {icon}
        {label(value)}
        <Icon name="chevronDown" size={11} />
      </button>
      {open && (
        <>
          <div className="backdrop" onClick={() => setOpen(false)} />
          <ul className="menu" role="listbox">
            {options.map((option) => (
              <li key={option}>
                <button
                  type="button"
                  role="option"
                  title={option}
                  aria-selected={option === value}
                  onClick={() => {
                    onChange(option);
                    setOpen(false);
                  }}
                >
                  <span className="menu-check">{option === value && <Icon name="check" size={12} />}</span>
                  {label(option)}
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </span>
  );
}
