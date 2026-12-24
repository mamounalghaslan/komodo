use crate::entities::server::ServerActionState;

/// Whether an execution is in progress on the resource. While
/// it is, `ActionState::update` refuses to start another one.
///
/// Every flag / counter of an action state marks an execution in
/// progress, so every one of them must make it busy: an execution
/// let through alongside another one also resets the other's flag
/// when its guard drops (see the test below).
pub trait Busy {
  fn busy(&self) -> bool;
}

impl Busy for ServerActionState {
  fn busy(&self) -> bool {
    self.scanning_disk || self.cleaning_disk || self.rotating_keys
  }
}

#[cfg(test)]
mod tests {
  use serde::{Serialize, de::DeserializeOwned};
  use serde_json::Value;

  use super::*;

  /// Sets each field of the action state on its own (`true`, or `1`
  /// for a counter), and checks it makes the state busy. Reads the
  /// fields off the serialized state, so a field added later is
  /// checked too.
  fn assert_every_field_busy<
    S: Busy + Default + Serialize + DeserializeOwned,
  >(
    name: &str,
  ) {
    assert!(!S::default().busy(), "{name}: default state is busy");
    let Value::Object(fields) =
      serde_json::to_value(S::default()).unwrap()
    else {
      panic!("{name}: not serialized as an object");
    };
    for (field, value) in &fields {
      let set = match value {
        Value::Bool(_) => Value::Bool(true),
        Value::Number(_) => Value::from(1),
        other => panic!("{name}.{field}: unexpected value {other}"),
      };
      let mut state = fields.clone();
      state.insert(field.clone(), set);
      let state: S =
        serde_json::from_value(Value::Object(state)).unwrap();
      assert!(state.busy(), "{name}.{field} doesn't make it busy");
    }
  }

  #[test]
  fn every_action_state_field_makes_busy() {
    assert_every_field_busy::<ServerActionState>("Server");
  }
}
