//! Output policy at the process edge, not in the kernel or its clients.
//! Native machine responses must keep their shape (including operation and retry keys).
use std::ffi::OsString;
use std::io::Write;

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::{ParsedInvocation, is_help_flag, run_with_args_with_config_overrides};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Format {
    #[default]
    Json,
    Human,
}

impl Format {
    // Config/environment errors can precede normal flag parsing. Respect one explicit
    // --human, but never treat a child process option or config value as our flag.
    pub(crate) fn for_startup(args: impl Iterator<Item = OsString>) -> Self {
        let mut human = false;
        let mut config_value = false;
        for arg in args.take_while(|s| s != "--") {
            if config_value {
                config_value = false;
            } else if arg == "--config" || arg == "-c" {
                config_value = true;
            } else if arg == "--json" || (human && arg == "--human") {
                return Self::Json;
            } else if arg == "--human" {
                human = true;
            }
        }
        if human { Self::Human } else { Self::Json }
    }

    /// Select formatting before startup. Never consume an MCP child process's own flags.
    pub(crate) fn parse(args: &mut Vec<OsString>) -> Result<Self> {
        let end = args.iter().position(|s| s == "--").unwrap_or(args.len());
        let mut flags = args[..end]
            .iter()
            .enumerate()
            .filter(|(_, s)| *s == "--human" || *s == "--json");
        let selected = flags.next();
        ensure!(flags.next().is_none(), "use only one of --human or --json");
        let format = if let Some((index, flag)) = selected {
            let human = flag == "--human";
            // Native commands also accepted --json between options before this contract.
            let native = matches!(
                args[0].to_str(),
                Some("context" | "extensions" | "kernel" | "issue-form")
            );
            ensure!(
                index == 0 || index + 1 == end || (native && !human),
                "put the output flag before or after the command"
            );
            if index == 0 || index + 1 == end {
                args.remove(index);
            }
            if human { Self::Human } else { Self::Json }
        } else if args.is_empty()
            || matches!(args.as_slice(), [flag] if is_help_flag(flag) || flag == "tui")
        {
            // A failed interactive launch has no command result. Keep its diagnostic
            // on stderr rather than writing a JSON document to the terminal screen.
            Self::Human
        } else {
            Self::Json
        };
        if args.is_empty() {
            args.push("--help".into());
        }
        if matches!(args.as_slice(), [cmd, sub, ..] if cmd == "issue-form" && sub == "install")
            && !args.iter().any(|arg| is_help_flag(arg) || arg == "--json")
        {
            args.push("--json".into());
        }
        Ok(format)
    }

    pub(crate) fn dispatch(
        self,
        invocation: ParsedInvocation,
        stdout: &mut impl Write,
    ) -> Result<Option<i32>> {
        let args = &invocation.command_args;
        let command = args.first().and_then(|s| s.to_str()).unwrap_or_default();
        if self == Self::Human
            && matches!(args.as_slice(), [cmd, sub, ..] if cmd == "web" && sub == "watch")
        {
            return super::web_conversation::human_watch(&args[2..], stdout).map(Some);
        }
        // Service lifetimes, PTYs and machine streams are never buffered. In JSON mode
        // forward all existing protocol objects byte-for-byte, not under a new envelope.
        let report = match command {
            "doctor" | "config" | "queue" | "status" | "reset" | "parallel-tick"
            | "planning-recovery" | "vault" | "-h" | "--help" => true,
            "git" => {
                !matches!(args.as_slice(), [_, op, ..] if op == "group-preview")
                    && !matches!(args.as_slice(), [_, op, verb, ..] if op == "protect" && verb == "list")
            }
            "issue-form" => args.len() == 1 || args.iter().any(|s| is_help_flag(s)),
            "gateway" | "web" => matches!(args.as_slice(), [_, flag] if is_help_flag(flag)),
            _ => false,
        };
        let service = matches!(
            command,
            "admin" | "admin-server" | "telegram" | "telegram-bot" | "tui"
        );
        let ParsedInvocation {
            command_args,
            overrides,
        } = invocation;
        let native_format = if report { Self::Human } else { Self::Json };
        if service || self == native_format {
            return run_with_args_with_config_overrides(command_args, &overrides, stdout);
        }

        let mut body = Vec::new();
        let result = run_with_args_with_config_overrides(command_args, &overrides, &mut body)?;
        if let Some(code) = result {
            if report {
                // Preserve legacy text verbatim. Do not guess a type by parsing free-form
                // settings, paths or user-provided text that happens to look like JSON.
                let text = String::from_utf8(body)?;
                writeln!(
                    stdout,
                    "{}",
                    json!({"ok": code == 0, "exit_code":code, "text":text})
                )?;
            } else {
                human_value(stdout, &serde_json::from_slice(&body)?)?;
            }
        }
        Ok(result)
    }

    pub(crate) fn error(self, error: anyhow::Error, stdout: &mut impl Write) -> Result<i32> {
        // Do not append another JSON object after a partial write to a closed pipe.
        if self == Self::Human
            || error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
        {
            return Err(error);
        }
        writeln!(
            stdout,
            "{}",
            json!({"error":{"message":format!("{error:#}")}})
        )?;
        Ok(1)
    }
}

pub(super) fn human_value(stdout: &mut impl Write, value: &Value) -> Result<()> {
    if let Some(fields) = value.as_object().filter(|map| !map.is_empty()) {
        for (name, field) in fields {
            // JSON quoting keeps untrusted control characters out of the terminal.
            writeln!(
                stdout,
                "{}: {}",
                name.escape_debug(),
                serde_json::to_string_pretty(field)?
            )?;
        }
    } else {
        writeln!(stdout, "{}", serde_json::to_string_pretty(value)?)?;
    }
    Ok(())
}
