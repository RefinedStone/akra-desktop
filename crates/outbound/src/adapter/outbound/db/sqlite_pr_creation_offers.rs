//! PR 생성 제안과 등록 기록의 저장소이다 (#2819). 저장소마다 실행 디렉터리의 파일 하나이다.
//! 키는 (저장소, PR 번호)이다. 상태는 판(`revision`)이 맞을 때만 바꾼다. 결정과 등록 기록은 한 거래이다.
//! shortcut: 끝난 행을 지우지 않는다. 행이 PR 하나에 하나이므로 작다. 커지면 보존 기간을 정한다.
use std::{path::PathBuf, time::Duration};

use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationOfferChange, PrCreationOfferCommit, PrCreationOfferJournalPort, StoredPrCreationOffer,
};
use crate::domain::pr_creation_offer::{OfferStatus, PrCreationOffer, PrFlowReview, PrIdentity};

pub struct SqlitePrCreationOffers(PathBuf);

impl SqlitePrCreationOffers {
    pub fn new(runtime: PathBuf) -> Self {
        Self(runtime.join("pr-creation-offers.sqlite3"))
    }

    /// 파일이 있는가이다. 읽기만 하는 쪽은 파일을 만들지 않는다.
    pub fn exists(&self) -> bool {
        self.0.exists()
    }

    fn open(&self) -> Result<Connection> {
        let db = Connection::open(&self.0)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pr_creation_offers (
                 repo TEXT NOT NULL COLLATE NOCASE, pr INTEGER NOT NULL, status TEXT NOT NULL,
                 revision INTEGER NOT NULL, expires_at INTEGER NOT NULL, content TEXT NOT NULL,
                 updated_at INTEGER NOT NULL, PRIMARY KEY(repo, pr)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS pr_flow_registrations (
                 repo TEXT NOT NULL COLLATE NOCASE, pr INTEGER NOT NULL, head_sha TEXT NOT NULL,
                 base TEXT NOT NULL, thread_id TEXT NOT NULL, registered_at INTEGER NOT NULL,
                 review_status TEXT, PRIMARY KEY(repo, pr)
             ) WITHOUT ROWID;",
        )?;
        Ok(db)
    }

    /// 등록 기록의 수이다. 시험이 등록이 한 번인지 본다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn registrations(&self) -> Result<u64> {
        Ok(self
            .open()?
            .query_row("SELECT count(*) FROM pr_flow_registrations", [], |row| {
                row.get(0)
            })?)
    }
}

