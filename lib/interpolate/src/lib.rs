use std::collections::{HashMap, HashSet};

use anyhow::Context;

pub struct Interpolator<'a> {
  variables: Option<&'a HashMap<String, String>>,
  secrets: &'a HashMap<String, String>,
  pub secret_replacers: HashSet<(String, String)>,
}

impl<'a> Interpolator<'a> {
  pub fn new(
    variables: Option<&'a HashMap<String, String>>,
    secrets: &'a HashMap<String, String>,
  ) -> Interpolator<'a> {
    Interpolator {
      variables,
      secrets,
      secret_replacers: Default::default(),
    }
  }

  /// Interpolates the variables, then the secrets, into `target`.
  ///
  /// The error never includes the text of `target`: it can hold
  /// secret values in plaintext, and errors end up in logs. Callers
  /// name the field instead.
  pub fn interpolate_string(
    &mut self,
    target: &mut String,
  ) -> anyhow::Result<&mut Self> {
    if target.is_empty() {
      return Ok(self);
    }

    // first pass - variables
    let res = if let Some(variables) = self.variables {
      let (res, _) = svi::interpolate_variables(
        target,
        variables,
        svi::Interpolator::DoubleBrackets,
        false,
      )
      .context("failed to interpolate variables")?;
      res
    } else {
      target.to_string()
    };

    // second pass - secrets
    let (res, more_replacers) = svi::interpolate_variables(
      &res,
      self.secrets,
      svi::Interpolator::DoubleBrackets,
      false,
    )
    .context("failed to interpolate secrets")?;
    // Filter out empty values, they cannot be
    // meaningfully replaced in logs and would garble them.
    self.secret_replacers.extend(
      more_replacers
        .into_iter()
        .filter(|(value, _)| !value.is_empty()),
    );

    // Set with result
    *target = res;

    Ok(self)
  }
}

/// Replaces each secret value in `text` with its `<NAME>`
/// placeholder, like [svi::replace_in_string], but longest value
/// first. The replacers come out of sets, in any order, and a secret
/// replaced before a longer one containing it (`admin` before
/// `admin:<password hash>`) leaves the rest of the longer one in
/// plaintext.
pub fn replace_secrets<'a>(
  text: &str,
  replacers: impl IntoIterator<Item = &'a (String, String)>,
) -> String {
  svi::replace_in_string(text, longest_first(replacers))
}

/// The replacers to apply in order, longest value first. Empty
/// values are left out: they would put the placeholder between
/// every char.
fn longest_first<'a>(
  replacers: impl IntoIterator<Item = &'a (String, String)>,
) -> Vec<&'a (String, String)> {
  let mut replacers = replacers
    .into_iter()
    .filter(|(value, _)| !value.is_empty())
    .collect::<Vec<_>>();
  // Equal lengths are ordered too, so the result
  // never depends on the order they came in.
  replacers
    .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
  replacers
}

#[cfg(test)]
mod tests {
  use super::*;

  fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
      .iter()
      .map(|(name, value)| (name.to_string(), value.to_string()))
      .collect()
  }

  /// A variable holding `[[` makes the second pass fail to parse:
  /// the error must not quote the text, nor what was put into it.
  #[test]
  fn errors_never_quote_the_text() {
    let secrets = map(&[("TOKEN", "t0k3n")]);
    let mut target = String::from("a=x[[y");
    let e = Interpolator::new(Some(&HashMap::new()), &secrets)
      .interpolate_string(&mut target)
      .err()
      .unwrap();
    let message = format!("{e:#} {e:?}");
    assert!(
      message.starts_with("failed to interpolate variables"),
      "{message}"
    );
    assert!(message.contains("no closing tags"), "{message}");
    assert!(!message.contains("a=x"), "{message}");

    let variables = map(&[("PASS", "Tq8[[vR2!")]);
    let mut target = String::from("[[PASS]]");
    let e = Interpolator::new(Some(&variables), &secrets)
      .interpolate_string(&mut target)
      .err()
      .unwrap();
    let message = format!("{e:#} {e:?}");
    assert!(
      message.starts_with("failed to interpolate secrets"),
      "{message}"
    );
    assert!(!message.contains("Tq8"), "{message}");
  }

  #[test]
  fn interpolates_variables_then_secrets() {
    let variables = map(&[("HOST", "db.lan")]);
    let secrets = map(&[("PASSWORD", "hunter2"), ("EMPTY", "")]);
    let mut target =
      String::from("postgres://u:[[PASSWORD]]@[[HOST]]/[[EMPTY]]");
    let mut interpolator =
      Interpolator::new(Some(&variables), &secrets);
    interpolator.interpolate_string(&mut target).unwrap();
    assert_eq!(target, "postgres://u:hunter2@db.lan/");
    // Empty values can't be replaced back in logs.
    assert_eq!(
      interpolator.secret_replacers,
      HashSet::from([(
        String::from("hunter2"),
        String::from("PASSWORD")
      )])
    );
  }

  fn replacers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
      .iter()
      .map(|(value, name)| (value.to_string(), name.to_string()))
      .collect()
  }

  /// A secret contained in another is replaced after it, whatever
  /// order the replacers come in, so none of the longer one stays.
  #[test]
  fn secrets_are_replaced_longest_first() {
    let user = ("admin", "BASIC_AUTH_USER");
    let auth = ("admin:$apr1$Qx..$hash", "BASIC_AUTH");
    let text = "user admin, auth admin:$apr1$Qx..$hash";
    let expected = "user <BASIC_AUTH_USER>, auth <BASIC_AUTH>";
    assert_eq!(
      replace_secrets(text, &replacers(&[user, auth])),
      expected
    );
    assert_eq!(
      replace_secrets(text, &replacers(&[auth, user])),
      expected
    );
    // The interpolator hands them over in a set.
    let set = replacers(&[user, auth])
      .into_iter()
      .collect::<std::collections::HashSet<_>>();
    assert_eq!(replace_secrets(text, &set), expected);
  }

  #[test]
  fn empty_secret_values_are_skipped() {
    assert_eq!(
      replace_secrets(
        "abc hunter2",
        &replacers(&[("", "EMPTY"), ("hunter2", "PASSWORD")])
      ),
      "abc <PASSWORD>"
    );
  }
}
