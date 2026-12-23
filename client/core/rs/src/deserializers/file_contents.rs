use serde::{Deserializer, de::Visitor};

use crate::entities::is_encrypted_value;

/// Using this ensures the file contents end with trailing '\n'.
/// A value stored encrypted is left as it is, to be decrypted
/// after reading.
pub fn file_contents_deserializer<'de, D>(
  deserializer: D,
) -> Result<String, D::Error>
where
  D: Deserializer<'de>,
{
  deserializer.deserialize_any(FileContentsVisitor)
}

struct FileContentsVisitor;

impl Visitor<'_> for FileContentsVisitor {
  type Value = String;

  fn expecting(
    &self,
    formatter: &mut std::fmt::Formatter,
  ) -> std::fmt::Result {
    write!(formatter, "string")
  }

  fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
  where
    E: serde::de::Error,
  {
    if is_encrypted_value(v) {
      return Ok(v.to_string());
    }
    let out = v.trim_end().to_string();
    if out.is_empty() {
      Ok(out)
    } else {
      Ok(out + "\n")
    }
  }
}

#[cfg(test)]
mod tests {
  use serde::Deserialize;

  #[derive(Deserialize)]
  struct Fields {
    #[serde(deserialize_with = "super::file_contents_deserializer")]
    file_contents: String,
  }

  #[test]
  fn contents_end_with_a_line_break() {
    let fields =
      serde_json::from_value::<Fields>(serde_json::json!({
        "file_contents": "services: {}  \n\n",
      }))
      .unwrap();
    assert_eq!(fields.file_contents, "services: {}\n");
    let fields =
      serde_json::from_value::<Fields>(serde_json::json!({
        "file_contents": "  ",
      }))
      .unwrap();
    assert_eq!(fields.file_contents, "");
  }

  /// A value stored encrypted is left as it is.
  #[test]
  fn encrypted_values_are_left_as_they_are() {
    let sealed =
      "enc:v1:0123456789abcdef:abc:$xchacha20poly1305$xyz=";
    let fields =
      serde_json::from_value::<Fields>(serde_json::json!({
        "file_contents": sealed,
      }))
      .unwrap();
    assert_eq!(fields.file_contents, sealed);
  }
}
