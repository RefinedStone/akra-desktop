import type { Entry } from "..";
import type { rpc as ko } from "../ko/rpc";

export const rpc = {
  "rpc.offline": "Not connected to the Gateway.",
  "rpc.noAnswer": "The connection to the Gateway closed before the answer came.",
  "rpc.lateAnswer": "The Gateway did not answer in time.",
} satisfies Record<keyof typeof ko, Entry>;
