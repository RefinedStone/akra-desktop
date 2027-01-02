import type { Entry } from "..";
import type { agentUi as ko } from "../ko/agentUi";

export const agentUi = {
  "agentUi.armed": { one: "Prepared by AI · {count} field filled by AI · Check it and then press", other: "Prepared by AI · {count} fields filled by AI · Check them and then press" },
  "agentUi.filled": "Filled by AI",
  "agentUi.undoFill": "Undo the AI input: {name}",
  "agentUi.panel": "panel {id}",
  "agentUi.file": "changed file {path}",
  "agentUi.commit": "commit {id}",
  "agentUi.task": "task {id}",
  "agentUi.conversation": "conversation {id}",
  "agentUi.watching": "AI is looking at this window",
  "agentUi.controlOn": "AI screen control on · Turn off in this conversation",
  "agentUi.controlOff": "AI screen control off · Turn on",
  "agentUi.heldDialog": "Not opened, because a dialog is open",
  "agentUi.heldEditing": "Not opened, because you are editing",
  "agentUi.unsaved": "You can lose edits that are not saved.",
  "agentUi.openAnyway": "Open anyway",
  "agentUi.pointed": "AI points here · Open {place}",
  "agentUi.closePointer": "Close the pointer",
  "agentUi.noLocalThread": "No open local conversation",
  "agentUi.lightTheme": "Light theme",
  "agentUi.darkTheme": "Dark theme",
} satisfies Record<keyof typeof ko, Entry>;
