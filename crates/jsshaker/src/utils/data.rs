use rustc_hash::{FxHashMap, FxHashSet};

use crate::dep::DepAtom;

#[derive(Default)]
pub struct ExtraData {
  pub(crate) iterator_value_reads: FxHashSet<DepAtom>,
  pub(crate) statement_vecs: FxHashMap<DepAtom, StatementVecData>,
  pub(crate) do_while: FxHashMap<DepAtom, DoWhileData>,
}

#[derive(Debug, Default)]
pub struct StatementVecData {
  pub last_stmt: Option<usize>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DoWhileData {
  pub need_test: bool,
  pub need_loop: bool,
}
