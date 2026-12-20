import { execFile } from "node:child_process";
import { promisify } from "node:util";

import type { GatewayLaunchContext } from "./gatewayEndpoint";

const runGateway = promisify(execFile);

export async function publishDelegatedChatEntry(launch: GatewayLaunchContext, from: string, to: string): Promise<void> {
  await runGateway(launch.executable, ["desktop-chat-home-rename", from, to], {
    cwd: launch.cwd,
    env: launch.env,
    windowsHide: true,
    timeout: 5_000,
    maxBuffer: 1_024,
  });
}
