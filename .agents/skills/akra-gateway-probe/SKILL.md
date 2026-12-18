---
name: akra-gateway-probe
description: Use when a change needs proof against a real akra-gateway and repository kernel without a model turn - attach and read kernel queries in a throwaway home. Not for Desktop screens or for sending commands or turns.
---

# Akra Gateway probe

Most important rules:

- Use the script, not the user's Gateway or `~/.akra`. It makes a short temporary `AKRA_HOME` and removes it.
- It only attaches and queries. Send `akra/kernel/command`, `turn/start`, or `turn/steer` only after the user allows it.
- Build the Gateway from the change first; the script uses `target/debug/akra-gateway`.
- macOS and Linux only. On Windows the Gateway uses a named pipe; the script stops with a message.

```bash
cargo build --bin akra-gateway
(cd desktop && npm ci)          # once per worktree, for the ws package; never link node_modules
node .agents/skills/akra-gateway-probe/scripts/gateway-probe.mjs                       # parallel and planning
node .agents/skills/akra-gateway-probe/scripts/gateway-probe.mjs --query sessions --query issues
```

Options: `--workspace <dir>` (default: the repository root), `--query <type>` (repeat it for more types; the same type
twice is an error), `--gateway <binary>`, `--wait-ms <ms>` (pause after attach, default 2000), `--keep` (keep the home
and print its path).

The query types are the `KernelQuery` variants in `schema/akra-kernel-spec.json`. A query that needs an id takes it in
the spec's field; for those, extend the script instead of hand-writing a WebSocket client.

## Output

One JSON object: `ok`, `workspace`, `attach` (`kernel`, `client_id`, `protocol_version`), and `queries` with
`{ok, result}` or `{ok: false, error}` per type. Exit 0 when every request answered, 2 when one failed, 1 when the probe
could not run (its message ends with the Gateway log). On SIGINT or SIGTERM the probe stops its Gateway and removes the
home before it exits.

## When it fails

| Message | Fix |
| --- | --- |
| `target/debug/akra-gateway does not exist` | `cargo build --bin akra-gateway` |
| `the ws package is missing` | `cd desktop && npm ci` |
| `another akra-gateway uses this home` | `pgrep -fl akra-gateway`; stop the probe Gateway whose `AKRA_HOME` is under `/tmp/ak.`. Never stop the user's own. |
| `the Gateway exited` | Read the Gateway log at the end of the message; it names the cause. |
