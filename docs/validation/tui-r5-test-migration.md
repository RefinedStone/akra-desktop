# R5 (#3550): TUI-to-headless test and CI migration

Historical stage. See [R6 replacement coverage](tui-r6-removal.md) for the current checks.

This stage retains all TUI tests, the full architecture suite, kernel simulations, and Desktop E2E. R6 alone removes tests tied to deleted TUI sources after proving replacement.

| Existing guard | Type | R5 disposition |
| --- | --- | --- |
| NativeTuiApp field ledger | Presentation implementation and ownership | Preserve exact private field names, types and visibility; stop checking their order |
| TUI layering and terminal E2E | Presentation-specific | Keep original POSIX/Windows/CI checks |
| Domain/application/core imports | Common dependency direction | Independently verify without reading any TUI source |
| Headless kernel host and runtime | Kernel composition | Independently verify absence of concrete UI imports |
| Issue publish journal | Common write authority | Retain existing guard and independent headless regression |
| Kernel simulation and Desktop E2E | Behavior | Retain all suites |

The new independent integration executable is kernel_headless_boundaries. Its negative fixtures check test-only grouped UI imports, direct UI references and ratatui imports; positive fixtures allow private field reordering and references in comments.

Selection:
- Dev after-merge root integration targets: scripts/ci-dev-policy.json and scripts/ci-dev-plan.test.mjs.
- Native CI architecture step: .github/workflows/native-pr-checks.yml.
- POSIX full native validation: scripts/check_native_pr.sh.
- Windows Full/Rust native validation: scripts/check_native_pr.ps1.

Run: cargo test --locked --test kernel_headless_boundaries --all-features.
Original architecture_boundaries, TUI validation, kernel simulation and Desktop checks remain mandatory where previously selected.
