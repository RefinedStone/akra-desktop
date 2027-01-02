import type { Entry } from "..";
import type { savedViews as ko } from "../ko/savedViews";

export const savedViews = {
  "savedViews.title": "Saved views",
  "savedViews.empty": "Press \"Save to panel\" on a card that the agent showed in a conversation. The card stays here.",
  "savedViews.savedAt": "Saved {time}",
  "savedViews.removed": "Deleted the saved view.",
  "savedViews.removeFailed": "Could not delete it.",
  "savedViews.restoreFailed": "Could not restore the saved view.",
  "savedViews.replyOnlyInThread": "Reply buttons work only in the conversation.",
  "savedViews.sourceUnknown": "The source is unknown. To use the links, save the view again from its conversation.",
  "savedViews.remoteSource": "Remote host {host} · Local files cannot be opened.",
  "savedViews.openInSourceThread": "Open buttons work only while the conversation that made this view is open.",
} satisfies Record<keyof typeof ko, Entry>;
