//! 저장 공간 화면에 보내는 글이다 (plan 60 §4.3).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::StorageEvidence;
use crate::domain::kernel_text::kernel_texts;

kernel_texts! {
    /// 지우기 전에 볼 점의 근거이다. `{}` 는 값의 자리이다.
    pub enum StorageEvidenceCode {
        ContentsNotCompared => "The contents of the files are not compared. The stat data, the index, and the ignore rules of the repository do not show whether the contents are the same, which global exclude rules apply, or whether a deletion is safe.",
        GitLocks => "Git operation lock paths: {}. Akra did not read the locks or find their processes. Another operation can be in progress.",
        GitLocksPartly => "Akra could not check some Git lock paths. This does not mean that there is no lock or that a lock is not in use.",
        StatUnread => "Akra could not read the stat fields of the Git index, or the index is larger than the limit or has an unsupported format. The contents of the work files were not compared.",
        StatChecked => "Tracked files with metadata compared to the index: {}. The contents were not compared. The same stat data does not prove that the contents are the same or that a deletion is safe.",
        StatDiffers => "Tracked paths with differences to check: {}. Missing: {}, size: {}, file type or execute permission: {}, modification or creation time: {}. One path can have more than one difference. A stat difference does not prove that the contents changed.",
        StatNotCompared => "Tracked paths with metadata that could not be compared: {}. Possible causes: an external or changed parent folder, a link or placeholder, no access, a special index entry, or the check limit. The protection reasons that were found stay.",
        IgnoreApplied => "Untracked candidates that the .gitignore and info/exclude rules of the repository exclude: {}. The global exclude file of the user was not read. This is not a full Git status.",
        UntrackedLeft => "Files outside the index after the ignore rules of the repository: {}. The global exclude file and the files added after the scan were not checked, so look at these files.",
        IgnoreNotVerified => "Akra could not verify the ignore rules of the repository. Check for an exclude setting outside the scan, a read failure, a change, a link, a placeholder, or the check limit. The paths outside the index can include ignored files.",
        RuntimeTimeLimit => "Akra did not check the state of some hosts, because the time limit was reached.",
        RuntimeSwitching => "The state is not known while the host changes.",
        RuntimeNoAnswer => "The existing host did not answer.",
        RuntimeWorking => "A run, an approval, or follow-up work is in progress in this worktree.",
        RuntimeSlot => "State of the Akra slot: {}. This alone does not show whether the slot is released.",
        RuntimeThreadRuns => "A conversation of the same repository is running. Check which worktree it uses.",
        RuntimeObserved => "Akra checked the state of the existing host. This does not mean that a deletion is safe.",
    }
}

kernel_texts! {
    /// AI 에게 공유하는 내용과 공유하지 않는 내용이다.
    pub enum StorageSharedField {
        Names => "The names and node IDs of the selected folder and the items in it",
        Sizes => "The checked allocated size, the logical size, and the share of the direct parent folder",
        Issues => "The reason codes for partly checked and missing items",
        Protection => "The protection reason codes of worktrees and the classification",
        NoOuterFolders => "Not included: the path above the shared folder and its share of the parent folder",
        NoContents => "Not included: the contents of files and absolute paths",
        SentTextStays => "Text that was already sent in the conversation stays after you stop the sharing",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct StorageEvidenceText {
    pub code: StorageEvidenceCode,
    pub values: Vec<String>,
}

/// 분석 결과는 파일에 남는다. 이후 버전이 적은 모르는 code 는 버리고 `detail` 을 보인다. 그래야 결과 전체를 읽는다.
pub(super) fn known_text<'de, D: serde::Deserializer<'de>>(
    stored: D,
) -> Result<Option<StorageEvidenceText>, D::Error> {
    let stored = serde_json::Value::deserialize(stored)?;
    Ok(serde_json::from_value(stored).ok())
}

impl StorageEvidence {
    /// 근거를 영어로 적고, 화면이 자기 말로 옮길 code 와 값을 더한다.
    pub fn coded(
        reason: &str,
        code: StorageEvidenceCode,
        values: &[&dyn std::fmt::Display],
        observed_at: String,
    ) -> Self {
        let values: Vec<String> = values.iter().map(ToString::to_string).collect();
        let mut parts = code.english().split("{}");
        let mut detail = parts.next().unwrap_or_default().to_owned();
        for (value, part) in values.iter().zip(parts) {
            detail.push_str(value);
            detail.push_str(part);
        }
        Self {
            code: reason.into(),
            detail,
            text: Some(StorageEvidenceText { code, values }),
            observed_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_has_english_with_its_values_and_the_same_values_for_the_screen() {
        let evidence = StorageEvidence::coded(
            "worktree_stat_changes",
            StorageEvidenceCode::StatDiffers,
            &[&5, &1, &2, &0, &3],
            "2026-12-28T00:00:00Z".into(),
        );
        assert!(evidence.detail.starts_with(
            "Tracked paths with differences to check: 5. Missing: 1, size: 2, file type or execute permission: 0, modification or creation time: 3."
        ));
        assert_eq!(evidence.text.unwrap().values, ["5", "1", "2", "0", "3"]);
    }

    #[test]
    fn evidence_with_a_code_of_a_newer_version_keeps_its_detail() {
        let stored = r#"{"code":"branch","detail":"main","text":{"code":"from_a_newer_version","values":[]},"observed_at":""}"#;
        let evidence: StorageEvidence = serde_json::from_str(stored).unwrap();
        assert_eq!((evidence.detail.as_str(), evidence.text), ("main", None));

        let slot =
            StorageEvidence::coded("a", StorageEvidenceCode::RuntimeSlot, &[&"x"], "".into());
        let read: StorageEvidence =
            serde_json::from_value(serde_json::to_value(&slot).unwrap()).unwrap();
        assert_eq!(read, slot);
    }

    #[test]
    fn evidence_of_an_older_scan_has_no_code() {
        let stored = r#"{"code":"runtime_observed","detail":"옛 근거","observed_at":""}"#;
        let evidence: StorageEvidence = serde_json::from_str(stored).unwrap();
        assert_eq!(evidence.text, None);
        assert_eq!(serde_json::to_string(&evidence).unwrap(), stored);
    }
}
