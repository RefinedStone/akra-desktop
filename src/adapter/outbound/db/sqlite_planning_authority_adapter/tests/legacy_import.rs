//! #2588: explicit import of the published v1.3.5 authority keeps the source byte-identical.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use super::super::SqlitePlanningAuthorityAdapter;
use super::super::workspace_paths::legacy_diagnosis::PlanningLegacyNamespaceAdapter;
use crate::application::port::outbound::planning_legacy_namespace_port::{
    PlanningLegacyImportResponse, PlanningLegacyNamespacePort,
};
use crate::domain::planning::PlanningAuthorityLocation;

struct LegacyCheckout {
    root: PathBuf,
    workspace: PathBuf,
    legacy: PathBuf,
    location: PlanningAuthorityLocation,
}

impl LegacyCheckout {
    /// A Git checkout whose released v1.3.5 namespace holds the genuine two-task v5 fixture.
    fn new(label: &str, bound_root: Option<&str>) -> Self {
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-legacy-import-{label}-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let workspace = root.join("checkout");
        fs::create_dir_all(&workspace).expect("checkout");
        let output = crate::test_utils::git_command()
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(&workspace)
            .output()
            .expect("git init starts");
        assert!(output.status.success(), "{output:?}");
        // Independent reproduction of the v1.3.5 namespace: unsanitized basename and FNV-1a hash.
        let canonical = fs::canonicalize(&workspace).expect("canonical checkout");
        let hash = canonical
            .to_string_lossy()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let legacy = SqlitePlanningAuthorityAdapter::authority_home_root()
            .expect("test profile")
            .join("projects")
            .join(format!("checkout-{:012x}", hash >> 16));
        fs::create_dir_all(legacy.join("runtime")).expect("legacy namespace");
        // The occupied legacy path makes the current incarnation choose its own namespace.
        let location = SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(
            workspace.to_str().expect("UTF-8 checkout"),
        )
        .expect("current location");
        assert!(!Path::new(&location.runtime_dir).starts_with(&legacy));
        let connection =
            Connection::open(legacy.join("runtime/planning-authority.db")).expect("legacy store");
        connection
            .execute_batch(include_str!("published_v5.sql"))
            .expect("genuine published schema and synthetic rows");
        let bound = bound_root.unwrap_or(&location.canonical_repo_root);
        for key in ["canonical_repo_root", "workspace_root"] {
            connection
                .execute(
                    "UPDATE authority_metadata SET value = ?1 WHERE key = ?2",
                    params![bound, key],
                )
                .expect("bind the legacy store");
        }
        Self {
            root,
            workspace,
            legacy,
            location,
        }
    }

    fn legacy_store(&self) -> PathBuf {
        self.legacy.join("runtime/planning-authority.db")
    }

    fn import(&self) -> anyhow::Result<PlanningLegacyImportResponse> {
        PlanningLegacyNamespaceAdapter.import(&self.workspace, &self.legacy)
    }

