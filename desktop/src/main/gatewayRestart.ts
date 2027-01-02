// 사용자가 누르면 Gateway 를 끄고 새로 띄운다. 일하는 중이거나 다른 프로그램이 붙은 Gateway 는 스스로 거절한다. 강제로 끄지 않는다.
import { execFile } from "node:child_process";

import type { GatewayRestart } from "../shared/bridge";
import { t } from "../shared/i18n";
import type { GatewayLaunchContext } from "./gatewayEndpoint";

const STOP_TIMEOUT_MS = 30_000;
/** 닫은 접속과 그 접속의 마지막 일을 Gateway 가 정리하는 데 잠깐 걸린다. 그동안의 거절은 다시 묻는다. */
const STOP_TRIES = 6;
const STOP_RETRY_MS = 500;

/** 종료 규약은 실행 파일이 안다. 끝났으면 true, 거절했으면 false 이다. 떠 있지 않으면 끝난 것과 같다. */
export function stopGateway({ executable, env, cwd }: Pick<GatewayLaunchContext, "executable" | "env" | "cwd">): Promise<boolean> {
  return new Promise((accept, reject) => {
    execFile(executable, ["--stop"], { encoding: "utf8", env, cwd, timeout: STOP_TIMEOUT_MS, windowsHide: true }, (error, stdout) => {
      const answer = stdout.trim();
      if (!error && (answer === "stopped" || answer === "busy")) accept(answer === "stopped");
      else reject(new Error(t("main.gatewayEndUnknown")));
    });
  });
}

/**
 * 이 앱의 접속을 모두 쉬게 한 뒤 끄고, 껐으면 새로 띄운다. 결과와 관계없이 다시 붙는다.
 * 띄우는 일을 창의 접속에 맡기지 않는다: 그 사이 본 창이 닫히면 dot 창의 접속은 Gateway 를 띄우지 못한다.
 */
export async function restartGateway(
  sessions: readonly { pause(): () => void }[],
  stop: () => Promise<boolean>,
  start: () => void,
  retryMs = STOP_RETRY_MS,
): Promise<GatewayRestart> {
  const resume = sessions.map(session => session.pause());
  try {
    for (let left = STOP_TRIES; left > 0; left -= 1) {
      if (await stop()) {
        start();
        return "restarted";
      }
      if (left > 1) await new Promise(done => setTimeout(done, retryMs));
    }
    return "busy";
  } finally {
    for (const again of resume) again();
  }
}
