//! The remote proof is tied to the exact local watch row, not a later grant.
use super::*;

pub(in crate::application::service::akra_work) fn is_repair_chunk(id: &str) -> bool {
    id.contains(PREFIX)
}

pub(in crate::application::service::akra_work) fn basis(
    store: &dyn AkraWorkStorePort,
    work: &Work,
) -> Result<Option<Row>> {
    let Some(chunk) = work.chunks.iter().rev().find(|c| is_repair_chunk(&c.id)) else {
        return Ok(None);
    };
    let row = store
        .many()
        .context("watch ledger unavailable")?
        .watches()?
        .into_iter()
        .find(|r| r.work_id == work.id)
        .context("watch missing")?;
    ensure!(
        row.follow_up.as_ref() == Some(&chunk.id)
            && chunk.state != ChunkState::Merged
            && row.ci.is_none()
            && !has_relocated(&row),
        "no active JSON repair"
    );
    Ok(Some(row))
}

#[cfg(test)]
pub(in crate::application::service::akra_work) fn fixture_reserved_repair(
    work: &mut Work,
    code: &dyn AkraWorkCodePort,
    passed: &str,
    at: i64,
    dot: &str,
) -> Row {
    let mut row = track(
        work,
        "prefs.json".into(),
        "/flag".into(),
        passed,
        "proof",
        at - 1,
        code,
    )
    .unwrap();
    let access = observe(work, &mut row, code, at, Some(dot.into())).unwrap();
    reserve(work, &mut row, &access, true).unwrap();
    row
}
