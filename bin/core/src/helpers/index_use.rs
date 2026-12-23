//! For the tests: whether a query is served by an index its
//! collection declares (`#[derive(MongoIndexed)]`, created by
//! `database::Client`). A query changed to filter another way, or an
//! index dropped, would otherwise turn a lookup into a scan of the
//! collection without any test noticing.
//!
//! [live_database] gives each `#[ignore]`d test a database of its own.
//! Run them with
//! `KOMODO_TEST_MONGO_URI=mongodb://127.0.0.1:27017 cargo test -p
//! komodo_core -- --ignored`, against a throwaway server (eg.
//! `docker run --rm --ulimit nofile=64000:64000 -p
//! 127.0.0.1:27017:27017 mongo`). The server needs the high open file
//! limit: each test makes a database of its own with Komodo's
//! collections and their indexes (a file each for mongod), and with
//! Docker's default of 1024 mongod runs out of files ("Too many open
//! files") and stalls, so the tests hang instead of failing.

use database::{
  mongo_indexed::{Document, Indexed, doc},
  mungos::mongodb::{Client, Database},
};

/// The keys of every index `T` declares. Field indexes are ascending.
fn declared_keys<T: Indexed>() -> Vec<Document> {
  T::indexes()
    .iter()
    .chain(T::unique_indexes())
    .chain(T::sparse_indexes())
    .chain(T::sparse_unique_indexes())
    .map(|field| doc! { *field: 1 })
    .chain(T::doc_indexes())
    .chain(T::unique_doc_indexes())
    .chain(T::sparse_doc_indexes())
    .chain(T::sparse_unique_doc_indexes())
    .collect()
}

/// Whether an index `T` declares serves `filter` sorted by `sort`:
/// its leading keys (at least one) are fields the filter matches by
/// equality, in any order, and the sort keys come right after them,
/// in order, all in the index's direction or all reversed. MongoDB
/// then reads the matches in order from the index: no collection
/// scan, and no sort in memory. An `$in` counts as an equality
/// (MongoDB merges the sorted runs of its values).
pub fn serves<T: Indexed>(
  filter: &Document,
  sort: &Document,
) -> bool {
  let equal = equality_fields(filter);
  let sort = keys_with_directions(sort);
  declared_keys::<T>().iter().any(|keys| {
    let keys = keys_with_directions(keys);
    (1..=keys.len()).any(|leading| {
      keys[..leading]
        .iter()
        .all(|(key, _)| equal.contains(&key.as_str()))
        && keys
          .get(leading..leading + sort.len())
          .is_some_and(|keys| sorted_along(keys, &sort))
    })
  })
}

/// The top level fields `filter` matches by a value (an embedded
/// document as a whole too), or by `$eq` / `$in`.
fn equality_fields(filter: &Document) -> Vec<&str> {
  filter
    .iter()
    .filter(|(field, value)| {
      if field.starts_with('$') {
        return false;
      }
      let Some(document) = value.as_document() else {
        return true;
      };
      let mut keys = document.keys().peekable();
      match keys.peek() {
        Some(key) if key.starts_with('$') => keys.all(|operator| {
          ["$eq", "$in"].contains(&operator.as_str())
        }),
        _ => true,
      }
    })
    .map(|(field, _)| field.as_str())
    .collect()
}

fn keys_with_directions(keys: &Document) -> Vec<(String, i64)> {
  keys
    .iter()
    .map(|(key, direction)| {
      let direction = direction
        .as_i32()
        .map(i64::from)
        .or_else(|| direction.as_i64())
        .unwrap_or(1);
      (key.clone(), direction)
    })
    .collect()
}

fn sorted_along(
  keys: &[(String, i64)],
  sort: &[(String, i64)],
) -> bool {
  let along = |reversed: bool| {
    keys
      .iter()
      .zip(sort)
      .all(|((key, direction), (field, order))| {
        key == field
          && if reversed {
            *direction == -order
          } else {
            direction == order
          }
      })
  };
  along(false) || along(true)
}

/// A database of its own on the throwaway MongoDB at
/// `KOMODO_TEST_MONGO_URI`, emptied first.
pub async fn live_database(name: &str) -> Database {
  let uri = std::env::var("KOMODO_TEST_MONGO_URI").expect(
    "KOMODO_TEST_MONGO_URI: the throwaway MongoDB the ignored tests run against",
  );
  let client = Client::with_uri_str(&uri)
    .await
    .expect("Failed to connect to KOMODO_TEST_MONGO_URI");
  let db = client.database(&format!("komodo_test_{name}"));
  db.drop().await.expect("Failed to empty the test database");
  db
}

/// Inserts a document a backup can't write: its text isn't UTF-8,
/// which MongoDB doesn't check.
pub async fn insert_unwritable(db: &Database, collection: &str) {
  use database::bson::{RawDocumentBuf, doc, oid::ObjectId};
  let mut bytes = RawDocumentBuf::from_document(
    &doc! { "_id": ObjectId::new(), "name": "~~~~" },
  )
  .unwrap()
  .into_bytes();
  let end = bytes.len() - 2;
  bytes[end - 4..end].fill(0xff);
  db.collection::<RawDocumentBuf>(collection)
    .insert_one(RawDocumentBuf::from_bytes(bytes).unwrap())
    .await
    .expect("Failed to insert the document");
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::update::Update;

  use super::*;

  #[test]
  fn index_use_is_told_from_a_scan() {
    let run = doc! {
      "target.type": "Server",
      "target.id": "b",
      "operation": "ScanDisk",
      "success": true,
    };
    let latest = doc! { "start_ts": -1 };
    assert!(serves::<Update>(&run, &latest));
    // Read the other way along the same index.
    assert!(serves::<Update>(&run, &doc! { "start_ts": 1 }));
    // The embedded document as a whole matches no index key.
    let embedded = doc! {
      "target": { "type": "Server", "id": "b" },
      "operation": "ScanDisk",
    };
    assert!(!serves::<Update>(&embedded, &doc! { "_id": -1 }));
    // A range is no equality.
    assert!(!serves::<Update>(
      &doc! { "target.type": { "$ne": "Server" } },
      &latest
    ));
    // A prefix of a compound index, without a sort.
    assert!(serves::<Update>(
      &doc! { "target.type": "Server", "target.id": "s" },
      &Document::new()
    ));
    // `$in` merges.
    assert!(serves::<Update>(
      &doc! {
        "target.type": "Server",
        "target.id": "r",
        "operation": { "$in": ["ScanDisk", "CleanDisk"] },
      },
      &latest
    ));
  }
}
