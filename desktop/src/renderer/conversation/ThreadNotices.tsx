import { useState } from "react";

import { t } from "../../shared/i18n";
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
        <button type="button" className="icon-button" title={t("conversation.noticeCloseHint")} aria-label={t("conversation.noticeClose")} onClick={() => dismissNotices(notices)}>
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
