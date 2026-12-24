---
name: akra-boundaries
description: Use when a change moves code between layers, changes module ownership, or adds a public API in src/ - run the boundary checks and fix what they report. Not for a change inside one module that keeps its imports.
---

# Akra boundary checks

Most important rules:

- Run the script; do not judge the boundaries by reading code. The tests own the rules.
- `cargo test --lib` does not run these checks. A change that passes it can still fail `Dev Gate`.
- Fix the code, not the rule. Change a rule only when the user asks for a new boundary.

```bash
bash .agents/skills/akra-boundaries/scripts/check-boundaries.sh
```

It runs, in order, `cargo test --locked --test architecture_boundaries`,
`cargo test --locked --test kernel_headless_boundaries`, and `node scripts/check_crate_boundaries.mjs`. It prints one
JSON line with each result and its log path. A failed check also prints its last log lines on stderr.

Dependency direction: `adapter/inbound -> core or application -> domain`. `src/composition` connects the layers
and builds the kernel; `src/kernel` names neither composition nor an adapter.

## Read a failure

A forbidden-reference rule prints each match and then the fix:

```text
src/core/app/x.rs:12: use crate::application::foo::Bar; matched `crate::application::` in rule `future core app contracts must not depend on application DTOs`
Fix: use a core-owned command, effect, event, or snapshot type and map the application DTO in src/composition
```

Follow the `Fix:` line. Other checks name the expected and the found value; change the code until they match.

## Common failures

| Failure | Fix |
| --- | --- |
| `NativeClientRuntime API must be dispatch/poll or owned read-only projection only` | A new public method on the runtime facade. Use dispatch or a read-only projection; add the method to `expected_facade_api` only when the user wants the new API. |
| An application service names `std::fs`, `std::process`, or Git | Add an outbound port under `crates/ports/src/application/port/outbound` and an adapter under `crates/outbound/src/adapter/outbound`. |
| An inbound adapter names `crate::adapter::outbound::` | Take the port from `src/composition`. |
| `check_crate_boundaries.mjs` names a package owner | Update `scripts/ci-crate-ownership.json` in the same PR as the new crate. |
| `temporary ... debt remains` | Remove the use that the message names. These debts must stay empty. |

After the fix, run the script again, then the tests of the changed module.
