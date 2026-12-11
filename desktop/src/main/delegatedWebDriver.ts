import { join } from "node:path";

import { chatAccountStatus } from "./delegatedChatAccount";
import { DelegatedChatDriver, delegatedChatHome } from "./delegatedChatDriver";
import { publishDelegatedChatEntry } from "./delegatedChatHomeRename";
import { createDelegatedChatPage } from "./delegatedChatPage";
import type { DelegatedChatWindow } from "./delegatedChatWindow";
import type { GatewayLaunchContext } from "./gatewayEndpoint";

export function createDelegatedWebDriver(options: {
  window: DelegatedChatWindow;
  launch: GatewayLaunchContext;
  desktopData: string;
  tunnelStatus: NonNullable<ConstructorParameters<typeof DelegatedChatDriver>[0]["tunnelStatus"]>;
}): DelegatedChatDriver {
  const { window, launch, desktopData, tunnelStatus } = options;
  return new DelegatedChatDriver({
    home: delegatedChatHome(),
    pageFor: () => createDelegatedChatPage(window),
    migration: {
      destinationHome: join(desktopData, "chat-host"),
      renameNoReplace: (from, to) => publishDelegatedChatEntry(launch, from, to),
    },
    pageStatus: chatAccountStatus,
    tunnelStatus,
    manual: () => window.isManual,
    closePage: () => window.close(),
  });
}
