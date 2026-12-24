//! Installs the generated kernel CLI skill independently of MCP server registration.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const SKILL_TEXT: &str =
    include_str!("../../../../../../assets/app-server/hub-skills/akra-kernel/SKILL.md");

pub(super) fn agent_skill_root() -> Result<PathBuf> {
    let root = crate::runtime_roots::akra_home()?.join("kernel-skills");
    install(&root, "akra-kernel", SKILL_TEXT)?;
    Ok(root)
}

/// Keeps `<root>/<name>/SKILL.md` equal to `text` and returns the path of that file. Workers install at the
/// same time, so a reader gets the old or the new complete text, never a part of it.
pub(super) fn install(root: &Path, name: &str, text: &str) -> Result<PathBuf> {
    let directory = root.join(name);
    let path = directory.join("SKILL.md");
    let installed = || std::fs::read_to_string(&path).is_ok_and(|current| current == text);
    if !installed() {
        crate::private_directory::ensure_private_directory(&directory)?;
        let next = directory.join(format!("SKILL-{:032x}.tmp", rand::random::<u128>()));
        let written = std::fs::write(&next, text).and_then(|()| std::fs::rename(&next, &path));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&next);
            // Windows can refuse the rename while another worker installs the same text.
            if !installed() {
                return Err(error).with_context(|| format!("failed to write `{}`", path.display()));
            }
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_kernel_skill_without_mcp_servers() {
        let root = std::env::temp_dir().join(format!("akra-kernel-skill-{}", std::process::id()));
        let path = install(&root, "akra-kernel", SKILL_TEXT).unwrap();
        assert_eq!(path, root.join("akra-kernel").join("SKILL.md"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), SKILL_TEXT);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workers_that_install_at_the_same_time_read_only_complete_text() {
        let root = std::env::temp_dir().join(format!("akra-skill-race-{}", std::process::id()));
        let text = "line\n".repeat(20_000);
        for _ in 0..20 {
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        let path = install(&root, "skill", &text).unwrap();
                        assert!(std::fs::read_to_string(path).unwrap() == text);
                    });
                }
            });
            assert_eq!(std::fs::read_dir(root.join("skill")).unwrap().count(), 1);
            std::fs::remove_file(root.join("skill").join("SKILL.md")).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
