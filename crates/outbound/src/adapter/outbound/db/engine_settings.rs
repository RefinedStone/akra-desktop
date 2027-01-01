//! Private Gateway-owned settings. Invalid or unreadable state never grants delegation.
use std::path::PathBuf;

use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::domain::akra_work::engine::EngineSettings;
use crate::private_sqlite::{self, DatabaseFiles, Synchronous};

const FILES: DatabaseFiles = DatabaseFiles::new(
    "engine-settings.db",
    "engine-settings.db-journal",
    "engine-settings.db-wal",
    "engine-settings.db-shm",
);
const MAX_BYTES: usize = 16 * 1024;

pub struct SqliteEngineSettingsStore {
    root: PathBuf,
}

impl SqliteEngineSettingsStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn read(&self) -> anyhow::Result<Option<EngineSettings>> {
        let Some(mut database) =
            private_sqlite::open_existing(&self.root, FILES, Synchronous::Full)?
        else {
            return Ok(None);
        };
        let (conn, guard) = database.parts();
        let payload: String = conn.query_row("SELECT payload FROM engine_settings WHERE slot=1 AND length(CAST(payload AS BLOB))<=?1", [MAX_BYTES], |row| row.get(0))?;
        guard.verify_identity()?;
        let settings: EngineSettings = serde_json::from_str(&payload)?;
        anyhow::ensure!(settings.valid(), "invalid engine settings");
        Ok(Some(settings))
    }
}

impl EngineSettingsPort for SqliteEngineSettingsStore {
    fn load(&self) -> EngineSettings {
        self.try_load().unwrap_or_else(|error| {
            tracing::warn!(%error, "the engine settings are unreadable; nothing is delegated");
            EngineSettings {
                on: Vec::new(),
                ..EngineSettings::default()
            }
        })
    }

    fn try_load(&self) -> anyhow::Result<EngineSettings> {
        Ok(self.read()?.unwrap_or_default())
    }

    fn save(&self, settings: &EngineSettings) -> anyhow::Result<()> {
        anyhow::ensure!(settings.valid(), "invalid engine settings");
        let payload = serde_json::to_string(settings)?;
        anyhow::ensure!(payload.len() <= MAX_BYTES, "engine settings too large");
        let mut database =
            private_sqlite::open_or_create_strict(&self.root, FILES, Synchronous::Full)?;
        let (conn, guard) = database.parts();
        let tx = conn.transaction()?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS engine_settings(slot INTEGER PRIMARY KEY CHECK(slot=1), payload TEXT NOT NULL);")?;
        tx.execute("INSERT INTO engine_settings VALUES(1,?1) ON CONFLICT(slot) DO UPDATE SET payload=excluded.payload", [payload])?;
        guard.verify_identity()?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::akra_work::engine::Engine;

    #[test]
    fn restart_and_corruption_fail_closed() {
        let root = crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-engines-{:032x}", rand::random::<u128>()));
        let store = SqliteEngineSettingsStore::new(root.clone());
        assert_eq!(store.load(), EngineSettings::default());
        assert!(!root.exists());
        let settings = EngineSettings {
            on: vec![Engine::Dot],
            dot_id: Some("chosen".into()),
            plan: None,
            stages: [(
                crate::domain::akra_work::attempt::Role::Review,
                crate::domain::akra_work::engine::ModelChoice {
                    model: "chosen-model".into(),
                    effort: "chosen-effort".into(),
                },
            )]
            .into(),
        };
        store.save(&settings).unwrap();
        assert_eq!(
            SqliteEngineSettingsStore::new(root.clone()).load(),
            settings
        );
        for bad in [
            "{",
            r#"{"on":["dot"],"dotId":null,"plan":null}"#,
            r#"{"on":["claude"],"dotId":"d","plan":null}"#,
        ] {
            let mut db = private_sqlite::open_existing(&root, FILES, Synchronous::Full)
                .unwrap()
                .unwrap();
            let (conn, _) = db.parts();
            conn.execute("UPDATE engine_settings SET payload=?1 WHERE slot=1", [bad])
                .unwrap();
            drop(db);
            assert!(store.load().on.is_empty() && store.try_load().is_err());
        }
        std::fs::write(root.join("engine-settings.db"), b"corrupt").unwrap();
        assert!(store.load().on.is_empty() && store.try_load().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
