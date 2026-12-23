//! Brings the stored values of the encrypted fields under the
//! current key: plaintext secrets sealed, values under a previous key
//! rewrapped, values under the current key verified. Works on raw
//! documents, so it runs before (and regardless of) the typed
//! entities.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, anyhow};
use futures_util::TryStreamExt as _;
use mungos::mongodb::Collection;
use tracing::{error, info, warn};

use crate::{
  Client,
  bson::{self, Bson, Document, doc},
};

use super::{
  fields::{self, FieldId},
  format::{Classified, EncryptionKeys, KeyId, classify},
  pin::pin,
};

/// How a field's value is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
  /// A string.
  Str,
  /// An array of strings, each sealed on its own.
  StrArray,
  /// A string, or (written before encryption) a JSON value
  /// stored as embedded BSON, which is sealed as its JSON text.
  JsonOrStr,
}

/// Where the document key in a field's associated data
/// ([FieldId::aad]) comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocKey {
  /// `_id`, as hex.
  ObjectId,
  /// A string field of the document, eg. a unique name.
  Field(&'static str),
}

/// An encrypted field, and how to find and read its values.
#[derive(Clone, Copy, Debug)]
pub struct SealedField {
  pub field: FieldId,
  pub collection: fn(&Client) -> Collection<Document>,
  pub filter: fn() -> Document,
  pub shape: Shape,
  pub doc_key: DocKey,
}

/// The fields Core encrypts: of users, login providers,
/// the supporter key, and the alerters' endpoint urls. The old
/// collections of removed features hold sealed values too: those are
/// never read or written, and stay under the key they were sealed
/// with.
pub fn registry() -> Vec<SealedField> {
  vec![
    sealed(fields::USER_TOTP_SECRET, users),
    SealedField {
      shape: Shape::StrArray,
      ..sealed(fields::USER_TOTP_RECOVERY_CODES, users)
    },
    SealedField {
      shape: Shape::JsonOrStr,
      ..sealed(fields::USER_PASSKEY, users)
    },
    SealedField {
      doc_key: DocKey::Field("provider_id"),
      ..sealed(fields::LOGIN_PROVIDER_CLIENT_SECRET, |client| {
        client.db.collection("LoginProvider")
      })
    },
    sealed(fields::SUPPORTER_KEY, |client| {
      client.db.collection("SupporterKey")
    }),
    sealed(fields::ALERTER_ENDPOINT_URL, |client| {
      client.alerters.clone_with_type()
    }),
  ]
}

/// A string field, keyed by `_id`, over the whole collection.
fn sealed(
  field: FieldId,
  collection: fn(&Client) -> Collection<Document>,
) -> SealedField {
  SealedField {
    field,
    collection,
    filter: Document::new,
    shape: Shape::Str,
    doc_key: DocKey::ObjectId,
  }
}

fn users(client: &Client) -> Collection<Document> {
  client.users.clone_with_type()
}

impl SealedField {
  /// The projected documents matching the filter. Collected up
  /// front (they are small) rather than streamed, so the writes
  /// don't move documents under an open cursor.
  async fn load(
    &self,
    client: &Client,
  ) -> anyhow::Result<Vec<Document>> {
    let mut projection = doc! { "_id": 1, self.field.path: 1 };
    if let DocKey::Field(key) = self.doc_key {
      projection.insert(key, 1);
    }
    (self.collection)(client)
      .find((self.filter)())
      .projection(projection)
      .await
      .with_context(|| format!("Failed to query {}", self.field))?
      .try_collect()
      .await
      .with_context(|| format!("Failed to read {}", self.field))
  }

  /// The document key for the associated data. `_id` is taken as
  /// Core's entities read it: an ObjectId as hex, a string as is.
  fn doc_key(&self, doc: &Document) -> anyhow::Result<String> {
    match self.doc_key {
      DocKey::ObjectId => match doc.get("_id") {
        Some(Bson::ObjectId(id)) => Ok(id.to_hex()),
        Some(Bson::String(id)) => Ok(id.clone()),
        _ => Err(anyhow!("Document has no usable _id")),
      },
      DocKey::Field(key) => doc
        .get_str(key)
        .map(str::to_string)
        .with_context(|| format!("Document has no string '{key}'")),
    }
  }

