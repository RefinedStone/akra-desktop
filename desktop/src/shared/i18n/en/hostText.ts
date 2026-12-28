import type { Entry } from "..";
import type { hostText as ko } from "../ko/hostText";

export const hostText = {
  "hostText.goal_state_unread": "Akra did not send the message, because it could not read the state of the goal. Check the connection.",
  "hostText.goal_work_running": "A goal runs or checks its work in this conversation. First check the state of that goal.",
  "hostText.turn_interrupted": "The turn stopped because the Gateway started again.",
  "hostText.host_closing": "The Gateway is closing.",
  "hostText.no_sandbox": "The turn did not start, because Claude Code on this computer cannot turn on the sandbox. Akra does not run commands without the sandbox.",
  "hostText.folder_required": "A Claude conversation needs the absolute path (`cwd`) of a work folder that exists.",
  "hostText.folder_missing": "The work folder of this conversation does not exist: {a}",
  "hostText.open_elsewhere": "This conversation is open in another Claude Code (pid {a}). Close it there, then send.",
  "hostText.input_kinds": "You can send only text and PNG, JPEG, WebP, or GIF images to a Claude conversation.",
  "hostText.edit_file": "Claude asks to edit {a}.",
  "hostText.unsandboxed": "If you allow this, it can run outside the sandbox, with access to the files and the network of this PC.",
  "hostText.use_tool": "Tool {a}: {b}",
  "hostText.terminal_model": "{a} · Terminal setting",
  "hostText.default_terminal_model": "Default model · Terminal setting",
  "hostText.call_tool": "ChatGPT, with the app {a}, asks to call {b}.",
  "hostText.use_app": "ChatGPT asks to use {a}.",
  "hostText.card_answer": "Akra clicks the approval card on the ChatGPT page for you: Send clicks \"Allow once\". Decline and Cancel click \"Deny\". Akra does not click \"Always allow\". This tool runs outside the sandbox and the approvals of Akra. This is not a permission approval of Akra.",
  "hostText.tool_request": "This is a tool call request of ChatGPT. It is not known whether it ran, or with what result. If it runs, it can run outside the approvals and the sandbox of Akra.",
  "hostText.tool_unanswered": "This is a tool call request of ChatGPT. The ChatGPT record has no tool response for it: ChatGPT did not send the request to the connector, or did not record the response. It is not known whether it ran.",
  "hostText.remote_result": "The result of the remote host is not on this PC.",
} satisfies Record<keyof typeof ko, Entry>;
