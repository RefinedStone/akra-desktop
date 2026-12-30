//! Name the evidence for the existing manual check. Neither source lines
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
    Context,
    Identifier,
    TestProcess,
    Changed,
    Patch,
}

impl PatchMatch {
    pub(in super::super) fn reason(self) -> String {
        let marker = self.marker;
        match self.location {
            Location::Context => {
                format!("바뀐 줄 주변의 문맥에서 확인이 필요한 표현(`{marker}`)을 찾았습니다")
            }
            Location::Identifier => {
                format!("바뀐 줄에서 확인이 필요한 표현(`{marker}`)이 이름 일부로 쓰였습니다")
            }
            Location::TestProcess => {
                format!("시험 코드에서 외부 프로세스 관련 표현(`{marker}`)을 찾았습니다")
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

// Report the same first match used for the decision. The kind of line is
// descriptive only. Even context, identifiers and test code require a person.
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
        let Some(patch) = &file.patch else {
            continue;
        };
        let text = patch.to_lowercase();
        if let Some((category, marker)) = first_marker(&text) {
            return Some(Signal {
                category,
                patch: Some(PatchMatch {
                    marker,
                    location: location(&file.path, &text, marker),
                }),
            });
        }
    }
    None
}

fn first_marker(text: &str) -> Option<(SensitiveChange, &'static str)> {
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
        if let Some(&marker) = markers.iter().find(|m| text.contains(**m)) {
            return Some((reason, marker));
        }
    }
    None
}

fn location(path: &str, patch: &str, marker: &str) -> Location {
    let within_name = |c: char| c.is_alphanumeric() || c == '_';
    let mut context = false;
    let mut identifier = false;
    let mut in_hunk = false;
    for line in patch.lines() {
        in_hunk |= line.starts_with("@@ ");
        if !line.contains(marker) {
            continue;
        }
        if in_hunk && (line.starts_with(' ') || line.starts_with("@@ ")) {
            context = true;
            continue;
        }
        if !line.starts_with(['+', '-']) {
            return Location::Patch;
        }
        if line.match_indices(marker).all(|(at, _)| {
            line[..at].ends_with(within_name) || line[at + marker.len()..].starts_with(within_name)
        }) {
            identifier = true;
            continue;
        }
        let testing = path.starts_with("tests/")
            || path.starts_with("test/")
            || path.starts_with("desktop/test/")
            || path.contains(".test.")
            || path.contains(".spec.");
        if testing && matches!(marker, "child_process" | "command::new") {
            return Location::TestProcess;
        }
        return Location::Changed;
    }
    if identifier {
        Location::Identifier
    } else if context {
        Location::Context
    } else {
        Location::Patch
    }
}