  /// The document key, or `_id` when there is none, for reports.
  fn label(&self, doc: &Document) -> String {
    self.doc_key(doc).unwrap_or_else(|_| match doc.get("_id") {
      Some(id) => format!("_id {id}"),
      None => String::from("unknown document"),
    })
  }

  /// Compare-and-swap filter: the document as read. Besides the
  /// value, the doc key, so a concurrent change of it is a conflict
  /// too.
  ///
  /// A long text is pinned by its head ([pin]): the whole value in the
  /// filter next to its sealed form in the `$set` can make a command
  /// over the 16 MiB + 16 KiB MongoDB 4.4 and 7.0 accept, which would
  /// fail the sweep (and with it Core's start). The rest (the
  /// TOTP recovery codes, a passkey stored before encryption) is
  /// short, and compared whole.
  fn cas_filter(
    &self,
    id: &Bson,
    doc: &Document,
    old: &Bson,
  ) -> Document {
    let mut filter = doc! { "_id": id.clone() };
    if let DocKey::Field(key) = self.doc_key {
      // `null` matches missing too.
      let value = get_path(doc, key).cloned().unwrap_or(Bson::Null);
      filter.insert(key, value);
    }
    match (self.shape, old) {
      (Shape::Str | Shape::JsonOrStr, Bson::String(text)) => {
        filter.insert(self.field.path, pin(text));
      }
      _ => {
        filter.insert(self.field.path, old.clone());
      }
    }
    filter
  }
}

/// A (possibly dotted) path in a document, eg. `totp.secret`.
pub fn get_path<'a>(
  doc: &'a Document,
  path: &str,
) -> Option<&'a Bson> {
  let mut parts = path.split('.');
  let mut value = doc.get(parts.next()?)?;
  for part in parts {
    value = value.as_document()?.get(part)?;
  }
  Some(value)
}

/// The JSON text of a value stored as embedded BSON, as the typed
/// entities would read it (through a `serde_json::Value`).
pub fn bson_to_json_string(value: &Bson) -> anyhow::Result<String> {
  let value = bson::from_bson::<serde_json::Value>(value.clone())
    .context("Failed to read value as JSON")?;
  serde_json::to_string(&value).context("Failed to serialize JSON")
}

/// The stored values of one field, by state.
#[derive(Debug, Clone)]
pub struct FieldCensus {
  pub field: FieldId,
  /// Values without the sealed prefix.
  pub plaintext: u64,
  pub by_kid: BTreeMap<KeyId, u64>,
  /// Doc keys of documents with a malformed sealed value.
  pub malformed: Vec<String>,
}

/// The stored values of the encrypted fields, by state. Taken
/// without keys, so Core can check every key id in use is
/// configured before opening anything.
#[derive(Debug, Clone, Default)]
pub struct Census {
  pub by_field: Vec<FieldCensus>,
}

impl Census {
  /// Every key id with values sealed under it.
  pub fn sealed_kids(&self) -> BTreeSet<KeyId> {
    self
      .by_field
      .iter()
      .flat_map(|field| field.by_kid.keys().copied())
      .collect()
  }

  /// The number of values sealed under `kid`.
  pub fn count_for(&self, kid: KeyId) -> u64 {
    self
      .by_field
      .iter()
      .filter_map(|field| field.by_kid.get(&kid))
      .sum()
  }

  /// The values sealed under `kid` by field, eg.
  /// `User.passkey.passkey: 3, User.totp.secret: 7`.
  pub fn describe(&self, kid: KeyId) -> String {
    self
      .by_field
      .iter()
      .filter_map(|field| {
        let count = field.by_kid.get(&kid)?;
        Some(format!("{}: {count}", field.field))
      })
      .collect::<Vec<_>>()
      .join(", ")
  }

  /// The number of sealed values, under any key.
  pub fn total_sealed(&self) -> u64 {
    self
      .by_field
      .iter()
      .flat_map(|field| field.by_kid.values())
      .sum()
  }
}

