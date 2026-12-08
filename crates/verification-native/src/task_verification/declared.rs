//! Repository declarations provide literal inputs to fixed Git commands on a frozen tree,
//! or name one trusted native program that runs on a private copy of that tree.
use super::context::PrivateGitContext;
use super::environment::digest;
use super::{Reason, TaskVerificationExecutionManifest, TaskVerificationRecipe};
use akra_native::trusted_executable::PinnedNativeExecutable;
use akra_verification::verification::valid_program_name;
use serde::{Deserialize, de::DeserializeOwned};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

mod consent;
pub(super) use consent::confirm;
pub(crate) use consent::confirm_text;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grep {
    path: String,
    literal: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    actual: String,
    expected: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    program: String,
    args: Vec<String>,
}

const MAX_PROGRAM_ARGUMENTS: usize = 32;

pub(super) struct DeclaredCommand {
    version: &'static str,
    pub(super) arguments: Vec<String>,
    /// Set only for `RepoDeclaredCommandV1`; otherwise the pinned Git runs the arguments.
    pub(super) program: Option<PinnedNativeExecutable>,
    pub(super) program_name: Option<String>,
}

struct Source<'a> {
    context: &'a mut PrivateGitContext,
    binary: &'a PinnedNativeExecutable,
    tree: &'a str,
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl Source<'_> {
    fn read(&mut self, arguments: &[&str], limit: usize) -> Result<Vec<u8>, Reason> {
        self.context
            .output(self.binary, arguments, limit, self.deadline, self.cancelled)
            .map(|output| output.stdout)
            .map_err(|_| Reason::InvalidInput)
    }

    fn declaration<T: DeserializeOwned>(&mut self, name: &str) -> Result<T, Reason> {
        let object = format!("{}:.akra/{name}", self.tree);
        serde_json::from_slice(&self.read(&["cat-file", "blob", &object], 2048)?)
            .map_err(|_| Reason::InvalidInput)
    }

    fn regular_blob(&mut self, path: &str) -> Result<String, Reason> {
        if path.len() > 256
            || path.split('/').any(|part| {
                matches!(part, "" | "." | "..")
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        {
            return Err(Reason::InvalidInput);
        }
        let entry = self.read(&["ls-tree", "-z", self.tree, "--", path], 512)?;
        if !entry.starts_with(b"100644 blob ") && !entry.starts_with(b"100755 blob ") {
            return Err(Reason::InvalidInput);
        }
        let object = format!("{}:{path}", self.tree);
        let bytes = self.read(&["cat-file", "-s", &object], 128)?;
        let length = super::context::text_line(&bytes)
            .map_err(|_| Reason::InvalidInput)?
            .parse::<usize>()
            .map_err(|_| Reason::InvalidInput)?;
        if length > super::environment::MAX_BLOB_BYTES {
            return Err(Reason::InvalidInput);
        }
        Ok(object)
    }
}

impl DeclaredCommand {
    pub(super) fn read(
        recipe: TaskVerificationRecipe,
        workspace: &Path,
        context: &mut PrivateGitContext,
        binary: &PinnedNativeExecutable,
        tree: &str,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Self>, Reason> {
        let mut source = Source {
            context,
            binary,
            tree,
            deadline,
            cancelled,
        };
        let (version, arguments) = match recipe {
            TaskVerificationRecipe::GitDiffCheckV1 => return Ok(None),
            TaskVerificationRecipe::RepoGitGrepV1 => {
                let grep: Grep = source.declaration("verify-grep.json")?;
                source.regular_blob(&grep.path)?;
                if grep.literal.trim().is_empty()
                    || grep.literal.len() > 256
                    || !grep
                        .literal
                        .bytes()
                        .all(|b| b.is_ascii_graphic() || b == b' ')
                {
                    return Err(Reason::InvalidInput);
                }
                (
                    "repo-git-grep-v1",
                    [
                        "grep",
                        "--quiet",
                        "--no-textconv",
                        "--fixed-strings",
                        "-e",
                        &grep.literal,
                        tree,
                        "--",
                        &grep.path,
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                )
            }
            TaskVerificationRecipe::RepoSnapshotTestV1 => {
                let test: Snapshot = source.declaration("verify-snapshot.json")?;
                if test.actual == test.expected {
                    return Err(Reason::InvalidInput);
                }
                let actual = source.regular_blob(&test.actual)?;
                let expected = source.regular_blob(&test.expected)?;
                (
                    "repo-snapshot-test-v1",
                    [
                        "diff",
                        "--quiet",
                        "--no-ext-diff",
                        "--no-textconv",
                        &expected,
                        &actual,
                        "--",
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                )
            }
            TaskVerificationRecipe::RepoDeclaredCommandV1 => {
                let declared: Program = source.declaration("verify-command.json")?;
                let program = declared_program(&declared, workspace)?;
                source
                    .context
                    .materialize(binary, tree, deadline, cancelled)
                    .map_err(|_| Reason::InvalidInput)?;
                return Ok(Some(Self {
                    version: "repo-declared-command-v1",
                    arguments: declared.args,
                    program: Some(program),
                    program_name: Some(declared.program),
                }));
            }
        };
        Ok(Some(Self {
            version,
            arguments,
            program: None,
            program_name: None,
        }))
    }

    pub(super) fn program_sha256(&self) -> Option<String> {
        self.program.as_ref().map(|program| program.sha256().into())
    }

    pub(super) fn fingerprint(&self, binary: &PinnedNativeExecutable) -> Result<String, Reason> {
        let bytes = match &self.program {
            None => serde_json::to_vec(&(self.version, binary.sha256(), &self.arguments)),
            Some(program) => serde_json::to_vec(&(
                self.version,
                binary.sha256(),
                program.path().to_str().ok_or(Reason::InvalidInput)?,
                program.sha256(),
                &self.arguments,
                super::environment::PROGRAM_ENVIRONMENT_LAYOUT,
                super::environment::PROGRAM_DEADLINE_SECONDS,
            )),
        }
        .map_err(|_| Reason::InvalidInput)?;
        Ok(digest(&bytes))
    }
}

/// The declaration names a program, never a path: the host resolves it from its own PATH,
/// and the trusted-executable policy rejects repository-controlled, script or writable files.
fn declared_program(
    declared: &Program,
    workspace: &Path,
) -> Result<PinnedNativeExecutable, Reason> {
    if !valid_program_name(&declared.program)
        || declared.args.len() > MAX_PROGRAM_ARGUMENTS
        || declared.args.iter().any(|argument| {
            argument.is_empty()
                || argument.len() > 256
                || !argument.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        })
    {
        return Err(Reason::InvalidInput);
    }
    pin_program(&declared.program, workspace)
}

/// Resolves a validated program name on the host PATH. Queries reuse this to detect a change.
pub(super) fn pin_program(name: &str, context: &Path) -> Result<PinnedNativeExecutable, Reason> {
    if !valid_program_name(name) {
        return Err(Reason::InvalidInput);
    }
    let path = akra_native::trusted_executable::resolve_native_from_current_path(name, context)
        .map_err(|_| Reason::Unavailable)?;
    PinnedNativeExecutable::inspect(&path, context).map_err(|_| Reason::Unavailable)
}
