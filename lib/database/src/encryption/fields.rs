//! The fields encrypted at rest. Each names the associated data
//! its values are bound to, so a sealed value copied into another
//! field or document fails to open instead of leaking there.

use std::fmt;

/// An encrypted field: the entity (collection) and the dotted
/// path of the field within its documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldId {
  pub entity: &'static str,
  pub path: &'static str,
}

impl FieldId {
  const fn new(entity: &'static str, path: &'static str) -> FieldId {
    FieldId { entity, path }
  }

  /// The associated data a value of this field in the document
  /// identified by `doc_key` (its id) is sealed with:
  /// `komodo:<entity>.<path>:<doc key>`.
  pub fn aad(&self, doc_key: &str) -> String {
    format!("komodo:{}.{}:{}", self.entity, self.path, doc_key)
  }
}

/// `<entity>.<path>`
impl fmt::Display for FieldId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}.{}", self.entity, self.path)
  }
}

pub const USER_TOTP_SECRET: FieldId =
  FieldId::new("User", "totp.secret");
pub const USER_TOTP_RECOVERY_CODES: FieldId =
  FieldId::new("User", "totp.recovery_codes");
pub const USER_PASSKEY: FieldId =
  FieldId::new("User", "passkey.passkey");

pub const ALERTER_ENDPOINT_URL: FieldId =
  FieldId::new("Alerter", "config.endpoint.params.url");

/// The texts of an Update, which quote what the operation worked on:
/// the TOML of a resource before and after a config change, and each
/// log's command and output (eg. a create's config, the `docker run`
/// command line with the environment, a Stack deploy's resolved
/// compose config before v3, a written file). Core seals them
/// together where it writes an Update, in one envelope bound to the
/// Update's id and stored at `sealed` ([crate::encryption::updates]),
/// and leaves their own places empty; where it reads an Update back,
/// it opens them into their places.
///
/// Unlike the fields of the registry, they are not swept (the
/// collection grows without bound). A pass of their own goes over them
/// in batches, in the background on each start of Core
/// ([crate::encryption::updates]): it rewraps the ones under a
/// previous key, so after it no Update needs that key, and seals the
/// texts which are stored in their own places (the Updates written
/// before 2.4, a log pushed without sealing). Only an Update tampered
/// with, or sealed under a key which was lost, doesn't show its texts.
pub const UPDATE_SEALED: FieldId = FieldId::new("Update", "sealed");

#[cfg(test)]
mod tests {
  use mogh_encryption::Key;

  use super::*;
  use crate::encryption::EncryptionKeys;

  #[test]
  fn aad_and_display() {
    assert_eq!(
      USER_TOTP_SECRET.aad("65f0c0ffee"),
      "komodo:User.totp.secret:65f0c0ffee"
    );
    assert_eq!(
      ALERTER_ENDPOINT_URL.to_string(),
      "Alerter.config.endpoint.params.url"
    );
  }

  /// A value as an install has it stored: sealed when the program was
  /// still called Komodo, and written out here. The name is part of
  /// what a value is bound to, and of what gives a key its id. With
  /// another text in either place, no stored value opens again.
  #[test]
  fn the_context_of_a_value_never_changes() {
    let mut key = std::array::from_fn(|i| i as u8);
    let keys =
      EncryptionKeys::new(Key::from_bytes(&mut key), Vec::new());
    assert_eq!(keys.current_id().to_string(), "0ba90de0fa0f6c11");

    let field = FieldId::new("User", "totp.secret");
    let sealed = "enc:v1:0ba90de0fa0f6c11\
      :vzZyv5Nt-pGlCBxbjg0hvd8fCXG9Dk_g\
      :$xchacha20poly1305$CL3PgWcWTN1eMYsymZo0H-pP62j-3fEo_7mJopBdD4cMVdMf52Op-dFw5k656h7V\
      :VYYCFCvDI9ZvUvHoIFmwZsEZTkdd8qqb\
      :$xchacha20poly1305$9iNT49noBeVp_LipdTsPds8IMAtaED-WmhtkVsz8_4Y=";
    let opened = keys
      .open(sealed, &field.aad("65f0c0ffee65f0c0ffee65f0"))
      .unwrap();
    assert_eq!(opened.as_str(), "JBSWY3DPEHPK3PXP");
  }
}
