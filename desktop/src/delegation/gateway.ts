import { createHash } from "node:crypto";
import { isAbsolute } from "node:path";

import type { ChatBoundStopScope } from "akra-tunnel-core/chat";

import { GatewayConnection, type GatewayConnectionOptions } from "../main/gatewayConnection";
import { CHAT_CONVERSATION, MAX_CHAT_RESUMES } from "../shared/delegatedChat";
import { type ChatImage, decodeChatImages, MAX_CHAT_IMAGES, MAX_CHAT_IMAGES_TOTAL_BYTES } from "./chatImages";
import type { ChatDispatch, ChatDispatchOptions, ChatMethod, ChatReport } from "./messages";

const PREFIX = "akra/delegationDriver/";
// A text request and its JSON fit in 1.6 M characters; images add their base64 and a small envelope each.
const MAX_MESSAGE_CHARS = 1_600_000 + Math.ceil(MAX_CHAT_IMAGES_TOTAL_BYTES / 3) * 4 + MAX_CHAT_IMAGES * 64;
type Callback = { jobId: string; token: string; workspace: string };
const WEB_HOST_PROTOCOL_VERSION = 1;

export function connectDelegatedChat(
  options: Pick<GatewayConnectionOptions, "endpoint" | "startDaemon"> & {
    requireRegistration?: boolean;
    localControl?: boolean;
    /** This Web Host profile. With it, the Gateway may bind a send to one turn and stop that turn only (#3787). */
    stopHostId?: string;
  },
  dispatch: ChatDispatch,
) {
  const requireRegistration = options.requireRegistration || options.localControl;
  const registrationBase = { protocolVersion: WEB_HOST_PROTOCOL_VERSION, role: "webHost" };
  const registrationParams = options.localControl ? [
    ...(options.stopHostId ? [{
      ...registrationBase, accountBoundSubmit: true, nativeWebApproval: true, boundStopHostId: options.stopHostId,
    }] : []),
    { ...registrationBase, accountBoundSubmit: true, nativeWebApproval: true },
    { ...registrationBase, accountBoundSubmit: true },
    registrationBase,
  ] : [{}];
  let epoch = 0;
  let closed = false;
  let callbackSequence = 0;
  let registration: AbortController | undefined;
  let registrationAttempt = 0;
  let callbackQueue = Promise.resolve();
  let attachedWorkspace: string | undefined;
  const callbacks = new Map<string, {
    capability: Callback; checkpoint: boolean; result: boolean; delivery?: Promise<void>;
  }>();
  const pending = new Map<string, (value: unknown) => void>();
  const connection = new GatewayConnection({
    ...options,
    ...(options.localControl && { host: "akra-control" }),
    onState: (state) => {
      epoch++;
      registration?.abort();
      registration = undefined;
      registrationAttempt = 0;
      attachedWorkspace = undefined;
      if (requireRegistration) callbacks.clear();
      for (const finish of pending.values()) finish(undefined);
      if (state.phase === "connected") {
        connection.send(JSON.stringify({
          jsonrpc: "2.0", id: `delegated-chat-register-${epoch}`,
          method: PREFIX + "register", params: registrationParams[registrationAttempt],
        }));
      }
    },
    onMessage: (text) => {
      if (closed || text.length > MAX_MESSAGE_CHARS) return;
      let value;
      try {
        value = JSON.parse(text);
      } catch { return; }
      if (value?.jsonrpc === "2.0" && typeof value.id === "string" && value.method === undefined
        && (Object.hasOwn(value, "result") || Object.hasOwn(value, "error"))) {
        if (value.id === "delegated-chat-register-" + epoch) {
          if (registrationAttempt + 1 < registrationParams.length && !registration
            && value.error?.code === -32602
            && value.error?.message === "unsupported Web Host registration role or protocol version") {
            registrationAttempt++;
            connection.send(JSON.stringify({
              jsonrpc: "2.0", id: value.id, method: PREFIX + "register",
              params: registrationParams[registrationAttempt],
            }));
            return;
          }
          const compatible = !options.localControl
            || (value.result?.protocolVersion === WEB_HOST_PROTOCOL_VERSION && typeof value.result.generation === "string");
          if (!registration && compatible && Object.hasOwn(value, "result") && !Object.hasOwn(value, "error")) {
            registration = new AbortController();
          }
        } else {
          pending.get(value.id)?.(value.result);
        }
        return;
      }
      const request = decodeRequest(value, options.stopHostId);
      if (!request) return;
      const received = epoch;
      const reply = (body: { result: unknown } | { error: { code: number; message: string } }) => {
        if (!closed && epoch === received) {
          connection.send(JSON.stringify({ jsonrpc: "2.0", id: request.id, ...body }));
        }
      };
      if (!request.command) {
        reply({ error: { code: -32602, message: "Invalid chat driver request" } });
        return;
      }
      if (requireRegistration && !registration) {
        reply({ error: { code: -32000, message: "Chat driver registration is unavailable" } });
        return;
      }
      const { method, jobId, instruction, options: commandOptions, callback } = request.command;
      if (callback && !callbacks.has(jobId)) {
        if (callbacks.size >= 128) callbacks.delete(callbacks.keys().next().value!);
        callbacks.set(jobId, { capability: callback, checkpoint: false, result: false });
      }
      const onReport = (reportValue: ChatReport) => {
        if (!closed && epoch === received) report(jobId, reportValue);
      };
      void dispatch(method, jobId, instruction, commandOptions, onReport).then(
        async (result) => {
          if (method === "stop") callbacks.delete(jobId);
          // Give the callback the first chance to commit the result. The reverse
          // read response remains the fallback if the callback is unavailable.
          const delivery = method === "readResult" ? callbacks.get(jobId)?.delivery : undefined;
          if (delivery) {
            let timeout: ReturnType<typeof setTimeout> | undefined;
            await Promise.race([delivery, new Promise<void>((resolve) => { timeout = setTimeout(resolve, 1_500); })]);
            clearTimeout(timeout);
          }
          reply({ result });
        },
        () => reply({ error: { code: -32000, message: "Chat driver operation failed" } }),
      );
    },
  });

  function request(method: string, params: object): Promise<unknown> {
    return new Promise((resolve) => {
      const id = `delegated-chat-callback-${++callbackSequence}`;
      const finish = (value: unknown) => {
        pending.delete(id);
        clearTimeout(timer);
        resolve(value);
      };
      const timer = setTimeout(() => finish(undefined), 3_000);
      pending.set(id, finish);
      if (!connection.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }))) finish(undefined);
    });
  }

  function report(jobId: string, value: ChatReport): void {
    const entry = callbacks.get(jobId);
    if (closed || !entry || entry[value.type]) return;
    entry[value.type] = true;
    const { capability } = entry;
    const received = epoch;
    const delivery = callbackQueue.then(async () => {
      if (closed || received !== epoch || callbacks.get(jobId) !== entry) return;
      if (attachedWorkspace !== capability.workspace) {
        const response = await request("akra/kernel/attach", {
          workspace: capability.workspace, client_name: "akra-desktop-delegation-driver",
        });
        if (closed || received !== epoch || !response || typeof response !== "object"
          || !("kernel" in response) || typeof response.kernel !== "string") return;
        attachedWorkspace = capability.workspace;
      }
      if (callbacks.get(jobId) !== entry) return;
      const fields = { id: capability.jobId, token: capability.token };
      const command = value.type === "checkpoint"
        ? { type: "checkpoint_delegation", ...fields, message: value.message }
        : { type: "report_delegation_result", ...fields, result: value.result };
      await request("akra/kernel/command", { command });
    }).catch(() => undefined).finally(() => {
      if (callbacks.get(jobId) !== entry) return;
      if (value.type === "result") callbacks.delete(jobId);
    });
    callbackQueue = delivery;
    if (value.type === "result") entry.delivery = delivery;
  }
  const close = connection.close.bind(connection);
  connection.close = () => {
    if (closed) return;
    closed = true;
    registration?.abort();
    registration = undefined;
    callbacks.clear();
    for (const finish of pending.values()) finish(undefined);
    connection.send(JSON.stringify({ jsonrpc: "2.0", id: `delegated-chat-unregister-${epoch}`, method: PREFIX + "unregister", params: {} }));
    close();
  };
  connection.start();
  return Object.assign(connection, {
    report,
    isRegistered: () => !closed && !!registration,
    registrationSignal: () => registration?.signal,
  });
}

