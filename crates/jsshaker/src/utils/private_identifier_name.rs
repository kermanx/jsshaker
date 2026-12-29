use crate::value::PropertyKeyValue;

const PRIVATE_IDENTIFIER_PREFIX: &str = "__#private__";

pub fn escape_private_identifier_name(name: &str, scope_id: (usize, u32)) -> String {
  format!("{}{}_{}_{}", PRIVATE_IDENTIFIER_PREFIX, scope_id.0, scope_id.1, name)
}

pub fn unescape_private_identifier_name(name: &str) -> &str {
  let Some(stripped) = name.strip_prefix(PRIVATE_IDENTIFIER_PREFIX) else { return name };
  let Some((_, rest)) = stripped.split_once('_') else { return name };
  let Some((_, actual_name)) = rest.split_once('_') else { return name };
  actual_name
}

impl<'a> PropertyKeyValue<'a> {
  pub fn is_private_identifier(&self) -> bool {
    match self {
      PropertyKeyValue::String(s) => s.starts_with(PRIVATE_IDENTIFIER_PREFIX),
      PropertyKeyValue::Symbol(_) => false,
    }
  }
}
