import { join } from "node:path";
import { dialog } from "electron";

import { chatAccountStatus } from "./delegatedChatAccount";
import { DelegatedChatDriver, delegatedChatHome } from "./delegatedChatDriver";
import { publishDelegatedChatEntry } from "./delegatedChatHomeRename";
import { recordPickerFailure } from "./pickerFailure";
import { createDelegatedChatPage } from "./delegatedChatPage";
import type { DelegatedChatWindow } from "./delegatedChatWindow";
import type { GatewayLaunchContext } from "./gatewayEndpoint";

export function createDelegatedWebDriver(options: {
  window: DelegatedChatWindow;
  launch: GatewayLaunchContext;
  desktopData: string;
  stopHostId?: string;
  tunnelStatus: NonNullable<ConstructorParameters<typeof DelegatedChatDriver>[0]["tunnelStatus"]>;
}): DelegatedChatDriver {
  const { window, launch, desktopData, stopHostId, tunnelStatus } = options;
  return new DelegatedChatDriver({
    home: delegatedChatHome(),
    pageFor: (_id, stopAccountId) => ({
      ...createDelegatedChatPage(window, stopAccountId),
      pickerFailure: (stage, reason) => recordPickerFailure(desktopData, stage, reason),
    }),
    migration: {
      destinationHome: join(desktopData, "chat-host"),
      renameNoReplace: (from, to) => publishDelegatedChatEntry(launch, from, to),
    },
    pageStatus: chatAccountStatus,
    // Closing the driver, which a lost registration does, also ends this signal.
    ...(stopHostId && { boundStop: { hostId: stopHostId, hasPage: () => window.hasPage, signal: () => window.automationSignal } }),
    confirmApproval: async (request, choice, signal) => {
      const remainingMs = Math.min(70_000, request.expiresAtMs - Date.now());
      if (remainingMs <= 0 || signal.aborted || window.isManual) return false;
      const current = AbortSignal.any([signal, window.automationSignal, AbortSignal.timeout(remainingMs)]);
      const decision = choice.decision === "allow_once" ? "한 번 허용" : "거절";
      const target = [request.app, request.tool].filter(Boolean).join(" · ");
      const result = await dialog.showMessageBox({
        type: "question",
        title: "Akra 웹 도구 승인",
        message: target,
        detail: [
          request.details,
          "Akra가 연결된 ChatGPT 페이지에서 이 결정을 적용합니다.",
        ].filter(Boolean).join("\n\n"),
        buttons: ["취소", decision],
        defaultId: 0,
        cancelId: 0,
        noLink: true,
        signal: current,
      });
      return result.response === 1 && !current.aborted;
    },
    tunnelStatus,
    manual: () => window.isManual,
    closePage: () => window.close(),
  });
}