fn load_in(txn: &Connection, pr: &PrIdentity) -> Result<Option<StoredPrCreationOffer>> {
    let row: Option<(String, u64)> = txn
        .query_row(
            "SELECT content, revision FROM pr_creation_offers WHERE repo=?1 AND pr=?2",
            params![pr.repository(), pr.number()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.map(|(content, revision)| stored(&content, revision))
        .transpose()
}

fn stored(content: &str, revision: u64) -> Result<StoredPrCreationOffer> {
    Ok(StoredPrCreationOffer {
        offer: serde_json::from_str(content)?,
        revision,
    })
}

/// 판이 `expected` 일 때만 바꾼다. 바꾸었으면 새 판이다.
fn update_in(
    txn: &Transaction<'_>,
    offer: &PrCreationOffer,
    expected: u64,
    now: u64,
) -> Result<Option<u64>> {
    let changed = txn.execute(
        "UPDATE pr_creation_offers SET status=?3, revision=revision+1, content=?4, updated_at=?5,
             expires_at=?7
         WHERE repo=?1 AND pr=?2 AND revision=?6",
        params![
            offer.pr().repository(),
            offer.pr().number(),
            offer.status.storage_name(),
            serde_json::to_string(offer)?,
            now,
            expected,
            offer.expires_at
        ],
    )?;
    Ok((changed == 1).then_some(expected + 1))
}

impl PrCreationOfferJournalPort for SqlitePrCreationOffers {
    fn insert_new(&self, offer: &PrCreationOffer) -> Result<bool> {
        let inserted = self.open()?.execute(
            "INSERT OR IGNORE INTO pr_creation_offers VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6)",
            params![
                offer.pr().repository(),
                offer.pr().number(),
                offer.status.storage_name(),
                offer.expires_at,
                serde_json::to_string(offer)?,
                offer.offered_at
            ],
        )?;
        Ok(inserted == 1)
    }

    fn reopen_changed(&self, offer: &PrCreationOffer) -> Result<Option<u64>> {
        let mut db = self.open()?;
        let txn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(mut current) = load_in(&txn, offer.pr())? else {
            return Ok(None);
        };
        if !current.offer.reopen_with(offer.clone()) {
            return Ok(None);
        }
        let revision = update_in(&txn, &current.offer, current.revision, offer.offered_at)?;
        txn.commit()?;
        Ok(revision)
    }

    fn load(&self, pr: &PrIdentity) -> Result<Option<StoredPrCreationOffer>> {
        if !self.exists() {
            return Ok(None);
        }
        load_in(&self.open()?, pr)
    }

    fn pending(&self) -> Result<Vec<StoredPrCreationOffer>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        let db = self.open()?;
        let mut query = db.prepare(
            "SELECT content, revision FROM pr_creation_offers WHERE status='pending'
             ORDER BY updated_at, repo, pr",
        )?;
        let rows = query
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|(content, revision)| stored(content, *revision))
            .collect()
    }

    fn expire_due(&self, now: u64) -> Result<Vec<StoredPrCreationOffer>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        let mut db = self.open()?;
        let txn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let due = {
            let mut query = txn.prepare(
                "SELECT content, revision FROM pr_creation_offers
                 WHERE status='pending' AND expires_at<=?1",
            )?;
            query
                .query_map([now], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut expired = Vec::new();
        for (content, revision) in due {
            let mut current = stored(&content, revision)?;
            if !current.offer.expire_if_due(now) {
                continue;
            }
            if let Some(revision) = update_in(&txn, &current.offer, current.revision, now)? {
                current.revision = revision;
                expired.push(current);
            }
        }
        txn.commit()?;
        Ok(expired)
    }

    fn decide_and_register(
        &self,
        pr: &PrIdentity,
        expected_revision: u64,
        now: u64,
        change: PrCreationOfferChange<'_>,
    ) -> Result<PrCreationOfferCommit> {
        let mut db = self.open()?;
        let txn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(mut current) =
            load_in(&txn, pr)?.filter(|stored| stored.revision == expected_revision)
        else {
            return Ok(PrCreationOfferCommit::Superseded);
        };
        let intent = change(&mut current.offer);
        let Some(revision) = update_in(&txn, &current.offer, expected_revision, now)? else {
            return Ok(PrCreationOfferCommit::Superseded);
        };
        current.revision = revision;
        let registered = match intent {
            Some(intent) => {
                ensure!(
                    current.offer.status
                        == OfferStatus::Finished(
                            crate::domain::pr_creation_offer::CommandOutcome::Registered
                        ),
                    "a registration needs a registered offer"
                );
                txn.execute(
                    "INSERT OR IGNORE INTO pr_flow_registrations VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
                    params![
                        pr.repository(),
                        pr.number(),
                        intent.head.commit_sha,
                        intent.base_branch,
                        current.offer.observation.thread_id(),
                        now
                    ],
                )? == 1
            }
            None => false,
        };
        txn.commit()?;
        Ok(PrCreationOfferCommit::Applied {
            stored: Box::new(current),
            registered,
        })
    }

    fn unreviewed(&self) -> Result<Vec<StoredPrCreationOffer>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        let db = self.open()?;
        let mut query = db.prepare(
            "SELECT o.content, o.revision FROM pr_flow_registrations r
             JOIN pr_creation_offers o ON o.repo=r.repo AND o.pr=r.pr
             WHERE r.review_status IS NULL ORDER BY r.registered_at, r.repo, r.pr",
        )?;
        let rows = query
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|(content, revision)| stored(content, *revision))
            .collect()
    }

    fn claim_review(&self, pr: &PrIdentity, review: PrFlowReview) -> Result<bool> {
        let status = serde_json::to_value(review)?;
        let changed = self.open()?.execute(
            "UPDATE pr_flow_registrations SET review_status=?3
             WHERE repo=?1 AND pr=?2 AND review_status IS NULL",
            params![pr.repository(), pr.number(), status.as_str()],
        )?;
        Ok(changed == 1)
    }
}

#[cfg(test)]
mod tests;