/// Count the stored values of `fields` by state. Needs no keys.
pub async fn census(
  client: &Client,
  fields: &[SealedField],
) -> anyhow::Result<Census> {
  let mut census = Census::default();
  for field in fields {
    let mut counts = FieldCensus {
      field: field.field,
      plaintext: 0,
      by_kid: BTreeMap::new(),
      malformed: Vec::new(),
    };
    for doc in field.load(client).await? {
      let Some(value) = get_path(&doc, field.field.path) else {
        continue;
      };
      let mut malformed = false;
      for class in classify_bson(value, field.shape) {
        match class {
          Classified::Empty => {}
          Classified::Plain => counts.plaintext += 1,
          Classified::Sealed(kid) => {
            *counts.by_kid.entry(kid).or_default() += 1
          }
          Classified::Malformed => malformed = true,
        }
      }
      if malformed {
        counts.malformed.push(field.label(&doc));
      }
    }
    census.by_field.push(counts);
  }
  Ok(census)
}

/// Each value in a stored field, classified. An unexpected type
/// is malformed; a JSON value stored as BSON is plaintext.
fn classify_bson(value: &Bson, shape: Shape) -> Vec<Classified> {
  match (shape, value) {
    (_, Bson::Null) => Vec::new(),
    (Shape::Str | Shape::JsonOrStr, Bson::String(value)) => {
      vec![classify(value)]
    }
    (Shape::JsonOrStr, _) => vec![Classified::Plain],
    (Shape::StrArray, Bson::Array(values)) => values
      .iter()
      .map(|value| match value {
        Bson::String(value) => classify(value),
        _ => Classified::Malformed,
      })
      .collect(),
    _ => vec![Classified::Malformed],
  }
}

/// What [sweep] does with a stored value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueAction {
  /// Empty.
  Skip,
  /// Plaintext: seal it.
  Seal,
  /// Sealed under a previous key: rewrap under the current key.
  Rewrap,
  /// Sealed under the current key: check it opens.
  Verify,
  /// Sealed under a key which is not configured.
  Unknown(KeyId),
  /// Carries the sealed prefix but doesn't parse: left untouched.
  Malformed,
}

/// Decide what to do with a stored value, given the configured keys.
pub fn plan_value(
  stored: &str,
  keys: &EncryptionKeys,
) -> ValueAction {
  match classify(stored) {
    Classified::Empty => ValueAction::Skip,
    Classified::Plain => ValueAction::Seal,
    Classified::Sealed(kid) if !keys.knows(kid) => {
      ValueAction::Unknown(kid)
    }
    Classified::Sealed(kid) if kid != keys.current_id() => {
      ValueAction::Rewrap
    }
    Classified::Sealed(_) => ValueAction::Verify,
    Classified::Malformed => ValueAction::Malformed,
  }
}

/// What [sweep] did to one field. Counts are of values (array
/// elements count on their own); failures list doc keys.
#[derive(Debug, Clone)]
pub struct FieldSweep {
  pub field: FieldId,
  /// Plaintext values sealed.
  pub encrypted: u64,
  /// Values rewrapped from a previous key to the current one.
  pub rotated: u64,
  /// Values under the current key which opened.
  pub verified: u64,
  /// Documents changed between read and write, left for the
  /// next sweep.
  pub conflicts: u64,
  /// Documents with a value which failed to open under the key its
  /// id names (wrong associated data, or tampered). Left as is.
  pub auth_failures: Vec<String>,
  /// Documents with a malformed value. Left as is.
  pub malformed: Vec<String>,
}

impl FieldSweep {
  fn new(field: FieldId) -> FieldSweep {
    FieldSweep {
      field,
      encrypted: 0,
      rotated: 0,
      verified: 0,
      conflicts: 0,
      auth_failures: Vec::new(),
      malformed: Vec::new(),
    }
  }
}

/// What [sweep] did, by field.
#[derive(Debug, Clone, Default)]
pub struct SweepReport {
  pub by_field: Vec<FieldSweep>,
}

