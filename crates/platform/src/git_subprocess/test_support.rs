//! Unit tests preserve their existing executable fixture selection and timing hooks.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use akra_verification_native::git_command::append_hardening_arguments;

pub fn command<I, S>(args: I) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    command_with_program(OsStr::new("git"), args)
}

pub fn command_with_program<I, S>(program: &OsStr, args: I) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let _timer = crate::test_utils::NativeTestTimer::new("git_prepare");
    let resolved_program = if is_git_program(program) {
        resolve_git_program(program)
    } else {
        Ok(PathBuf::from(program))
    };
    // Keep trust validation canonical; Git for Windows needs ordinary drive/UNC spelling when
    // locating its own installation configuration from the executable path.
    #[cfg(windows)]
    let resolved_program = resolved_program.and_then(|program| {
        crate::trusted_executable::windows_process_argument_path(&program).map(PathBuf::from)
    });
    let mut command = match resolved_program {
        Ok(program) => Command::new(program),
        Err(error) => {
            tracing::error!(error = %error, "trusted host Git executable resolution failed");
            Command::new(fail_closed_git_program())
        }
    };
    harden_command(&mut command, std::env::vars_os());
    append_hardening_arguments(&mut command);
    command.args(args).stdin(Stdio::null());
    command
}

fn resolve_git_program(program: &OsStr) -> anyhow::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    if Path::new(program).is_absolute() {
        return Ok(PathBuf::from(program));
    }
    crate::trusted_executable::resolve_native_from_current_path("git", &cwd)
}

#[cfg(unix)]
fn fail_closed_git_program() -> &'static Path {
    Path::new("/__akra_untrusted_git_executable__")
}

#[cfg(windows)]
fn fail_closed_git_program() -> &'static Path {
    Path::new(r"C:\__akra_untrusted_git_executable__.exe")
}

pub fn command_for_program<I, S>(program: &str, args: I) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    if is_git_program(OsStr::new(program)) {
        command_with_program(OsStr::new(program), args)
    } else {
        let mut command = Command::new(program);
        command.args(args);
        command
    }
}

pub fn is_git_program(program: &OsStr) -> bool {
    let Some(file_name) = Path::new(program).file_name().and_then(OsStr::to_str) else {
        return false;
    };
    file_name.eq_ignore_ascii_case("git") || file_name.eq_ignore_ascii_case("git.exe")
}

fn harden_command(
    command: &mut Command,
    inherited_environment: impl IntoIterator<Item = (OsString, OsString)>,
) {
    let _timer = crate::test_utils::NativeTestTimer::new("git_harden");
    akra_verification_native::git_command::harden_command(command, inherited_environment);
}
