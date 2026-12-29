import type { Entry } from "..";
import type { terminal as ko } from "../ko/terminal";

export const terminal = {
  "terminal.closeUnknown": "It is not known whether Claude Code is working in this terminal. If you close it, its work can stop.",
  "terminal.closeBusy": "Claude Code is working in this terminal. If you close it, its current work stops.",
  "terminal.home": "Home",
  "terminal.close": "Close terminal",
  "terminal.selectionGone": "No output is selected. Select it again.",
  "terminal.tabs": "Terminal tabs",
  "terminal.homeFolder": "Home folder",
  "terminal.ended": "(ended)",
  "terminal.closeNumbered": "Close terminal {number}",
  "terminal.new": "New terminal",
  "terminal.quote": "Add selected output to the conversation",
  "terminal.hide": "Hide terminal",
  "terminal.find": "Find in the terminal output",
  "terminal.openLink": "{key}click to open",
  "terminal.askPaste": "This is {count} lines. The shell runs each line as soon as you paste it.\n\n{text}",
  "terminal.paste": "Paste",
  "terminal.copied": "Copied the selected output",
  "terminal.shellEnded": "[The shell ended: exit code {code}]",
  "terminal.shellFailed": "Cannot open the shell: {reason}",
  "terminal.folderMissing": "It did not run, because the folder does not exist: {path}",
} satisfies Record<keyof typeof ko, Entry>;