impl SweepReport {
  /// Log the non zero counts per field, and each failure
  /// with its field and doc key.
  pub fn log_summary(&self) {
    for field in &self.by_field {
      let counts = [
        ("encrypted", field.encrypted),
        ("rotated", field.rotated),
        ("verified", field.verified),
      ]
      .into_iter()
      .filter(|(_, count)| *count > 0)
      .map(|(name, count)| format!("{name} {count}"))
      .collect::<Vec<_>>();
      if !counts.is_empty() {
        info!(
          "Encryption sweep | {} | {}",
          field.field,
          counts.join(", ")
        );
      }
      if field.conflicts > 0 {
        warn!(
          "Encryption sweep | {} | {} documents changed during the sweep, skipped until the next one",
          field.field, field.conflicts
        );
      }
      for key in &field.auth_failures {
        error!(
          "Encryption sweep | {} | {key} | value failed to decrypt under the configured keys (wrong associated data or tampered), left as is",
          field.field
        );
      }
      for key in &field.malformed {
        error!(
          "Encryption sweep | {} | {key} | value is malformed, left as is",
          field.field
        );
      }
    }
  }
}

/// Bring the stored values of `fields` under the current key of
/// `keys` (see [plan_value]). Each changed document is
/// written with a compare-and-swap on the values read (pinned small,
/// see `SealedField::cas_filter`), so a concurrent write wins and is
/// counted as a conflict. Values
/// which fail to open, or are malformed, are reported and left
/// as they are.
///
/// Errors on a value sealed under a key which is not configured:
/// check [census] against the keys first.
pub async fn sweep(
  client: &Client,
  fields: &[SealedField],
  keys: &EncryptionKeys,
) -> anyhow::Result<SweepReport> {
  let mut report = SweepReport::default();
  for field in fields {
    report
      .by_field
      .push(sweep_field(client, field, keys).await?);
  }
  Ok(report)
}

async fn sweep_field(
  client: &Client,
  field: &SealedField,
  keys: &EncryptionKeys,
) -> anyhow::Result<FieldSweep> {
  let collection = (field.collection)(client);
  let mut report = FieldSweep::new(field.field);
  for doc in field.load(client).await? {
    let (Some(id), Some(old)) =
      (doc.get("_id"), get_path(&doc, field.field.path))
    else {
      continue;
    };
    if matches!(old, Bson::Null) {
      continue;
    }
    let label = field.label(&doc);
    let Ok(doc_key) = field.doc_key(&doc) else {
      report.malformed.push(label);
      continue;
    };
    let mut value = Value {
      aad: field.field.aad(&doc_key),
      keys,
      field: field.field,
      label: &label,
      report: &mut report,
      tally: Tally::default(),
    };
    let Some(new) = value.process_bson(old, field.shape)? else {
      continue;
    };
    let tally = value.tally;
    let result = collection
      .update_one(
        field.cas_filter(id, &doc, old),
        doc! { "$set": { field.field.path: new } },
      )
      .await
      .with_context(|| {
        format!("Failed to update {} of {label}", field.field)
      })?;
    if result.matched_count == 0 {
      report.conflicts += 1;
    } else {
      report.encrypted += tally.encrypted;
      report.rotated += tally.rotated;
    }
  }
  Ok(report)
}

/// Changes to one document's values, counted once written.
#[derive(Default, Clone, Copy)]
struct Tally {
  encrypted: u64,
  rotated: u64,
}

/// One document's value being swept.
struct Value<'a> {
  aad: String,
  keys: &'a EncryptionKeys,
  field: FieldId,
  label: &'a str,
  report: &'a mut FieldSweep,
  tally: Tally,
}

