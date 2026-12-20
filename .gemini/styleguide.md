# Gemini Repository Guidance

`AGENTS.md` is the authoritative instruction entrypoint. Read it first, then open only the linked
task-specific guidance, including the delivery rules. When this file and `AGENTS.md` differ, follow `AGENTS.md`.

- Write review comments, implementation explanations, and rebuttals in Korean.
- Use Rust edition 2024 as declared in `Cargo.toml` and the pinned Rust 1.95.0 toolchain used by CI.
  Do not assume syntax or features newer than the toolchain that passes the repository checks.

Rust let chains used by this repository are stable under its edition/toolchain baseline; do not
misclassify supported `if let ... && ...` syntax as an unstable feature.
