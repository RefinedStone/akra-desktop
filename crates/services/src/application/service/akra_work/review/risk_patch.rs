//! Decide and explain the manual check from the same observation. Neither source lines
//! nor file names are safe to copy into a durable question. A matching word
//! does not establish that an installation script or permission has changed.
use crate::application::port::outbound::github_pull_request_port::GithubChangedFile;
use crate::domain::akra_work::pull_merge::SensitiveChange;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Signal {
    pub category: SensitiveChange,
    pub patch: Option<PatchMatch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatchMatch {
    marker: &'static str,
    location: Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Location {
    Continued,
    Joined,
    Changed,
    Patch,
}

impl PatchMatch {
    pub(in super::super) fn reason(self) -> String {
        let marker = self.marker;
        match self.location {
            Location::Continued => {
                format!(
                    "바뀐 줄과 이어진 선언이나 호출에서 확인이 필요한 표현(`{marker}`)을 찾았습니다"
                )
            }
            Location::Joined => {
                format!("바뀐 줄에서 다른 글자와 이어진 표현(`{marker}`)을 찾았습니다")
            }
            Location::Changed => {
                format!("추가하거나 삭제한 줄에서 확인이 필요한 표현(`{marker}`)을 찾았습니다")
            }
            Location::Patch => {
                format!("변경 내역에서 확인이 필요한 표현(`{marker}`)을 찾았습니다")
            }
        }
    }
}

pub(super) fn first_signal(files: &[GithubChangedFile]) -> Option<Signal> {
    for file in files {
        for path in std::iter::once(&file.path).chain(file.previous_path.iter()) {
            if let Some(category) = super::risk_paths::sensitive_path(path) {
                return Some(Signal {
                    category,
                    patch: None,
                });
            }
        }
        if let Some(patch) = &file.patch
            && let Some(signal) = patch_signal(file, patch)
        {
            return Some(signal);
        }
    }
    None
}

fn patch_signal(file: &GithubChangedFile, patch: &str) -> Option<Signal> {
    let paths = || std::iter::once(&file.path).chain(file.previous_path.iter());
    let source = paths().all(|path| source_file(path));
    let test = source && paths().all(|path| test_file(path));
    // The adapter has already checked the hunk ranges, +/- counts and completeness.
    // Keep scanning unstructured input conservatively. A leading +/- belongs to
    // the diff, so even +++ and --- inside a hunk are changes.
    // Read the before and after sides separately: never connect a removed
    // executable to newly added arguments, or carry context across hunks.
    for side in ['-', '+'] {
        let mut in_hunk = false;
        let mut statement = Statement::default();
        for line in patch.lines() {
            if line.starts_with("@@ -") && line.contains(" @@") {
                in_hunk = true;
                statement = Statement::default();
                continue;
            }
            if !in_hunk {
                if let Some(signal) = line_signal(line, line.starts_with(['+', '-']), false, false)
                {
                    return Some(signal);
                }
            } else if line.starts_with([side, ' '])
                && let Some(signal) = statement.read(line, line.starts_with(side), source, test)
            {
                return Some(signal);
            }
        }
    }
    None
}

// A context line is evidence only when the change is part of the same
// declaration, argument list or method chain. Track only static markers.
#[derive(Default)]
struct Statement {
    changed: bool,
    signal: Option<Signal>,
    manager: Option<&'static str>,
    open: usize,
    continued: bool,
    indent: Option<usize>,
}

impl Statement {
    fn read(&mut self, line: &str, changed: bool, source: bool, test: bool) -> Option<Signal> {
        let body = &line[1..];
        let code = body.trim();
        let indent = body.len() - body.trim_start().len();
        if self.open == 0
            && !self.continued
            && !code.starts_with('.')
            && self.indent.is_none_or(|parent| indent <= parent)
        {
            *self = Self::default();
        }
        self.changed |= changed;
        // An unchanged name still gets the same source/test exceptions.
        let found = line_signal(line, true, source, test).or_else(|| self.package_install(code));
        if let Some(mut signal) = found {
            if changed {
                return Some(signal);
            }
            if let Some(patch) = signal.patch.as_mut() {
                patch.location = Location::Continued;
            }
            self.signal = Some(signal);
        }
        if self.changed && self.signal.is_some() {
            return self.signal;
        }
        if code.ends_with(':') {
            self.indent.get_or_insert(indent);
        }
        self.continued = code.ends_with(['=', '\\']) || code.ends_with("=>");
        // A surrounding function or test block does not join its statements.
        let mut quote = None;
        let mut escaped = false;
        for (i, byte) in code.bytes().enumerate() {
            if quote.is_some() {
                if !escaped && quote == Some(byte) {
                    quote = None;
                }
                escaped = !escaped && byte == b'\\';
                continue;
            }
            match byte {
                b'/' if code[i..].starts_with("//") => break,
                b'"' | b'\'' | b'`' => quote = Some(byte),
                b'(' | b'[' => self.open += 1,
                b'{' if self.open > 0 || code[..i].trim_end().ends_with(['=', ':']) => {
                    self.open += 1
                }
                b')' | b']' | b'}' => self.open = self.open.saturating_sub(1),
                _ => {}
            }
        }
        None
    }

    // The executable, flags, their values and the verb may be spread across
    // several arguments. A new statement forgets the previous executable.
    fn package_install(&mut self, code: &str) -> Option<Signal> {
        let lower = code.to_ascii_lowercase();
        for word in lower.split(|c: char| !name_char(c)) {
            match word {
                "npm" => self.manager = Some("npm"),
                "yarn" => self.manager = Some("yarn"),
                "pnpm" => self.manager = Some("pnpm"),
                "bun" => self.manager = Some("bun"),
                "ci" | "i" | "add" if self.manager.is_some() => {
                    return Some(Signal {
                        category: SensitiveChange::DependencyInstallScripts,
                        patch: Some(PatchMatch {
                            marker: self.manager?,
                            location: Location::Continued,
                        }),
                    });
                }
                _ => {}
            }
        }
        None
    }
}

fn line_signal(line: &str, changed: bool, source: bool, test: bool) -> Option<Signal> {
    // ASCII case folding keeps offsets stable even alongside non-ASCII source.
    let text = line.to_ascii_lowercase();
    use SensitiveChange::*;
    for (reason, markers) in [
        (
            DependencyInstallScripts,
            &[
                "install",
                "prepare",
                "prepublish",
                "node-gyp",
                "child_process",
                "command::new",
                "lifecycle",
            ][..],
        ),
        (
            Secrets,
            &[
                "secret",
                "password",
                "token",
                "credential",
                "private key",
                "api_key",
                "apikey",
            ],
        ),
        (
            Permissions,
            &[
                "permission",
                "chmod",
                "chown",
                "sudo",
                "privilege",
                "authorization",
                "allow_write",
            ],
        ),
        (
            RepositoryRules,
            &["codeowners", "branch protection", "ruleset", "bypass"],
        ),
        (
            CiConfiguration,
            &[
                "github.workflow",
                "github_actions",
                "runs-on:",
                "workflow_dispatch",
            ],
        ),
    ] {
        for &marker in markers {
            if test && changed && matches!(marker, "child_process" | "command::new") {
                continue;
            }
            for (at, _) in text.match_indices(marker) {
                let left = &line[..at];
                let right = &line[at + marker.len()..];
                let joined = left.ends_with(name_char) || right.starts_with(name_char);
                if source && changed && joined && ordinary_function(left, marker, right) {
                    continue;
                }
                let location = match (changed, joined) {
                    (false, _) => Location::Patch,
                    (true, true) => Location::Joined,
                    (true, false) => Location::Changed,
                };
                return Some(Signal {
                    category: reason,
                    patch: Some(PatchMatch { marker, location }),
                });
            }
        }
    }
    None
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

// Only exempt recognizable source names. Arbitrary joined text includes
// postinstall, installDependencies, GITHUB_TOKEN and setPermissions.
fn ordinary_function(left: &str, marker: &str, right: &str) -> bool {
    if !matches!(marker, "install" | "prepare" | "token" | "permission") {
        return false;
    }
    let prefix = left.rsplit(|c| !name_char(c)).next().unwrap_or_default();
    let suffix = right.split(|c| !name_char(c)).next().unwrap_or_default();
    let tail = right[suffix.len()..].trim_start();
    let import = left
        .trim_start_matches(['+', '-', ' '])
        .trim_start()
        .starts_with("import ")
        && tail.starts_with([',', '}']);
    if !tail.starts_with('(') && !import {
        return false;
    }
    match marker {
        "install" | "prepare" if prefix.is_empty() => {
            let words = suffix.to_ascii_lowercase();
            [
                "surface", "view", "panel", "widget", "listener", "handler", "button", "menu",
                "toolbar", "shortcut", "layout", "dialog", "tooltip", "renderer", "editor",
            ]
            .iter()
            .any(|ending| words.ends_with(ending))
                || (marker == "prepare"
                    && matches!(
                        words.as_str(),
                        "state" | "draft" | "input" | "_state" | "_draft" | "_input"
                    ))
        }
        "token" => matches!(
            (prefix, suffix),
            ("", "ize" | "Count" | "_count") | ("count" | "count_", "s")
        ),
        "permission" => matches!((prefix, suffix), ("", "Label" | "_label")),
        _ => false,
    }
}

fn source_file(path: &str) -> bool {
    matches!(
        path.rsplit_once('.').map(|(_, ext)| ext),
        Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "tsx" | "jsx" | "rs" | "py")
    )
}

fn test_file(path: &str) -> bool {
    path.starts_with("tests/")
        || path.starts_with("test/")
        || path.starts_with("desktop/test/")
        || path
            .rsplit_once('.')
            .is_some_and(|(stem, _)| stem.ends_with(".test") || stem.ends_with(".spec"))
}