impl Value<'_> {
  /// The new stored value, if it changes.
  fn process_bson(
    &mut self,
    old: &Bson,
    shape: Shape,
  ) -> anyhow::Result<Option<Bson>> {
    match (shape, old) {
      (Shape::Str | Shape::JsonOrStr, Bson::String(stored)) => {
        Ok(self.process(stored)?.map(Bson::String))
      }
      // Written before encryption: a JSON value as BSON.
      (Shape::JsonOrStr, _) => {
        let Ok(json) = bson_to_json_string(old) else {
          self.malformed();
          return Ok(None);
        };
        let sealed = self.keys.seal(&json, &self.aad)?;
        self.tally.encrypted += 1;
        Ok(Some(Bson::String(sealed)))
      }
      (Shape::StrArray, Bson::Array(items)) => {
        let mut changed = false;
        let mut new = Vec::with_capacity(items.len());
        for item in items {
          let Bson::String(stored) = item else {
            self.malformed();
            new.push(item.clone());
            continue;
          };
          match self.process(stored)? {
            Some(value) => {
              changed = true;
              new.push(Bson::String(value));
            }
            None => new.push(item.clone()),
          }
        }
        Ok(changed.then_some(Bson::Array(new)))
      }
      _ => {
        self.malformed();
        Ok(None)
      }
    }
  }

  /// The new stored string, if it changes.
  fn process(
    &mut self,
    stored: &str,
  ) -> anyhow::Result<Option<String>> {
    let keys = self.keys;
    match plan_value(stored, keys) {
      ValueAction::Skip => Ok(None),
      ValueAction::Seal => {
        let sealed = keys.seal(stored, &self.aad)?;
        self.tally.encrypted += 1;
        Ok(Some(sealed))
      }
      ValueAction::Rewrap => self.rewrap(stored),
      ValueAction::Verify => {
        self.verify(stored);
        Ok(None)
      }
      ValueAction::Unknown(kid) => Err(anyhow!(
        "{} of {} is encrypted with unknown key id {kid}; configure it as encryption_key or last_encryption_key",
        self.field,
        self.label
      )),
      ValueAction::Malformed => {
        self.malformed();
        Ok(None)
      }
    }
  }

  /// The value rewrapped under the current key, or a failure.
  fn rewrap(
    &mut self,
    stored: &str,
  ) -> anyhow::Result<Option<String>> {
    match self.keys.rewrap(stored, &self.aad) {
      Ok(rewrapped) => {
        self.tally.rotated += 1;
        Ok(Some(rewrapped))
      }
      Err(_) => {
        self.auth_failure();
        Ok(None)
      }
    }
  }

  fn verify(&mut self, stored: &str) {
    match self.keys.verify(stored, &self.aad) {
      Ok(()) => self.report.verified += 1,
      Err(_) => self.auth_failure(),
    }
  }

  /// Recorded once per document, however many values fail.
  fn auth_failure(&mut self) {
    push_once(&mut self.report.auth_failures, self.label);
  }

  fn malformed(&mut self) {
    push_once(&mut self.report.malformed, self.label);
  }
}

/// Documents are swept one at a time, so a repeat is the last.
fn push_once(labels: &mut Vec<String>, label: &str) {
  if labels.last().map(String::as_str) != Some(label) {
    labels.push(label.to_string());
  }
}

#[cfg(test)]
mod tests {
  use mogh_encryption::Key;

  use super::*;

  fn keys(current: u8, previous: &[u8]) -> EncryptionKeys {
    let key = |byte| Key::from_bytes(&mut [byte; 32]);
    EncryptionKeys::new(
      key(current),
      previous.iter().copied().map(key).collect(),
    )
  }

  #[test]
  fn plan_value_covers_every_branch() {
    let old = keys(1, &[]).seal("secret", "aad").unwrap();
    let unknown = keys(3, &[]).seal("secret", "aad").unwrap();
    let keys = keys(2, &[1]);
    let current = keys.seal("secret", "aad").unwrap();
    let malformed = "enc:v1:nope";
    use ValueAction::*;
    let unknown_kid = match classify(&unknown) {
      Classified::Sealed(kid) => kid,
      other => panic!("{other:?}"),
    };
    let table = [
      ("", Skip),
      ("plaintext", Seal),
      (current.as_str(), Verify),
      (old.as_str(), Rewrap),
      (unknown.as_str(), Unknown(unknown_kid)),
      (malformed, Malformed),
    ];
    for (stored, expected) in table {
      assert_eq!(plan_value(stored, &keys), expected, "{stored:?}");
    }
  }

