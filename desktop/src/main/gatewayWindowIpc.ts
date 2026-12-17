import { type ConnectionState, IPC_CHANNELS, isRemoteHostId } from "../shared/bridge";
import type { GatewayWindowSession } from "./gatewayWindowSession";

type Listen<Event> = (channel: string, handler: (event: Event, ...args: unknown[]) => void) => void;
type Publish = (channel: string, ...args: [string | ConnectionState] | [string, string | ConnectionState]) => void;

type Frame = { url: string };
type Sender = { mainFrame: Frame; isDestroyed(): boolean };

export function isGatewayWindowSender(sender: Sender, frame: Frame | null, rendererUrl: string): boolean {
  if (sender.isDestroyed() || !frame || frame !== sender.mainFrame) return false;
  // Role and session belong to the registered BrowserWindow, never the query supplied by a sender.
  return frame.url.split(/[?#]/, 1)[0] === rendererUrl;
}

/** The existing preload/renderer message bus is unchanged; only main's registration is injected. */
export function registerGatewayWindowIpc<Event>(
  listen: Listen<Event>,
  sessionFor: (event: Event) => GatewayWindowSession | undefined,
): void {
  listen(IPC_CHANNELS.ready, event => sessionFor(event)?.ready());
  listen(IPC_CHANNELS.send, (event, text) => {
    if (typeof text === "string") sessionFor(event)?.send(text);
  });
  listen(IPC_CHANNELS.remoteOpen, (event, host) => {
    if (isRemoteHostId(host)) sessionFor(event)?.openRemote(host);
  });
  listen(IPC_CHANNELS.remoteClose, (event, host) => {
    if (isRemoteHostId(host)) sessionFor(event)?.closeRemote(host);
  });
  listen(IPC_CHANNELS.remoteSend, (event, host, text) => {
    if (isRemoteHostId(host) && typeof text === "string") sessionFor(event)?.send(text, host);
  });
}

export function gatewayWindowEvents(publish: Publish) {
  return {
    onMessage(host: string | undefined, text: string): void {
      if (host === undefined) publish(IPC_CHANNELS.message, text);
      else publish(IPC_CHANNELS.remoteMessage, host, text);
    },
    onState(host: string | undefined, state: ConnectionState): void {
      if (host === undefined) publish(IPC_CHANNELS.connectionState, state);
      else publish(IPC_CHANNELS.remoteState, host, state);
    },
  };
}
