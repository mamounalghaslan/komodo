use std::collections::VecDeque;

/// How much of the start of a stream is kept.
const CAPTURE_HEAD_BYTES: usize = 64 * 1024;
/// How much of the end of a stream is kept.
const CAPTURE_TAIL_BYTES: usize = 2 * 1024 * 1024;

/// The first [CAPTURE_HEAD_BYTES] and the last [CAPTURE_TAIL_BYTES]
/// of a stream, and how much was left out between them.
///
/// Uncapped, the log of a container which writes long lines would be
/// larger than the 16 MiB a transport message can be, and none of it
/// would arrive. The log is pushed as it is read, part by part, so this
/// and the part it is at are all of it that is held in memory.
#[derive(Default)]
pub struct Capture {
  head: Vec<u8>,
  tail: VecDeque<u8>,
  omitted: u64,
}

impl Capture {
  pub fn push(&mut self, mut bytes: &[u8]) {
    let head_room = CAPTURE_HEAD_BYTES - self.head.len();
    if head_room > 0 {
      let to_head = head_room.min(bytes.len());
      self.head.extend_from_slice(&bytes[..to_head]);
      bytes = &bytes[to_head..];
    }
    // More than the tail holds: only its end can stay.
    if bytes.len() > CAPTURE_TAIL_BYTES {
      let skipped = bytes.len() - CAPTURE_TAIL_BYTES;
      self.omitted += (self.tail.len() + skipped) as u64;
      self.tail.clear();
      bytes = &bytes[skipped..];
    }
    self.tail.extend(bytes);
    let excess = self.tail.len().saturating_sub(CAPTURE_TAIL_BYTES);
    if excess > 0 {
      self.tail.drain(..excess);
      self.omitted += excess as u64;
    }
  }

  pub fn into_string(self) -> String {
    let Capture {
      mut head,
      tail,
      omitted,
    } = self;
    if omitted == 0 {
      head.extend(tail);
      return String::from_utf8_lossy(&head).into_owned();
    }
    let (front, back) = tail.as_slices();
    let mut tail = Vec::with_capacity(front.len() + back.len());
    tail.extend_from_slice(front);
    tail.extend_from_slice(back);
    format!(
      "{}\n\n... {omitted} bytes omitted, the start and the end are kept ...\n\n{}",
      String::from_utf8_lossy(&head),
      String::from_utf8_lossy(&tail)
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn captures_keep_start_and_end() {
    // Small: as is, across pushes.
    let mut capture = Capture::default();
    capture.push(b"hello ");
    capture.push(b"world");
    assert_eq!(capture.into_string(), "hello world");

    // Large, in pieces of every size.
    let total = CAPTURE_HEAD_BYTES + CAPTURE_TAIL_BYTES + 1000;
    let bytes = (0..total)
      .map(|i| b'a' + (i % 26) as u8)
      .collect::<Vec<_>>();
    for piece in [1, 7, 4096, CAPTURE_TAIL_BYTES + 5, total] {
      let mut capture = Capture::default();
      for chunk in bytes.chunks(piece) {
        capture.push(chunk);
      }
      let text = capture.into_string();
      let head =
        String::from_utf8_lossy(&bytes[..CAPTURE_HEAD_BYTES]);
      let tail =
        String::from_utf8_lossy(&bytes[total - CAPTURE_TAIL_BYTES..]);
      assert!(text.starts_with(head.as_ref()), "{piece}");
      assert!(text.ends_with(tail.as_ref()), "{piece}");
      assert!(text.contains("... 1000 bytes omitted"), "{piece}");
    }
  }
}
