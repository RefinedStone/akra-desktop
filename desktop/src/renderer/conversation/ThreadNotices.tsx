import { useState } from "react";

import { Icon } from "../design/icons";
import { dismissNotices, noticeSummary, shownNotices, useThreadNotices } from "../session/threadNotices";

/** 입력창 위의 한 줄이다. 도구가 없거나 설정이 무시된 까닭을 턴을 보내기 전에 알린다. */
export function ThreadNotices({ threadId }: { threadId: string | null }) {
  const all = useThreadNotices((state) => (threadId ? state.byThread[threadId] : undefined));
  const dismissed = useThreadNotices((state) => state.dismissed);
  const [open, setOpen] = useState(false);
  const notices = shownNotices(all ?? [], dismissed);
  if (notices.length === 0) return null;
  return (
    <div className="plan-strip thread-notices" data-testid="thread-notices">
      <div className="thread-notices-head">
        <button type="button" className="plan-strip-line" onClick={() => setOpen(!open)} aria-expanded={open}>
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
          <Icon name="alert" size={13} />
          <span className="plan-active" role="status">{noticeSummary(notices)}</span>
        </button>
        <button type="button" className="icon-button" title="닫기 · 까닭이 같은 알림은 다시 보이지 않습니다" aria-label="알림 닫기" onClick={() => dismissNotices(notices)}>
          <Icon name="close" size={12} />
        </button>
      </div>
      {open && (
        <ul>
          {notices.map(({ key, text, detail }) => (
            <li key={key}>
              <p>{text}</p>
              {detail && <code>{detail}</code>}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
