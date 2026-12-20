#!/usr/bin/env node
import { readFileSync } from "node:fs";

const spec = JSON.parse(readFileSync(new URL("../schema/akra-kernel-spec.json", import.meta.url), "utf8"));
const lines = [
  "---",
  "name: akra-kernel",
  "description: Inspect and control the repository kernel through the Akra JSON CLI.",
  "---",
  "",
  "# Akra kernel",
  "",
  "Generated from schema/akra-kernel-spec.json. Do not edit by hand.",
  "",
  "Run `akra describe --json` to inspect input schemas, reasons, and next actions.",
  "Run commands from the target repository.",
  "Use `akra context list --task-id <id> --path <repo-relative-path> --json` (omit unused filters), `show --kind <kind> --key <key>` with the same filters, or `changes` to choose document metadata before using an approved provider read only for a selected:true URI.",
  "Each invocation prints one JSON line. Exit codes: 0 accepted, 2 rejected, 1 invalid input, unavailable, or failed.",
  "A stored command (`state: store` in `describe`) answers after it ran: `result` (done), `rejection`, or `failure` (the cause).",
  "When submitting from a delegation callback, pass the received job ID and token in the parent_callback object. The kernel derives depth from the authenticated parent; direct submissions start at 0, and child submissions are limited to depth 1. Never copy a token into an instruction, result, or diagnostic. A depth_exceeded response means no job was created.",
  "Pass an object field as JSON text, for example `--task '{\"title\":\"...\"}'`.",
  "Use `--idempotency-key` for mutations that may be retried across separate invocations.",
  "An omitted key is generated for this invocation only. Preserve an explicit key when retrying.",
  "When a command ends with an error, the output carries `idempotency_key` and, for a kernel error, `error.code`.",
  "Send the same command again with that key: the kernel does not run it twice. Find the code in `errors` of `describe`.",
  "Destructive commands require `--confirm true`.",
  "A missing Gateway permits store commands only. Runtime commands require a running Gateway.",
  "Use `akra web describe` for the owner-only web conversation and user-runtime commands.",
  "A new web turn needs requestId, prompt and target with mode=new, workspace and taskId. An existing turn target uses mode=existing and threadId.",
  "Keep requestId on a retry of the same input. Watch the threadId and turnId returned by submit to read progress and the final state.",
  "If a tool host is selected, set approvalHandoff to chatgpt_poc. Requesting approval opens a confirmation for the person using Web Host.",
  "A command from this CLI starts the kernel only for that command. The session list is not kept between invocations.",
  "`submit_prompt` reads the session list itself when the kernel does not know the thread.",
  "Follow structured `next` actions after rejection. Admission does not mean completion.",
  "Use `akra kernel operation <op_id> --wait --json` to observe completion.",
  "Use `akra kernel history --after <sequence> --wait --json` to wait for records.",
  "",
  "## Commands",
  "",
  "| Invocation | Effect | Summary |",
  "| --- | --- | --- |",
];
for (const command of spec.commands) {
  lines.push(`| \`akra kernel ${command.scope} ${command.name} --json\` | ${command.effect} | ${command.summary} |`);
}
lines.push(
  "",
  "Pass input fields as `--field value`. Use the input schema from `describe` for required fields and types.",
  "",
  "## Ask a person during issue work",
  "",
  "A worker on an issue work order asks a choice question with `ask_issue_decision`. Do not pass an issue number:",
  "the kernel finds the issue and this thread from the running lease of `--branch`.",
  "",
  "```sh",
  "akra kernel issue ask_issue_decision --workspace <repository checkout> --branch \"$(git branch --show-current)\" \\",
  "  --question 'Keep format A or move to B?' \\",
  "  --options '[{\"id\":\"a\",\"label\":\"Keep A\"},{\"id\":\"b\",\"label\":\"Move to B\"}]' --recommended a --json",
  "```",
  "",
  "- Use 2 to 32 options; the option id `reply` is reserved. The question and labels become a shared copy for a person: never put secrets in them.",
  "- `--workspace` is the repository checkout (the first line of `git worktree list`). A slot worktree cannot attach the kernel.",
  "- After the command answers, end the turn. The task waits as `awaiting_user`; the answer arrives once in this thread.",
  "- Sending the same question again returns the same decision. `issue_question_limit` means a question is already open: do not ask again.",
  "- The asking connection cannot answer its own question (`own_issue_question`). A person answers it in Desktop.",
  "",
  "## Send work to the user's dot",
  "",
  "Send a text job to the user's dot with `submit_delegation` and `--backend dot_room`. Inside an Akra Codex turn the CLI binds the job",
  "to this conversation through `CODEX_THREAD_ID`; the person sees it there as sent by Codex.",
  "",
  "```sh",
  "akra kernel query dot_backend --json",
  "akra kernel delegation submit_delegation --backend dot_room --instruction 'Survey ...' \\",
  "  --dot-settings '{\"effort\":\"high\"}' --json",
  "```",
  "",
  "- Only the instruction text goes to the dot, as a new job without this conversation. Put the needed context in the text.",
  "- `dot_settings` asks for a subagent model and effort. Use only values in `dot_room.choices` of `dot_backend`; omit a field for the default.",
  "- The dot runs one job at a time. A later job waits in line. A sent job cannot be stopped; `cancel_delegation --only-if-not-sent true` cancels a job that was not sent.",
  "- After the job is accepted, report it and end the turn. Do not wait for the result in the same turn: a dot job takes minutes.",
  "  The result arrives in the conversation's dot jobs, and the person passes it on. `akra kernel query delegation_result --id <id> --json` reads it.",
  "- A sandbox that blocks the Gateway socket makes the command fail as unavailable. Report that; do not retry in a loop.",
  "",
  "## Point at a place in Akra Desktop",
  "",
  "In an answer shown in Akra Desktop, a Markdown link to an `akra:` reference becomes a button. The person presses it to open the place; nothing opens by itself.",
  "",
  "- `akra:panel/<id>`: a side panel, for example `review`, `graph`, `kernel`, `issues`, `browser`, `work`, or `docs`.",
  "- `akra:review?path=<repository-relative path>&line=<n>`: a changed file in the review panel. `line` is optional; the file opens, not the line. URL-encode the path.",
  "- `akra:commit/<sha>`: a commit in the graph panel. Prefer the full lowercase sha; a short sha (7+ characters) opens only a commit the graph has already loaded.",
  "- `akra:task/<id>`: an active planning task in the Akra panel.",
  "- `akra:thread/<id>`: another conversation.",
  "",
  "Example: `[the failing check](akra:review?path=src/lib.rs&line=42)`. An unknown or malformed reference stays plain text.",
  "",
  "## Queries",
  "",
);
for (const query of spec.queries) {
  lines.push(`- \`akra kernel query ${query.name} --json\`: ${query.summary}`);
}
const generated = `${lines.join("\n")}\n`;
if (process.argv.includes("--check")) {
  const shipped = readFileSync(new URL("../assets/app-server/hub-skills/akra-kernel/SKILL.md", import.meta.url), "utf8");
  if (shipped !== generated) {
    console.error("The kernel skill differs from the spec. Regenerate with scripts/generate-kernel-skill.mjs.");
    process.exitCode = 1;
  }
} else {
  process.stdout.write(generated);
}
