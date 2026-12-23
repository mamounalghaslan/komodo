use std::time::Duration;

/// Controls for how a command is executed.
#[derive(Clone, Default)]
pub struct CommandOptions {
  /// Kill the command if this duration elapses before it finishes.
  /// It is spawned in its own process group then, so that the entire
  /// group (the command and any descendants it spawned) is killed,
  /// not just the direct child.
  pub timeout: Option<Duration>,
}

impl CommandOptions {
  pub fn timeout(
    mut self,
    timeout: impl Into<Option<Duration>>,
  ) -> Self {
    self.timeout = timeout.into();
    self
  }
}
