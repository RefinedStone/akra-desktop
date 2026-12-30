// Only the scenario build imports this fake. Production does not read fixtures or call a Gateway.
import raw from "../../../tests/fixtures/akra_work_contract_v1.json?raw";
import type { AnswerParams, ReadResult, SayParams, WorkView } from "../../src/shared/akraWork";
import { AKRA_WORK_METHODS } from "../../src/shared/akraWork";
import type { AkraSurfaceSource } from "../../src/renderer/akra/akraSurface";

const samples = (JSON.parse(raw) as { methods: { read: { results: Record<string, ReadResult> } } }).methods.read.results;
export function createFixtureGateway(initial: string) {
  let snapshot = samples[initial] ?? samples.feature!;
  const listeners = new Set<() => void>();
  const calls: { method: string; params: unknown }[] = [];
  const rooms: NonNullable<WorkView["dotRoom"]>[] = [];
  let release: (() => void) | null = null;
  let held: Promise<void> | null = null;
  let fail = false;
  const publish = (next: ReadResult) => { snapshot = next; listeners.forEach((listener) => listener()); };
  const source: AkraSurfaceSource = {
    getSnapshot: () => snapshot,
    subscribe: (listener) => { listeners.add(listener); return () => { listeners.delete(listener); }; },
    say: async (params: SayParams) => {
      calls.push({ method: AKRA_WORK_METHODS.say, params });
      await held;
      if (fail) throw new Error("fixture");
      publish({ ...snapshot, said: [...snapshot.said, {
        number: Math.max(0, ...snapshot.said.map((line) => line.number)) + 1, who: "me", text: params.text,
        at: 1, workId: snapshot.said.at(-1)?.workId ?? null, workspace: params.workspace, answers: [],
      }] });
    },
    answer: async (params: AnswerParams) => {
      calls.push({ method: AKRA_WORK_METHODS.answer, params });
      await held;
      if (fail) throw new Error("fixture");
      publish({ ...snapshot, works: snapshot.works.map((view) => view.work.id === params.workId ? {
        ...view, work: { ...view.work, questions: view.work.questions.filter((question) => question.id !== params.questionId) },
      } : view) });
    },
    stop: async (params) => {
      calls.push({ method: AKRA_WORK_METHODS.stop, params });
      await held;
      if (fail) throw new Error("fixture");
      publish({ ...snapshot, works: snapshot.works.map(view => view.work.id === params.workId ? {
        ...view, notStarted: false, work: { ...view.work, stage: "stopped", questions: [] },
      } : view) });
    },
    listen: async () => {},
    openRoom: async (room) => { rooms.push(room); },
  };
  return {
    source, calls, rooms,
    zoom: async (factor: number) => { (await import("../../src/renderer/session/uiStore")).useUiStore.setState({ zooms: { home: factor } }); },
    sample: (name: string) => { publish(samples[name]!); },
    publish,
    hold: () => { held = new Promise<void>((resolve) => { release = resolve; }); },
    release: () => { release?.(); held = null; release = null; },
    fail: (value: boolean) => { fail = value; },
  };
}

declare global { interface Window { __akraSheetFixture?: ReturnType<typeof createFixtureGateway> } }