const PLAIN_ID = /^[a-zA-Z0-9_-]{1,256}$/;

/** The scope must name this host, this job, and the account of the same request. */
function decodeStopScope(value: any, jobId: unknown, accountId: unknown, hostId: string | undefined): ChatBoundStopScope | undefined {
  if (!hostId || typeof accountId !== "string" || !accountId.trim() || accountId.length > 256
    || value?.version !== 1 || value.webHostId !== hostId || value.turnId !== jobId
    || typeof value.turnId !== "string" || !PLAIN_ID.test(value.turnId)
    || typeof value.threadId !== "string" || !PLAIN_ID.test(value.threadId)
    || value.accountFingerprint !== createHash("sha256").update(accountId).digest("hex")) return undefined;
  const { threadId, turnId, accountFingerprint } = value;
  return { version: 1, webHostId: hostId, accountFingerprint, threadId, turnId };
}

function decodeRequest(
  request: { jsonrpc?: unknown; id?: unknown; method?: unknown; params?: any } | null, stopHostId?: string,
): { id: string; command?: {
  method: ChatMethod;
  jobId: string;
  instruction?: string;
  options?: ChatDispatchOptions;
  callback?: Callback;
} } | undefined {
    if (request?.jsonrpc !== "2.0" || typeof request.id !== "string" || typeof request.method !== "string" ||
      !request.method.startsWith(PREFIX)) return undefined;
    const method = request.method.slice(PREFIX.length);
    const params = request.params;
    // Never strip scope from an approval or an observation (which can start a queued send).
    // A send takes it only as `boundStopScope`, checked below.
    if ((method === "submit" || method === "resolveApproval" || method === "observe") && params &&
      ((method !== "submit" && Object.hasOwn(params, "boundStopScope")) || Object.hasOwn(params, "scope"))) {
      return { id: request.id };
    }
    if (method === "stopBound") {
      const { jobId, expectedAccountId, scope, expiresAtMs } = params ?? {};
      const boundStopScope = decodeStopScope(scope, jobId, expectedAccountId, stopHostId);
      if (!boundStopScope || !Number.isSafeInteger(expiresAtMs) || expiresAtMs <= 0) return { id: request.id };
      return {
        id: request.id,
        command: { method, jobId, options: { expectedAccountId, boundStopScope, stopExpiresAtMs: expiresAtMs } },
      };
    }
    if (method === "status" || method === "submit") {
      const expectedAccountId = params?.expectedAccountId;
      if (expectedAccountId !== undefined && (typeof expectedAccountId !== "string" ||
        !expectedAccountId.trim() || expectedAccountId.length > 256)) return { id: request.id };
      const options: ChatDispatchOptions = expectedAccountId === undefined ? {} : { expectedAccountId };
      if (method === "status") return {
        id: request.id, command: { method, jobId: "", options: expectedAccountId === undefined ? undefined : options },
      };
      if (typeof params?.jobId !== "string" || !params.jobId.trim() || params.jobId.length > 256 ||
        typeof params.instruction !== "string" || !params.instruction.trim() || params.instruction.length > 250_000) {
        return { id: request.id };
      }
      if (params.session !== undefined) {
        if (params.session?.mode === "new" && params.session.chatUrl === undefined) options.session = { mode: "new" };
        else if (params.session?.mode === "continue" && typeof params.session.chatUrl === "string" &&
          CHAT_CONVERSATION.test(params.session.chatUrl)) options.session = { mode: "continue", chatUrl: params.session.chatUrl };
        else return { id: request.id };
      }
      if (params.previousGoalTurn !== undefined) {
        if (options.session?.mode !== "continue" || typeof params.previousGoalTurn !== "string" ||
          !/^[a-zA-Z0-9_-]{1,256}$/.test(params.previousGoalTurn)) return { id: request.id };
        options.previousGoalTurn = params.previousGoalTurn;
      }
      if (params.requireAccountMatch !== undefined) {
        if (params.requireAccountMatch !== true || !options.expectedAccountId) return { id: request.id };
        options.requireAccountMatch = true;
      }
      if (params.boundStopScope !== undefined) {
        const scope = decodeStopScope(params.boundStopScope, params.jobId, options.expectedAccountId, stopHostId);
        if (!scope || !options.requireAccountMatch) return { id: request.id };
        options.boundStopScope = scope;
      }
      if (params.maxResumes !== undefined) {
        if (!Number.isInteger(params.maxResumes) || params.maxResumes < 0 || params.maxResumes > MAX_CHAT_RESUMES) {
          return { id: request.id };
        }
        options.maxResumes = params.maxResumes;
      }
      if (params.model !== undefined) {
        if (typeof params.model !== "string" || !/^(?:legacy:gpt-6|model-switcher-[\w.-]{1,100}|position:[1-9]\d?)$/.test(params.model)) return { id: request.id };
        options.model = params.model;
      }
      if (params.effort !== undefined) {
        if (!Number.isInteger(params.effort) || params.effort < 0 || params.effort > 10) return { id: request.id };
        options.effort = params.effort;
      }
      if (params.connector !== undefined) {
        const { name, appId } = params.connector ?? {};
        if (typeof name !== "string" || !name.trim() || name.length > 128
          || typeof appId !== "string" || !/^[\w.:-]{1,256}$/.test(appId)) return { id: request.id };
        options.connector = { name, appId };
      }
      if (params.attachments !== undefined) {
        if (!decodeChatImages(params.attachments)) return { id: request.id };
        options.attachments = params.attachments.map(({ mimeType, data }: ChatImage) => ({ mimeType, data }));
      }
      let callback: Callback | undefined;
      if (params.callback !== undefined) {
        const value = params.callback;
        if (typeof value?.jobId !== "string" || !/^[a-zA-Z0-9_-]{1,256}$/.test(value.jobId)
          || typeof value.token !== "string" || !/^[a-f0-9]{64}$/.test(value.token)) return { id: request.id };
        if (value.workspace !== undefined) {
          if (typeof value.workspace !== "string" || value.workspace.length > 4096
            || value.workspace.includes("\0") || !isAbsolute(value.workspace)) return { id: request.id };
          callback = { jobId: value.jobId, token: value.token, workspace: value.workspace };
        }
      }
      return {
        id: request.id,
        command: { method, jobId: params.jobId, instruction: params.instruction, options, callback },
      };
    }
    if (method === "resolveApproval") {
      const { jobId, cardId, decision, expectedAccountId, nativeConfirmation } = params ?? {};
      if (typeof jobId !== "string" || !jobId.trim() || jobId.length > 256 ||
        typeof cardId !== "string" || !cardId || cardId.length > 64 ||
        (decision !== "allow_once" && decision !== "deny") ||
        typeof expectedAccountId !== "string" || !expectedAccountId.trim() || expectedAccountId.length > 256) {
        return { id: request.id };
      }
      const options: ChatDispatchOptions = { expectedAccountId, approval: { cardId, decision } };
      if (nativeConfirmation !== undefined) {
        const { app, tool, details, expiresAtMs } = nativeConfirmation ?? {};
        if (typeof app !== "string" || !app.trim() || app.length > 400
          || (tool !== null && (typeof tool !== "string" || tool.length > 400))
          || (details !== null && (typeof details !== "string" || details.length > 4000))
          || !Number.isSafeInteger(expiresAtMs) || expiresAtMs <= 0) return { id: request.id };
        options.nativeApproval = { app, tool, details, expiresAtMs };
      }
      return { id: request.id, command: { method, jobId, options } };
    }
    // The legacy stop has exactly a job ID. Scope and expiry must not be
    // ignored before dispatch: dispatch can cancel a pending approval.
    if ((method === "observe" || method === "readResult" || method === "stop") &&
      typeof params?.jobId === "string" && params.jobId.trim() && params.jobId.length <= 256 &&
      (method !== "stop" || Object.keys(params).length === 1)) {
      return { id: request.id, command: { method, jobId: params.jobId } };
    }
    return { id: request.id };
}
