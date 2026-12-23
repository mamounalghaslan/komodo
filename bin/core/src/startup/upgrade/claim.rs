//! Only one Core upgrades a database at a time.

use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow};
use database::{
  bson::{Document, doc, oid::ObjectId},
  mungos::mongodb::Collection,
};
use tokio::task::JoinHandle;

use crate::helpers::status::is_duplicate_key;

/// The `_id` of the claim, next to the records of the steps.
const CLAIM_ID: &str = "3.0.0/claim";

/// The right to upgrade the database: a document with its owner and a
/// count (`beat`) the owner raises while it works. A claim whose count
/// stands still for `lost_after` was left by a Core which stopped, and
/// can be taken over. The waiting Core measures that itself, so the
/// clocks of two servers don't have to agree.
#[derive(Clone)]
pub struct Claim {
  records: Collection<Document>,
  owner: ObjectId,
  lost_after: Duration,
}

/// Raises the count of the claim until dropped.
pub struct KeptAlive(JoinHandle<()>);

impl Drop for KeptAlive {
  fn drop(&mut self) {
    self.0.abort();
  }
}

impl Claim {
  pub fn new(
    records: Collection<Document>,
    lost_after: Duration,
  ) -> Claim {
    Claim {
      records,
      owner: ObjectId::new(),
      lost_after,
    }
  }

  /// Takes the claim, and waits while another Core works with it.
  pub async fn take(&self) -> anyhow::Result<KeptAlive> {
    // The claim of the other Core, and since when it is unchanged.
    let mut seen: Option<(Document, Instant)> = None;
    loop {
      if self.try_insert().await? {
        break;
      }
      let Some(claim) = self
        .records
        .find_one(doc! { "_id": CLAIM_ID })
        .await
        .context("Failed to read who upgrades the database")?
      else {
        // Released just now.
        continue;
      };
      // The driver sent the insert twice, after a connection broke.
      if claim.get_object_id("owner") == Ok(self.owner) {
        break;
      }
      match &seen {
        Some((last, since)) if *last == claim => {
          if since.elapsed() >= self.lost_after
            && self.take_over(claim).await?
          {
            warn!(
              "The Core which was upgrading the database stopped before it was done. Continuing its upgrade"
            );
            break;
          }
        }
        _ => {
          if seen.is_none() {
            info!(
              "Another Core is upgrading this database, or stopped while it did. Waiting for it to finish. If it stopped, this Core takes over after {:?}",
              self.lost_after
            );
          }
          seen = Some((claim, Instant::now()));
        }
      }
      tokio::time::sleep(self.lost_after / 30).await;
    }
    Ok(self.keep_alive())
  }

  /// Whether nobody had the claim.
  async fn try_insert(&self) -> anyhow::Result<bool> {
    let claim =
      doc! { "_id": CLAIM_ID, "owner": self.owner, "beat": 0i64 };
    match self.records.insert_one(claim).await {
      Ok(_) => Ok(true),
      Err(e) if is_duplicate_key(&e) => Ok(false),
      Err(e) => {
        Err(e).context("Failed to claim the upgrade of the database")
      }
    }
  }

  /// Whether the claim was still the given one.
  async fn take_over(&self, claim: Document) -> anyhow::Result<bool> {
    let res = self
      .records
      .update_one(
        claim,
        doc! { "$set": { "owner": self.owner, "beat": 0i64 } },
      )
      .await
      .context("Failed to take over the upgrade of the database")?;
    Ok(res.matched_count > 0)
  }

  fn keep_alive(&self) -> KeptAlive {
    let claim = self.clone();
    KeptAlive(tokio::spawn(async move {
      loop {
        tokio::time::sleep(claim.lost_after / 6).await;
        // Not the end of the upgrade: whether the claim is lost is
        // checked before every change.
        if let Err(e) = claim.hold().await {
          warn!("{e:#}");
        }
      }
    }))
  }

  /// Raises the count. Fails when another Core took the claim over:
  /// then this one must not change anything any more.
  pub async fn hold(&self) -> anyhow::Result<()> {
    let res = self
      .records
      .update_one(
        doc! { "_id": CLAIM_ID, "owner": self.owner },
        doc! { "$inc": { "beat": 1i64 } },
      )
      .await
      .context("Failed to confirm the claim on the upgrade")?;
    if res.matched_count == 0 {
      return Err(anyhow!(
        "Another Core took over the upgrade of this database, as this one didn't respond for a while. This one stops, start it again once the other is done"
      ));
    }
    Ok(())
  }

  /// Lets the next Core start at once. One which stops without this
  /// makes it wait for `lost_after`.
  pub async fn release(&self) {
    if let Err(e) = self
      .records
      .delete_one(doc! { "_id": CLAIM_ID, "owner": self.owner })
      .await
    {
      warn!("Failed to release the claim on the upgrade | {e:#}");
    }
  }
}