  #[test]
  fn plan_value_with_several_previous_keys() {
    let under = |byte| keys(byte, &[]).seal("secret", "aad").unwrap();
    let keys = keys(4, &[1, 2, 3]);
    use ValueAction::*;
    for byte in [1, 2, 3] {
      assert_eq!(plan_value(&under(byte), &keys), Rewrap);
    }
    assert_eq!(plan_value(&under(4), &keys), Verify);
    let unknown = under(5);
    let Classified::Sealed(unknown_kid) = classify(&unknown) else {
      panic!("not sealed")
    };
    assert_eq!(plan_value(&unknown, &keys), Unknown(unknown_kid));
  }

  #[test]
  fn json_or_str_legacy_value_to_json_string() {
    let value = Bson::Document(doc! {
      "cred": {
        "cred_id": "abc-123",
        "counter": 5_i64,
        "flags": [true, false],
      },
      "user_verified": true,
      "nothing": Bson::Null,
    });
    let json = bson_to_json_string(&value).unwrap();
    assert!(json.starts_with('{'));
    assert_eq!(
      serde_json::from_str::<serde_json::Value>(&json).unwrap(),
      serde_json::json!({
        "cred": {
          "cred_id": "abc-123",
          "counter": 5,
          "flags": [true, false],
        },
        "user_verified": true,
        "nothing": null,
      })
    );
  }

  #[test]
  fn get_path_walks_nested_documents() {
    let doc = doc! {
      "totp": { "secret": "s", "recovery_codes": ["a"] },
      "config": { "params": { "client_secret": "p" } },
      "flat": "f",
    };
    assert_eq!(get_path(&doc, "flat"), Some(&Bson::from("f")));
    assert_eq!(get_path(&doc, "totp.secret"), Some(&Bson::from("s")));
    assert_eq!(
      get_path(&doc, "config.params.client_secret"),
      Some(&Bson::from("p"))
    );
    assert_eq!(get_path(&doc, "totp.missing"), None);
    assert_eq!(get_path(&doc, "flat.deeper"), None);
    assert_eq!(get_path(&doc, "missing"), None);
  }

  #[test]
  fn classify_bson_by_shape() {
    let sealed = keys(1, &[]).seal("secret", "aad").unwrap();
    let kid = keys(1, &[]).current_id();
    assert_eq!(
      classify_bson(&Bson::Null, Shape::Str),
      Vec::<Classified>::new()
    );
    assert_eq!(
      classify_bson(&Bson::from(sealed.as_str()), Shape::Str),
      vec![Classified::Sealed(kid)]
    );
    assert_eq!(
      classify_bson(&Bson::Int32(1), Shape::Str),
      vec![Classified::Malformed]
    );
    assert_eq!(
      classify_bson(
        &Bson::Array(vec![
          Bson::from("plain"),
          Bson::from(sealed.as_str()),
          Bson::Int32(1),
        ]),
        Shape::StrArray
      ),
      vec![
        Classified::Plain,
        Classified::Sealed(kid),
        Classified::Malformed
      ]
    );
    assert_eq!(
      classify_bson(
        &Bson::Document(doc! { "a": 1 }),
        Shape::JsonOrStr
      ),
      vec![Classified::Plain]
    );
  }

  /// A sweep over one document, without the database.
  fn process(
    old: &Bson,
    shape: Shape,
    keys: &EncryptionKeys,
  ) -> (Option<Bson>, Tally, FieldSweep) {
    let mut report = FieldSweep::new(fields::USER_TOTP_SECRET);
    let mut value = Value {
      aad: fields::USER_TOTP_SECRET.aad("id"),
      keys,
      field: fields::USER_TOTP_SECRET,
      label: "id",
      report: &mut report,
      tally: Tally::default(),
    };
    let new = value.process_bson(old, shape).unwrap();
    let tally = value.tally;
    (new, tally, report)
  }

