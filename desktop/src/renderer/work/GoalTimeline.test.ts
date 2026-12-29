import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { locale, setLanguage } from "../../shared/i18n";
import type { Goal } from "../session/goalControl";
import { GoalTimeline } from "./GoalTimeline";

const at = (year: number, month: number, day: number, hour = 12, minute = 0) => new Date(year, month - 1, day, hour, minute).getTime();
const now = at(2026, 12, 29, 12);
const event = (at: number, message: string): Goal["events"][number] => ({ at, message, kind: "status" });
const draw = (events: Goal["events"], time = now) => renderToStaticMarkup(createElement(GoalTimeline, { events, now: time }));
const days = (html: string) => [...html.matchAll(/class="goal-timeline-day"[^>]*>([^<]+)<\/span>/g)].map(match => match[1]);
afterEach(() => { setLanguage("ko"); vi.useRealTimers(); });

it("이틀에 걸친 기록은 로컬 날짜가 바뀔 때만 날짜를 보이고 순서와 시각을 유지한다", () => {
  const events = [event(at(2026, 12, 28, 23, 59), "first"), event(at(2026, 12, 29, 0, 1), "second"), event(at(2026, 12, 29, 9, 1), "third")];
  const html = draw(events);
  expect(days(html)).toEqual(["12월 28일 월요일", "12월 29일 화요일"]);
  expect([...html.matchAll(/<li>(.*?)<\/li>/g)].map(match => match[1]?.match(/<span>([^<]+)<\/span>$/)?.[1])).toEqual(["first", "second", "third"]);
  for (const item of events) {
    expect(html).toContain('<time dateTime="' + new Date(item.at).toISOString() + '">' + new Date(item.at).toLocaleTimeString(locale()) + '</time>');
  }
});

it("오늘의 첫 기록과 같은 날의 기록은 날짜를 반복하지 않는다", () => {
  expect(days(draw([event(at(2026, 12, 29, 0, 1), "one"), event(at(2026, 12, 29, 23, 59), "two")]))).toEqual([]);
  expect(draw([])).toBe('<ol class="goal-timeline" data-testid="goal-timeline"></ol>');
});

it("영어와 연도 경계를 대화 날짜와 같은 방식으로 표시한다", () => {
  setLanguage("en");
  const html = draw([event(at(2025, 12, 31, 23, 59), "last year"), event(at(2026, 1, 1, 0, 1), "this year")], at(2026, 1, 1, 12));
  expect(days(html)).toEqual(["Wednesday, December 31, 2025", "Thursday, January 1"]);
  expect(html).toContain('aria-label="Records for Wednesday, December 31, 2025"');
});

it("월 경계를 표시하고 늦게 도착한 기록도 정렬하지 않는다", () => {
  const html = draw([event(at(2026, 11, 30, 23, 59), "first"), event(at(2026, 12, 1, 0, 1), "second"), event(at(2026, 11, 30, 23, 58), "late")]);
  expect(days(html)).toEqual(["11월 30일 월요일", "12월 1일 화요일", "11월 30일 월요일"]);
});

it("다시 표시한 기록의 오늘 기준은 오래된 목록 확인 시각이 아니라 현재 시각이다", () => {
  vi.useFakeTimers();
  const events = [event(at(2026, 12, 29, 23, 59), "before midnight")];
  vi.setSystemTime(at(2026, 12, 29, 23, 59));
  expect(days(renderToStaticMarkup(createElement(GoalTimeline, { events })))).toEqual([]);
  vi.setSystemTime(at(2026, 12, 30, 0, 1));
  expect(days(renderToStaticMarkup(createElement(GoalTimeline, { events })))).toEqual(["12월 29일 화요일"]);
});
