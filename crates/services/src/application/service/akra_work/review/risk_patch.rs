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
    Joined,
    Changed,
    Patch,
}

impl PatchMatch {
    pub(in super::super) fn reason(self) -> String {
        let marker = self.marker;
        match self.location {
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
    let mut in_hunk = false;
    let mut manager = None;
    for line in patch.lines() {
        if line.starts_with("@@ -") && line.contains(" @@") {
            in_hunk = true;
            continue;
        }
        if in_hunk && line.starts_with(' ') {
            continue;
        }
        let changed = line.starts_with(['+', '-']);
        if changed && let Some(marker) = package_install(line, &mut manager) {
            return Some(Signal {
                category: SensitiveChange::DependencyInstallScripts,
                patch: Some(PatchMatch {
                    marker,
                    location: Location::Changed,
                }),
            });
        }
        if let Some(signal) = line_signal(line, changed, source && in_hunk, test && in_hunk) {
            return Some(signal);
        }
    }
    None
}

// A test helper can pass the executable and arguments separately, including
// across added lines. Keep installation shortcuts gated even there.
fn package_install(line: &str, manager: &mut Option<&'static str>) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    for word in lower
        .split(|c: char| !name_char(c))
        .filter(|word| !word.is_empty())
    {
        if matches!(word, "arg" | "args") {
            continue;
        }
        if manager.is_some() && matches!(word, "ci" | "i" | "add") {
            return *manager;
        }
        *manager = match word {
            "npm" => Some("npm"),
            "yarn" => Some("yarn"),
            "pnpm" => Some("pnpm"),
            "bun" => Some("bun"),
            _ => None,
        };
    }
    None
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
        .trim_start_matches(['+', '-'])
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
