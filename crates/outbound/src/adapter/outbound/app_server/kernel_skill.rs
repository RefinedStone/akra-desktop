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

/// Keeps `<root>/<name>/SKILL.md` equal to `text` and returns the path of that file.
pub(super) fn install(root: &Path, name: &str, text: &str) -> Result<PathBuf> {
    let directory = root.join(name);
    let path = directory.join("SKILL.md");
    if !std::fs::read_to_string(&path).is_ok_and(|current| current == text) {
        crate::private_directory::ensure_private_directory(&directory)?;
        std::fs::write(&path, text)
            .with_context(|| format!("failed to write `{}`", path.display()))?;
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
}
