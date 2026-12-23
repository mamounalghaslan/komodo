use anyhow::anyhow;
use komodo_client::entities::{
  SearchCombinator,
  docker::container::{Container, ContainerStats},
  update::Log,
};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};

//

#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(Container)]
#[error(anyhow::Error)]
pub struct InspectContainer {
  pub name: String,
}

//

#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(Log)]
#[error(anyhow::Error)]
pub struct GetContainerLog {
  pub name: String,
  #[serde(default = "default_tail")]
  pub tail: u64,
  /// Enable `--timestamps`
  #[serde(default)]
  pub timestamps: bool,
}

fn default_tail() -> u64 {
  50
}

//

#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(Log)]
#[error(anyhow::Error)]
pub struct GetContainerLogSearch {
  pub name: String,
  /// What an agent before 3.0 searches for. It gives the terms to
  /// `grep`, so Core changes one which `grep` would take for options.
  pub terms: Vec<String>,
  /// The terms as they were typed, where Core changed `terms`. An
  /// agent before 3.0 doesn't know this field and leaves it out.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub typed_terms: Option<Vec<String>>,
  #[serde(default)]
  pub combinator: SearchCombinator,
  #[serde(default)]
  pub invert: bool,
  /// Enable `--timestamps`
  #[serde(default)]
  pub timestamps: bool,
}

/// How many terms a log can be searched for at once.
pub const MAX_SEARCH_TERMS: usize = 10;

/// How many characters a search term can have.
pub const MAX_SEARCH_TERM_LENGTH: usize = 500;

/// Refuses more or longer terms than an agent searches for. Core
/// checks this before it asks one, the agent for a Core which
/// doesn't.
pub fn check_search_terms(terms: &[String]) -> anyhow::Result<()> {
  if terms.len() > MAX_SEARCH_TERMS {
    return Err(anyhow!(
      "A log can be searched for at most {MAX_SEARCH_TERMS} terms at once, not {}",
      terms.len()
    ));
  }
  let longest = terms.iter().map(|term| term.chars().count()).max();
  if let Some(length) = longest
    && length > MAX_SEARCH_TERM_LENGTH
  {
    return Err(anyhow!(
      "A search term can have at most {MAX_SEARCH_TERM_LENGTH} characters, not {length}"
    ));
  }
  Ok(())
}

//

#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(ContainerStats)]
#[error(anyhow::Error)]
pub struct GetContainerStats {
  pub name: String,
}
