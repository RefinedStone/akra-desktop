//! Folders to look at when the disk is full. The scan records them once; a query only reads them.
use super::index::StorageIndex;
use crate::domain::storage_analysis::*;
use anyhow::{Result, anyhow, bail};
use rusqlite::{OptionalExtension, params};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

pub(super) fn prepare(db: &StorageIndex) -> Result<()> {
    db.conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cleanup_rebuildable(node INTEGER PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS cleanup_worktrees(node INTEGER PRIMARY KEY,main TEXT NOT NULL);",
    )?;
    Ok(())
}

/// Keeps only the outermost folder: packages inside a build result are not counted twice.
pub(super) fn record_rebuildable(db: &StorageIndex, id: i64) -> Result<()> {
    let mut current = db.parent(id)?;
    while let Some(parent) = current {
        let recorded = db
            .conn
            .query_row(
                "SELECT 1 FROM cleanup_rebuildable WHERE node=?1",
                [parent],
                |row| row.get::<_, u8>(0),
            )
            .optional()?;
        if recorded.is_some() {
            return Ok(());
        }
        current = db.parent(parent)?;
    }
    db.conn
        .execute("INSERT OR IGNORE INTO cleanup_rebuildable VALUES(?1)", [id])?;
    Ok(())
}

pub(super) fn record_worktree(db: &StorageIndex, id: i64, main: &str) -> Result<()> {
    db.conn.execute(
        "INSERT OR REPLACE INTO cleanup_worktrees VALUES(?1,?2)",
        params![id, main],
    )?;
    Ok(())
}

pub(super) fn candidates(db: &StorageIndex, limit: usize) -> Result<StorageCleanup> {
    let recorded: bool = db.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='cleanup_worktrees')",
        [],
        |row| row.get(0),
    )?;
    if !recorded {
        bail!("storage_cleanup_unavailable");
    }
    let snapshot = db.snapshot()?;
    let folders = Folders { db };
    let rebuildable = folders.read("SELECT node,'' AS main FROM cleanup_rebuildable")?;
    let worktrees = folders.read("SELECT node,main FROM cleanup_worktrees")?;
    let rebuildable_ids: HashSet<i64> = rebuildable.iter().map(|folder| folder.id).collect();
    let worktree_ids: HashSet<i64> = worktrees.iter().map(|folder| folder.id).collect();

    let mut rebuildable_total = 0_u64;
    let mut inside_worktrees = 0_u64;
    for folder in &rebuildable {
        rebuildable_total = add(rebuildable_total, folder.bytes)?;
        if folders.is_inside(folder.id, &worktree_ids)? {
            inside_worktrees = add(inside_worktrees, folder.bytes)?;
        }
    }
    let mut worktree_total = 0_u64;
    for folder in &worktrees {
        // A worktree can also be a rebuildable folder, or be inside one. The first group has that size.
        if !rebuildable_ids.contains(&folder.id)
            && !folders.is_inside(folder.id, &rebuildable_ids)?
            && !folders.is_inside(folder.id, &worktree_ids)?
        {
            worktree_total = add(worktree_total, folder.bytes)?;
        }
    }
    let large = folders.large(&snapshot, &rebuildable_ids, &worktree_ids)?;
    let mut large_total = 0_u64;
    for folder in &large {
        large_total = add(large_total, folder.bytes)?;
    }
    Ok(StorageCleanup {
        snapshot_id: snapshot.id,
        revision: snapshot.revision,
        rebuildable: folders.group(rebuildable, rebuildable_total, limit)?,
        worktrees: folders.group(
            worktrees,
            worktree_total.saturating_sub(inside_worktrees),
            limit,
        )?,
        large: folders.group(large, large_total, limit)?,
    })
}

struct Folder {
    id: i64,
    bytes: u64,
    partial: bool,
    main_checkout: Option<String>,
}

