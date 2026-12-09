use std::io;
use std::path::{Component, Path};

use super::no_replace_rename::publish_no_replace;

pub(crate) fn publish_chat_home_entry(from: &Path, to: &Path) -> io::Result<()> {
    let directory = migration_entry(from, to).ok_or(io::ErrorKind::InvalidInput)?;
    let source = from.symlink_metadata()?.file_type();
    if (directory && !source.is_dir()) || (!directory && !source.is_file()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    publish_no_replace(from, to)
}

// Only publish the three sibling entries created by the Desktop transaction.
fn migration_entry(from: &Path, to: &Path) -> Option<bool> {
    let parent = to.parent()?;
    if !from.is_absolute()
        || from.parent()? != parent
        || parent.components().any(|part| part == Component::ParentDir)
    {
        return None;
    }
    let source = from.file_name()?.to_str()?;
    let parent_name = parent.file_name()?.to_str()?;
    match to.file_name()?.to_str()? {
        "chat-jobs-v1" if parent_name == "chat-host" => {
            uuid(source.strip_prefix("chat-jobs-v1.staging-")?).then_some(true)
        }
        "migration-v1.json" if parent_name == "chat-host" => {
            uuid(source.strip_prefix(".migration-v1.json-")?).then_some(false)
        }
        ".akra-migration.json" if parent.parent()?.file_name()?.to_str()? == "chat-host" => {
            let transaction = parent_name.strip_prefix("chat-jobs-v1.staging-")?;
            (uuid(transaction) && source.strip_prefix('.')? == transaction).then_some(false)
        }
        _ => None,
    }
}

fn uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')
            }
        })
}

#[cfg(test)]
mod tests {
    use super::publish_chat_home_entry as run;
    use crate::test_utils::platform_safe_temp_dir;
    use std::path::PathBuf;
    use std::{fs, io};

    fn fixture_root() -> PathBuf {
        let path =
            platform_safe_temp_dir().join(format!("akra-chat-migration-{}", rand::random::<u64>()));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn publishes_a_staging_directory_and_refuses_to_replace_one() {
        let root = fixture_root();
        let home = root.join("chat-host");
        let from = home.join("chat-jobs-v1.staging-73e516b2-af33-4f20-8a1f-1218fb209341");
        let to = home.join("chat-jobs-v1");
        fs::create_dir_all(&from).unwrap();
        fs::create_dir(&to).unwrap();
        assert!(run(&from, &to).is_err());
        assert!(from.is_dir());
        assert!(to.is_dir());
        fs::remove_dir(&to).unwrap();
        run(&from, &to).unwrap();
        assert!(!from.exists());
        assert!(to.is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn publishes_a_synced_marker_and_preserves_an_existing_marker() {
        let root = fixture_root();
        let home = root.join("chat-host");
        fs::create_dir(&home).unwrap();
        let from = home.join(".migration-v1.json-73e516b2-af33-4f20-8a1f-1218fb209341");
        let to = home.join("migration-v1.json");
        fs::write(&from, "new").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&from)
            .unwrap()
            .sync_all()
            .unwrap();
        fs::write(&to, "existing").unwrap();
        assert!(run(&from, &to).is_err());
        assert_eq!(fs::read_to_string(&to).unwrap(), "existing");
        assert_eq!(fs::read_to_string(&from).unwrap(), "new");
        fs::remove_file(&to).unwrap();
        run(&from, &to).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
        assert_eq!(
            run(&to, &home.join("unrelated")).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        fs::remove_dir_all(root).unwrap();
    }
}
