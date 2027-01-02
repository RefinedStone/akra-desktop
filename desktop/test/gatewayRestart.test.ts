import { describe, expect, it } from "vitest";

import { restartGateway, stopGateway } from "../src/main/gatewayRestart";

describe("Gateway restart", () => {
  const log: string[] = [];
  const session = { pause: () => { log.push("pause"); return () => log.push("resume"); } };
  const start = () => log.push("start");
  const answers = (...given: (boolean | Error)[]) => async () => {
    log.push("stop");
    const next = given.shift()!;
    if (next instanceof Error) throw next;
    return next;
  };

  it("asks again while the Gateway still sees the closed clients, and starts the new one itself", async () => {
    // 창이 없어도 새로 띄운다: 끄는 동안 본 창이 닫힐 수 있다.
    expect(await restartGateway([], answers(true), start, 0)).toBe("restarted");
    expect(log.splice(0)).toEqual(["stop", "start"]);
    expect(await restartGateway([session, session], answers(false, true), start, 0)).toBe("restarted");
    expect(log.splice(0)).toEqual(["pause", "pause", "stop", "stop", "start", "resume", "resume"]);
  });

  it("attaches to the same Gateway when it refuses or gives no answer", async () => {
    expect(await restartGateway([session], async () => false, start, 0)).toBe("busy");
    expect(log.splice(0)).toEqual(["pause", "resume"]);
    await expect(restartGateway([session], answers(new Error("lost")), start, 0)).rejects.toThrow("lost");
    expect(log.splice(0)).toEqual(["pause", "stop", "resume"]);
    // `--stop` 을 모르는 실행 파일이다.
    await expect(stopGateway({ executable: process.execPath, env: process.env, cwd: process.cwd() })).rejects.toThrow("확인하지 못했습니다");
  });
});
