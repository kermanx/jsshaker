mod annotation;
pub mod ast;
pub mod box_bump;
mod callee_info;
mod data;
pub mod effect_builder;
mod f64_with_eq;
mod found;
mod get_two_mut;
pub mod private_identifier_name;
pub mod ptr_idx;
pub mod skip_hash_eq;
pub mod snapshot_vec;
mod symbol_id;
pub mod version;

pub use callee_info::*;
pub use data::*;
pub use f64_with_eq::*;
pub use found::*;
pub use get_two_mut::*;

/// Parses the decimal property key of a nonnegative integer without coercion.
pub(crate) fn parse_canonical_index(key: &str) -> Option<usize> {
  match key.as_bytes().first()? {
    b'0' if key == "0" => Some(0),
    b'1'..=b'9' => key.parse().ok(),
    _ => None,
  }
}