  #[test]
  fn process_values() {
    let aad = fields::USER_TOTP_SECRET.aad("id");
    let old_keys = keys(1, &[]);
    let keys = keys(2, &[1]);
    let old = old_keys.seal("code-1", &aad).unwrap();
    let current = keys.seal("code-2", &aad).unwrap();

    // Array: plaintext sealed, previous rewrapped, current kept.
    let array = Bson::Array(vec![
      Bson::from("code-0"),
      Bson::from(old.as_str()),
      Bson::from(current.as_str()),
      Bson::from(""),
    ]);
    let (new, tally, report) =
      process(&array, Shape::StrArray, &keys);
    let Some(Bson::Array(new)) = new else {
      panic!("{new:?}")
    };
    let opened = new
      .iter()
      .map(|v| {
        keys.open(v.as_str().unwrap(), &aad).unwrap().to_string()
      })
      .collect::<Vec<_>>();
    assert_eq!(opened, ["code-0", "code-1", "code-2", ""]);
    assert_eq!(new[2], Bson::from(current.as_str()));
    assert_eq!((tally.encrypted, tally.rotated), (1, 1));
    assert_eq!(report.verified, 1);

    // Nothing to change: no new value.
    let (new, _, report) =
      process(&Bson::from(current.as_str()), Shape::Str, &keys);
    assert_eq!((new, report.verified), (None, 1));

    // Wrong aad: auth failure, recorded once, untouched.
    let other = keys.seal("x", "komodo:elsewhere").unwrap();
    let both = Bson::Array(vec![
      Bson::from(other.as_str()),
      Bson::from(other.as_str()),
    ]);
    let (new, _, report) = process(&both, Shape::StrArray, &keys);
    assert_eq!(new, None);
    assert_eq!(report.auth_failures, ["id"]);

    // Legacy JSON document: sealed as its JSON text.
    let legacy = Bson::Document(doc! { "cred": { "id": "abc" } });
    let (new, tally, _) = process(&legacy, Shape::JsonOrStr, &keys);
    let Some(Bson::String(sealed)) = new else {
      panic!("{new:?}")
    };
    assert_eq!(
      keys.open(&sealed, &aad).unwrap().as_str(),
      r#"{"cred":{"id":"abc"}}"#
    );
    assert_eq!(tally.encrypted, 1);

    // Wrong type: malformed.
    let (new, _, report) =
      process(&Bson::Int32(1), Shape::Str, &keys);
    assert_eq!(new, None);
    assert_eq!(report.malformed, ["id"]);

    // Unknown key: error.
    let mut report = FieldSweep::new(fields::USER_TOTP_SECRET);
    let unknown = keys_of(3).seal("x", &aad).unwrap();
    let mut value = Value {
      aad: aad.clone(),
      keys: &keys,
      field: fields::USER_TOTP_SECRET,
      label: "id",
      report: &mut report,
      tally: Tally::default(),
    };
    let err = value
      .process_bson(&Bson::from(unknown.as_str()), Shape::Str)
      .unwrap_err()
      .to_string();
    assert!(err.contains(&keys_of(3).current_id().to_string()));
  }

  fn keys_of(byte: u8) -> EncryptionKeys {
    keys(byte, &[])
  }

  #[test]
  fn the_registry_is_distinct_and_complete() {
    let fields = registry();
    assert_eq!(
      fields.iter().map(|f| f.field).collect::<Vec<_>>(),
      [
        fields::USER_TOTP_SECRET,
        fields::USER_TOTP_RECOVERY_CODES,
        fields::USER_PASSKEY,
        fields::LOGIN_PROVIDER_CLIENT_SECRET,
        fields::SUPPORTER_KEY,
        fields::ALERTER_ENDPOINT_URL,
      ]
    );
    for (i, a) in fields.iter().enumerate() {
      for b in &fields[i + 1..] {
        assert_ne!(a.field, b.field);
      }
    }
  }

  #[test]
  fn cas_filter_pins_what_was_read() {
    let provider = registry()
      .into_iter()
      .find(|f| f.field == fields::LOGIN_PROVIDER_CLIENT_SECRET)
      .unwrap();
    let doc = doc! {
      "_id": "abc",
      "provider_id": "github",
      "config": { "params": { "client_secret": "v" } },
    };
    let filter =
      provider.cas_filter(&Bson::from("abc"), &doc, &Bson::from("v"));
    assert_eq!(
      filter,
      doc! {
        "_id": "abc",
        "provider_id": "github",
        "config.params.client_secret": "v",
      }
    );
  }

