//! Why something failed, as an alert says it. An alert goes to a chat
//! channel, while the full errors stay in Komodo: on the Server, and
//! in the texts of the Updates, which are stored encrypted.

/// The most characters of a reason.
const MAX_CHARS: usize = 200;

/// Shown in place of what may be a key.
const HIDDEN: &str = "<hidden>";

/// From this length on, a word of only the characters of a key is
/// taken for one. A public key has 44, a private key more.
const KEY_CHARS: usize = 40;

/// The first line of an error, without the login or token an address
/// in it may have, and without keys.
pub fn short_reason(error: &str) -> String {
  let line = error
    .lines()
    .find(|line| !line.trim().is_empty())
    .unwrap_or_default();
  let line = line
    .split_whitespace()
    .map(shown_word)
    .collect::<Vec<_>>()
    .join(" ");
  if line.chars().count() <= MAX_CHARS {
    return line;
  }
  let mut cut = line.chars().take(MAX_CHARS - 1).collect::<String>();
  cut.push('…');
  cut
}

fn shown_word(word: &str) -> String {
  if let Some((scheme, address)) = word.split_once("://") {
    let host =
      address.rsplit_once('@').map_or(address, |(_, host)| host);
    let host = host.split(['?', '#']).next().unwrap_or_default();
    return format!("{scheme}://{host}");
  }
  let of_a_key =
    |c: char| c.is_ascii_alphanumeric() || "+/=._-".contains(c);
  // A path, as errors quote them.
  if word.starts_with("\"/") {
    return word.to_string();
  }
  if word
    .split(|c| !of_a_key(c))
    .any(|part| part.len() >= KEY_CHARS)
  {
    return HIDDEN.to_string();
  }
  word.to_string()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reasons_are_short_and_hold_no_secrets() {
    let key = "A7mQp2vX9sLk4tYb1nRc8wZe5uHj3gFd6oIa0rTqVxE=";
    for (error, reason) in [
      (
        "Failed to connect to websocket | url: ws://10.0.0.5:8120/",
        "Failed to connect to websocket | url: ws://10.0.0.5:8120/",
      ),
      (
        "url: wss://admin:p4ss@w0rd@host:8120/?token=abc failed",
        "url: wss://host:8120/ failed",
      ),
      ("\nfirst line\nsecond line", "first line"),
      (
        "\"/backups/2027-01-05_01-00-00/a-very-long-folder-name\" is incomplete",
        "\"/backups/2027-01-05_01-00-00/a-very-long-folder-name\" is incomplete",
      ),
      ("", ""),
    ] {
      assert_eq!(short_reason(error), reason);
    }
    for error in [
      format!("{key} is invalid"),
      format!("the key ({key}) is invalid"),
      format!("key {key}.{key}, is invalid"),
    ] {
      let reason = short_reason(&error);
      assert!(!reason.contains("A7mQp2vX"), "{reason}");
      assert!(reason.contains("invalid"), "{reason}");
    }
    let long = short_reason(&"é ".repeat(500));
    assert_eq!(long.chars().count(), MAX_CHARS);
    assert!(long.ends_with('…'));
  }
}
