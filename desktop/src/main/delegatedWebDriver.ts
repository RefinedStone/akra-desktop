import { join } from "node:path";
import { dialog } from "electron";

import { t } from "../shared/i18n";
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
      const decision = choice.decision === "allow_once" ? t("main.allowOnce") : t("main.reject");
      const target = [request.app, request.tool].filter(Boolean).join(" · ");
      const result = await dialog.showMessageBox({
        type: "question",
        title: t("main.webToolTitle"),
        message: target,
        detail: [
          request.details,
          t("main.webToolHint"),
        ].filter(Boolean).join("\n\n"),
        buttons: [t("common.cancel"), decision],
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
