import type { JsonRpcClient } from "../rpc/jsonRpcClient";
import { KERNEL_COMMAND_EFFECT, KERNEL_METHOD, type CommandRequest, type CommandResponse, type KernelCommand } from "./protocol";

/**
 * Each call is a new action unless the caller passes a fixed `idempotencyKey` for one user decision.
 * Transport reset rejects it; it is not automatically replayed.
 */
export function sendKernelCommand(client: JsonRpcClient, command: KernelCommand, idempotencyKey?: string): Promise<CommandResponse> {
  const request: CommandRequest = KERNEL_COMMAND_EFFECT[command.type] === "read"
    ? { command }
    : { command, idempotency_key: idempotencyKey ?? crypto.randomUUID() };
  return client.request<CommandResponse>(KERNEL_METHOD.command, request);
}
