//! The search terms of a log search (SearchContainerLog), as Core
//! sends them to Periphery.

use komodo_client::entities::SearchCombinator;

/// The `terms` as sent to Periphery, and as they were typed if that
/// is not the same.
///
/// A Periphery before 3.0 pipes the log into `grep`. One before 2.4
/// puts the `Or` pattern (`terms.join("|")`) right after `grep -E`,
/// where a pattern beginning with `-` is read as grep options
/// (`-rIetoken` searches its working directory instead of the log,
/// K5-1). So the first term's leading `-` is sent as `[-]`: the same
/// regex for `grep -E`, which can't begin an option, and as harmless
/// behind the `-e` of a 2.4 one. Only the first term needs it, the
/// others follow a `|`.
///
/// The `And` pattern needs nothing: such a Periphery wraps the terms as
/// `^(?=.*term)...`, which begins with `^` whatever the first term.
///
/// One from 3.0 on searches itself and takes the typed terms. A term
/// which is no valid regular expression (`-main(`) is plain text to
/// it, and as `[-]main(` would never be found.
pub fn periphery_log_search_terms(
  terms: Vec<String>,
  combinator: SearchCombinator,
) -> (Vec<String>, Option<Vec<String>>) {
  if let (SearchCombinator::Or, Some(first)) =
    (combinator, terms.first())
    && let Some(rest) = first.strip_prefix('-')
  {
    let mut for_grep = terms.clone();
    for_grep[0] = format!("[-]{rest}");
    return (for_grep, Some(terms));
  }
  (terms, None)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn terms(terms: &[&str]) -> Vec<String> {
    terms.iter().map(|term| term.to_string()).collect()
  }

  /// K5-1: no `Or` pattern Core sends begins with `-`, so an older
  /// Periphery's `grep -E <pattern>` never reads it as options.
  #[test]
  fn a_leading_dash_never_reaches_grep_as_an_option() {
    use SearchCombinator::*;
    for (sent, expected) in [
      (["-rIetoken"].as_slice(), ["[-]rIetoken"].as_slice()),
      (&["--verbose", "-x"], &["[-]-verbose", "-x"]),
      (&["-f/etc/passwd"], &["[-]f/etc/passwd"]),
      (&["-"], &["[-]"]),
      (&["error", "-x"], &["error", "-x"]),
      (&["a-b"], &["a-b"]),
      (&[" -r"], &[" -r"]),
      (&[], &[]),
    ] {
      let (sent_terms, typed) =
        periphery_log_search_terms(terms(sent), Or);
      assert_eq!(sent_terms, terms(expected), "{sent:?}");
      // As typed for a Periphery which doesn't use grep.
      assert_eq!(typed.unwrap_or(sent_terms.clone()), terms(sent));
      assert!(!sent_terms.join("|").starts_with('-'), "{sent:?}");
      // The And pattern begins with `^(` whatever the terms.
      assert_eq!(
        periphery_log_search_terms(terms(sent), And),
        (terms(sent), None)
      );
    }
  }
}
