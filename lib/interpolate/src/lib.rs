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
}
