import { afterEach, expect, it, vi } from "vitest";

afterEach(() => vi.unstubAllGlobals());

it("requests the existing new-window menu once for each command", async () => {
  const newWindow = vi.fn();
  vi.stubGlobal("window", {
    akra: { newWindow },
    localStorage: { getItem: () => null, setItem: () => undefined },
    matchMedia: () => ({ matches: false }),
  });
  const { commandHandlers } = await import("./CommandViews");
  const run = commandHandlers()["new-window"];
  expect(run).toBeTypeOf("function");
  expect(newWindow).not.toHaveBeenCalled();
  run!();
  expect(newWindow).toHaveBeenCalledExactlyOnceWith();
  run!();
  expect(newWindow).toHaveBeenCalledTimes(2);
});