    fn runtime_entries(&self) -> Vec<String> {
        let mut names = fs::read_dir(&self.location.runtime_dir)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for LegacyCheckout {
    fn drop(&mut self) {
        let project = Path::new(&self.location.runtime_dir)
            .parent()
            .map(Path::to_path_buf);
        for path in [Some(self.legacy.clone()), project, Some(self.root.clone())]
            .into_iter()
            .flatten()
        {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn task_ids(path: &str) -> Vec<String> {
    Connection::open(path)
        .expect("store")
        .prepare("SELECT task_id FROM planning_tasks ORDER BY task_id")
        .expect("task query")
        .query_map([], |row| row.get(0))
        .expect("task rows")
        .collect::<rusqlite::Result<_>>()
        .expect("task ids")
}

#[test]
fn import_copies_the_published_store_once_and_never_writes_the_source() {
    let checkout = LegacyCheckout::new("copy", None);
    let before = fs::read(checkout.legacy_store()).expect("legacy bytes");

    let imported = checkout.import().expect("explicit import");
    let PlanningLegacyImportResponse::Imported {
        destination,
        task_count,
        set_aside,
    } = imported
    else {
        panic!("first import must copy: {imported:?}");
    };
    assert_eq!(task_count, 2);
    assert_eq!(set_aside, None);
    assert_eq!(
        destination,
        PathBuf::from(&checkout.location.authority_store_path)
    );
    assert_eq!(
        task_ids(&checkout.location.authority_store_path),
        vec![
            "task-worker-20261127T205920Z-af05a4c04a1c",
            "task-worker-20261127T205948Z-55522956acfc"
        ]
    );
    // Only the published store remains; the temporary copy is gone.
    assert_eq!(checkout.runtime_entries(), vec!["planning-authority.db"]);

    assert!(matches!(
        checkout.import().expect("rerun"),
        PlanningLegacyImportResponse::AlreadyImported { .. }
    ));
    assert_eq!(fs::read(checkout.legacy_store()).unwrap(), before);
}

#[test]
fn import_sets_an_empty_store_aside_and_refuses_a_store_with_tasks() {
    let checkout = LegacyCheckout::new("existing", None);
    // A new version that opened the repository once leaves a store without planning tasks.
    super::super::open_authority_connection(&checkout.location).expect("empty current store");

    let PlanningLegacyImportResponse::Imported { set_aside, .. } =
        checkout.import().expect("import over an empty store")
    else {
        panic!("an empty store does not block the import");
    };
    let set_aside = set_aside.expect("the empty store is kept");
    assert!(set_aside.is_file());
    assert_eq!(task_ids(&set_aside.display().to_string()).len(), 0);

    // Simulate a different legacy source: the imported tasks now block any second copy.
    Connection::open(&checkout.location.authority_store_path)
        .unwrap()
        .execute(
            "DELETE FROM authority_metadata WHERE key = 'legacy_import_source'",
            [],
        )
        .unwrap();
    let before = fs::read(&checkout.location.authority_store_path).unwrap();
    let refused = checkout.import().expect_err("tasks are never merged");
    assert!(
        refused.to_string().contains("이미 작업이 있습니다"),
        "{refused}"
    );
    assert_eq!(
        fs::read(&checkout.location.authority_store_path).unwrap(),
        before
    );
}

#[test]
fn import_of_a_store_bound_to_another_checkout_changes_nothing() {
    let checkout = LegacyCheckout::new("foreign", Some("/somewhere/else"));
    let before = fs::read(checkout.legacy_store()).expect("legacy bytes");

    let refused = checkout.import().expect_err("foreign binding");
    assert!(
        format!("{refused:#}").contains("different canonical repository"),
        "{refused:#}"
    );
    assert_eq!(fs::read(checkout.legacy_store()).unwrap(), before);
    assert!(!Path::new(&checkout.location.authority_store_path).exists());
    assert!(
        checkout.runtime_entries().is_empty(),
        "{:?}",
        checkout.runtime_entries()
    );
}

#[test]
fn import_requires_the_diagnosed_source_path() {
    let checkout = LegacyCheckout::new("source", None);
    let refused = PlanningLegacyNamespaceAdapter
        .import(&checkout.workspace, &checkout.root)
        .expect_err("another path");
    assert!(refused.to_string().contains("--source"), "{refused}");
    assert!(!Path::new(&checkout.location.authority_store_path).exists());
}

#[test]
fn a_refused_import_does_not_migrate_an_older_current_store() {
    let checkout = LegacyCheckout::new("older-current", None);
    // The current store is still the published schema 5 with tasks; only a later normal open migrates it.
    fs::create_dir_all(&checkout.location.runtime_dir).unwrap();
    fs::copy(
        checkout.legacy_store(),
        &checkout.location.authority_store_path,
    )
    .unwrap();
    let before = fs::read(&checkout.location.authority_store_path).unwrap();

    let refused = checkout.import().expect_err("tasks are never merged");

    assert!(
        refused.to_string().contains("이미 작업이 있습니다"),
        "{refused}"
    );
    assert_eq!(
        fs::read(&checkout.location.authority_store_path).unwrap(),
        before
    );
}