  /// A long text is pinned by its head: the filter stays small
  /// however large the value. Short values and other shapes are
  /// compared whole.
  #[test]
  fn cas_filter_pins_large_values_small() {
    let field =
      |id| registry().into_iter().find(|f| f.field == id).unwrap();
    let size = |doc: &Document| bson::to_vec(doc).unwrap().len();
    let id = Bson::from("abc");
    let url = "https://hooks.example/".repeat(100_000);
    let alerter = field(fields::ALERTER_ENDPOINT_URL);
    let doc = doc! {
      "_id": "abc",
      "config": { "endpoint": { "params": { "url": &url } } },
    };
    let filter = alerter.cas_filter(&id, &doc, &Bson::from(&url));
    assert!(size(&filter) < 1024, "{}", size(&filter));
    assert!(
      filter
        .get_document("config.endpoint.params.url")
        .unwrap()
        .contains_key("$regex")
    );
    assert!(super::super::pin::filter_matches(&filter, &doc));

    // Short arrays of strings are compared whole.
    let codes = field(fields::USER_TOTP_RECOVERY_CODES);
    let value = Bson::Array(vec![Bson::from("a"), Bson::from("b")]);
    let doc = doc! { "_id": "abc", "totp": { "recovery_codes": value.clone() } };
    let filter = codes.cas_filter(&id, &doc, &value);
    assert_eq!(filter.get(codes.field.path), Some(&value));
  }

  /// On a real MongoDB (a throwaway one at `KOMODO_TEST_MONGO_URI`):
  /// the sweep seals, and after a change of the key rewraps, a value
  /// of megabytes (an alerter url of 9 MiB), which MongoDB 4.4 and
  /// 7.0 refused to write while the filter held the whole value next
  /// to its sealed form.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn large_values_are_swept_on_mongodb() {
    use crate::bson::oid::ObjectId;
    let uri = std::env::var("KOMODO_TEST_MONGO_URI").expect(
      "KOMODO_TEST_MONGO_URI: the throwaway MongoDB the ignored tests run against",
    );
    let db = mungos::mongodb::Client::with_uri_str(&uri)
      .await
      .unwrap()
      .database("komodo_test_sweep_large");
    db.drop().await.unwrap();
    let client = Client::from_database(db.clone()).await.unwrap();
    let part = "https://hooks.example/";
    let url = part.repeat(9 * 1024 * 1024 / part.len());
    let alerter = ObjectId::new();
    let alerters = client.alerters.clone_with_type::<Document>();
    alerters
      .insert_one(doc! {
        "_id": alerter,
        "name": "alerter",
        "config": { "endpoint": { "params": { "url": &url } } },
      })
      .await
      .unwrap();
    let fields = registry();
    let read = async |keys: &EncryptionKeys| {
      let doc = alerters
        .find_one(doc! { "_id": alerter })
        .await
        .unwrap()
        .unwrap();
      let stored = get_path(&doc, "config.endpoint.params.url")
        .unwrap()
        .as_str()
        .unwrap();
      let opened = keys
        .open(
          stored,
          &fields::ALERTER_ENDPOINT_URL.aad(&alerter.to_hex()),
        )
        .unwrap()
        .to_string();
      (classify(stored), opened)
    };

    // Encrypted, rotated and conflicts, over every field.
    let counts = |report: &SweepReport| {
      report.by_field.iter().fold((0, 0, 0), |(e, r, c), field| {
        (e + field.encrypted, r + field.rotated, c + field.conflicts)
      })
    };

    // Sealed at the start under A.
    let a = keys(1, &[]);
    let report = sweep(&client, &fields, &a).await.unwrap();
    assert_eq!(counts(&report), (1, 0, 0));
    let (class, opened) = read(&a).await;
    assert_eq!(class, Classified::Sealed(a.current_id()));
    assert_eq!(opened, url);

    // The key changed to B: rewrapped.
    let b = keys(2, &[1]);
    let report = sweep(&client, &fields, &b).await.unwrap();
    assert_eq!(counts(&report), (0, 1, 0));
    let only_b = keys(2, &[]);
    let (class, opened) = read(&only_b).await;
    assert_eq!(class, Classified::Sealed(only_b.current_id()));
    assert_eq!(opened, url);
    db.drop().await.unwrap();
  }
}
