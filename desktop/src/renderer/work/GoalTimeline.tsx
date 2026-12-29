import { locale, t } from "../../shared/i18n";
import { dayBefore } from "../conversation/turnTime";
import { eventLabels, type Goal } from "../session/goalControl";

/** 목표의 실행 기록이다. Gateway 가 보낸 순서를 그대로 유지한다. */
export function GoalTimeline({ events, now = Date.now() }: { events: Goal["events"]; now?: number }) {
  // 목표의 밀리초를 대화 시간의 초 단위로 바꾼다. 날짜 경계와 언어는 대화와 같은 규칙이다.
  const times = events.map(event => ({ startedAt: event.at / 1000, completedAt: null }));
  const today = new Date(now);
  return <ol className="goal-timeline" data-testid="goal-timeline">{events.map((event, i) => {
    const day = dayBefore(times, i, today);
    return <li key={i}>
      {day && <span className="goal-timeline-day" aria-label={t("work.timelineDay", { date: day })}>{day}</span>}
      <time dateTime={new Date(event.at).toISOString()}>{new Date(event.at).toLocaleTimeString(locale())}</time>
      <strong>{eventLabels[event.kind ?? "status"]}</strong><span>{event.message}</span>
    </li>;
  })}</ol>;
}
