import { expect, it } from "vitest";
import { parallelNotice, parallelTrouble } from "./parallelNotice";

it("says the reason in the person's words and keeps the kernel's text", () => {
  const outside = parallelNotice("git repo: blocked / cause: parallel mode only runs inside a git repository / next action: open a git-backed workspace before enabling parallel mode");
  expect(outside).toEqual({ text: "병렬 실행은 Git 저장소에서만 할 수 있습니다.", outsideRepository: true });

  const noRemote = "akra branch: blocked / cause: integration branch could not be checked through the isolated delivery target: git remote get-url --push origin failed in C:/repo: error: No such remote 'origin' / next action: repair the frozen GitHub delivery target";
  expect(parallelNotice(noRemote)).toEqual({ text: expect.stringContaining("원격이 없습니다"), detail: noRemote });
  expect(parallelNotice("akra branch: blocked / cause: required remote integration branch `origin/akra` is unavailable / next action: create it").text).toContain("origin/akra");
  expect(parallelNotice("gh auth: degraded / cause: not authenticated: exit 1\nsecond line / next action: verify").text).toContain("gh auth login");
});

it("shows a text that it does not know as it is", () => {
  for (const text of ["pool: blocked / cause: slot-1 is dirty", "주의", "new thing: blocked / cause: x / next action: y"]) expect(parallelNotice(text)).toEqual({ text });
});

it("hides the kernel's status while it works and keeps the reason when it is stuck", () => {
  for (const status of [undefined, "parallel mode: on / readiness: ready / control tower ready", "parallel mode: loading 2/3 / readiness complete; reconciling pool"]) expect(parallelTrouble(status)).toBeNull();
  for (const status of ["parallel mode: blocked / readiness: ready / pool reset failed: x", "parallel mode: dispatch withheld / x", "parallel readiness refresh failed / x"]) expect(parallelTrouble(status)).toBe(status);
});