struct Folders<'a> {
    db: &'a StorageIndex,
}
impl Folders<'_> {
    fn read(&self, source: &str) -> Result<Vec<Folder>> {
        let mut query = self.db.conn.prepare(&format!(
            "SELECT n.id,n.known,n.unknown,c.main FROM ({source}) c JOIN nodes n ON n.id=c.node"
        ))?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut folders = Vec::new();
        for row in rows {
            let (id, bytes, partial, main) = row?;
            folders.push(Folder {
                id,
                bytes: bytes
                    .parse()
                    .map_err(|_| anyhow!("storage_corrupt_index"))?,
                partial,
                main_checkout: (!main.is_empty()).then_some(main),
            });
        }
        Ok(folders)
    }
    /// True when a folder above this one is in the set.
    fn is_inside(&self, id: i64, outer: &HashSet<i64>) -> Result<bool> {
        let mut current = self.db.parent(id)?;
        while let Some(parent) = current {
            if outer.contains(&parent) {
                return Ok(true);
            }
            current = self.db.parent(parent)?;
        }
        Ok(false)
    }
    fn large(
        &self,
        snapshot: &StorageSnapshot,
        rebuildable: &HashSet<i64>,
        worktrees: &HashSet<i64>,
    ) -> Result<Vec<Folder>> {
        let mut query = StorageQuery {
            snapshot_id: snapshot.id.clone(),
            node_id: snapshot.root_node_id.clone(),
            limit: 100,
            cursor: None,
            sort: StorageSort::AllocatedDesc,
            name_filter: None,
            extension_filter: None,
            recursive: false,
            scope_root_id: None,
        };
        let thresholds = HotspotThresholds::default();
        let (_, smallest, _) = thresholds.values().map_err(|error| anyhow!(error))?;
        let mut folders = Vec::new();
        loop {
            let page = self.db.hotspots(&query, &thresholds)?;
            for hotspot in page.items {
                // The largest comes first. The top level is in the summary at any size.
                if hotspot.node.known_bytes() < smallest && hotspot.role == "folder" {
                    return Ok(folders);
                }
                let id = hotspot
                    .node
                    .id
                    .trim_start_matches('n')
                    .parse::<i64>()
                    .map_err(|_| anyhow!("storage_corrupt_index"))?;
                if hotspot.role != "folder"
                    || id == 1
                    || rebuildable.contains(&id)
                    || worktrees.contains(&id)
                    || self.is_inside(id, rebuildable)?
                    || self.is_inside(id, worktrees)?
                {
                    continue;
                }
                folders.push(Folder {
                    id,
                    bytes: hotspot.node.known_bytes(),
                    partial: hotspot.provisional,
                    main_checkout: None,
                });
            }
            query.cursor = page.next_cursor;
            if query.cursor.is_none() {
                return Ok(folders);
            }
        }
    }
    fn group(
        &self,
        mut folders: Vec<Folder>,
        total: u64,
        limit: usize,
    ) -> Result<StorageCleanupGroup> {
        let total_count = folders.len() as u64;
        let provisional = folders.iter().any(|folder| folder.partial);
        folders.sort_by_key(|folder| (Reverse(folder.bytes), folder.id));
        folders.truncate(limit);
        let mut repositories = HashMap::new();
        let mut items = Vec::with_capacity(folders.len());
        for folder in folders {
            let id = format!("n{}", folder.id);
            items.push(StorageCleanupItem {
                node: self.db.get_node(&id, None)?,
                path: self.db.path(&id)?.to_string_lossy().into_owned(),
                repository: self.repository(folder.id, &mut repositories)?,
                main_checkout: folder.main_checkout,
            });
        }
        Ok(StorageCleanupGroup {
            items,
            total_count,
            total_bytes: total.to_string(),
            provisional,
        })
    }
    fn repository(
        &self,
        id: i64,
        known: &mut HashMap<i64, Option<StorageNode>>,
    ) -> Result<Option<StorageNode>> {
        let mut path = Vec::new();
        let mut current = Some(id);
        let mut found = None;
        while let Some(id) = current {
            if let Some(repository) = known.get(&id) {
                found = repository.clone();
                break;
            }
            path.push(id);
            let node = self.db.get_node(&format!("n{id}"), None)?;
            // This reason is about the whole scan and is on the root only.
            if node
                .protection
                .iter()
                .any(|reason| reason.code != "runtime_candidates_partial")
            {
                found = Some(node);
                break;
            }
            current = self.db.parent(id)?;
        }
        for id in path {
            known.insert(id, found.clone());
        }
        Ok(found)
    }
}

fn add(a: u64, b: u64) -> Result<u64> {
    a.checked_add(b)
        .ok_or_else(|| anyhow!("storage_size_overflow"))
}
