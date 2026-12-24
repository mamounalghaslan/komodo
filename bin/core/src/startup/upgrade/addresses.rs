//! The `[[NAME]]` references of 2.4 in the addresses of the alert
//! destinations, and what they stood for: the Variables, and the
//! `secrets` of the config files.

use std::collections::HashMap;

use database::{
  bson::Document,
  encryption::{FieldId, is_sealed},
};
use svi::Interpolator;

use crate::encryption;

/// The value of a secret Variable, as 2.4 encrypted it. Nothing else
/// reads them any more, so this isn't among the fields Core encrypts.
const VARIABLE_VALUE: FieldId = FieldId {
  entity: "Variable",
  path: "value",
};

pub fn has_references(url: &str) -> bool {
  url.contains("[[")
}

pub struct References {
  variables: HashMap<String, String>,
  secrets: HashMap<String, String>,
}

impl References {
  /// From the stored Variables and the secrets of the config files. A
  /// secret Variable goes before a config secret with its name. One
  /// which can't be decrypted is left out.
  pub fn new(
    stored: &[Document],
    mut secrets: HashMap<String, String>,
  ) -> References {
    let mut variables = HashMap::new();
    for variable in stored {
      let (Ok(name), Ok(value)) =
        (variable.get_str("name"), variable.get_str("value"))
      else {
        continue;
      };
      // Flagged secret, or stored as one whatever the flag says.
      let is_secret =
        variable.get_bool("is_secret").unwrap_or_default()
          || is_sealed(value);
      let value = match encryption::open(value, VARIABLE_VALUE, name)
      {
        Ok(value) => value.to_string(),
        Err(e) => {
          warn!(
            "The Variable '{name}' can't be decrypted, so no alert destination gets its value | {e:#}"
          );
          continue;
        }
      };
      let values = if is_secret {
        &mut secrets
      } else {
        &mut variables
      };
      values.insert(name.to_string(), value);
    }
    References { variables, secrets }
  }

  /// The address with the values filled in: the Variables first, whose
  /// values can refer to secrets. None when a reference is left.
  pub fn fill_in(&self, url: &str) -> Option<String> {
    let mut url = url.to_string();
    for values in [&self.variables, &self.secrets] {
      // The error is about the brackets, which nobody closed.
      (url, _) = svi::interpolate_variables(
        &url,
        values,
        Interpolator::DoubleBrackets,
        false,
      )
      .ok()?;
    }
    let filled_in = !has_references(&url)
      && !url.trim().is_empty()
      && !is_sealed(&url);
    filled_in.then_some(url)
  }
}

#[cfg(test)]
mod tests {
  use database::bson::doc;

  use super::*;

  #[test]
  fn references_are_filled_in_as_2_4_did() {
    crate::encryption::init_test_keys();
    let sealed = |name: &str, value: &str| {
      encryption::seal(value, VARIABLE_VALUE, name).unwrap()
    };
    let references = References::new(
      &[
        doc! { "name": "HOST", "value": "ntfy.sh", "is_secret": false },
        doc! { "name": "BOTH", "value": "x-[[TOKEN]]", "is_secret": false },
        doc! { "name": "TOKEN", "value": sealed("TOKEN", "t0k"), "is_secret": true },
        // The flag was changed in the database.
        doc! { "name": "FLAG", "value": sealed("FLAG", "f1ag"), "is_secret": false },
        // Encrypted as another one, so it can't be decrypted.
        doc! { "name": "MOVED", "value": sealed("TOKEN", "t0k"), "is_secret": true },
        doc! { "name": "EMPTY", "value": "", "is_secret": false },
        doc! { "name": "no value" },
      ],
      HashMap::from(
        [("TOKEN", "config"), ("CONFIG", "c0nf")]
          .map(|(name, value)| (name.into(), value.into())),
      ),
    );
    for (url, expected) in [
      ("https://[[HOST]]/a", Some("https://ntfy.sh/a")),
      ("https://[[HOST]]/[[TOKEN]]", Some("https://ntfy.sh/t0k")),
      ("https://a/[[BOTH]]", Some("https://a/x-t0k")),
      ("https://a/[[FLAG]]", Some("https://a/f1ag")),
      ("https://a/[[CONFIG]]", Some("https://a/c0nf")),
      ("https://a/[[MOVED]]", None),
      ("https://a/[[HOST]]/[[MISSING]]", None),
      ("https://a/[[HOST", None),
      ("https://a/[[no value]]", None),
      ("[[EMPTY]]", None),
    ] {
      assert_eq!(
        references.fill_in(url).as_deref(),
        expected,
        "{url}"
      );
    }
  }
}
