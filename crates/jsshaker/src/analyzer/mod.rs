mod budget;
pub mod conditional;
pub mod exhaustive;
mod factory;
mod operations;
mod post;
mod pre;
pub mod rw_tracking;

use std::cell::RefCell;
use std::collections::BTreeSet;

pub(crate) use budget::MAX_DEPTH;
use conditional::ConditionalDataMap;
use exhaustive::ExhaustiveCallback;
pub use factory::Factory;
use oxc::{
  allocator::Allocator,
  span::{GetSpan, Span},
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
  TreeShakeConfig,
  analyzer::rw_tracking::ReadWriteTarget,
  builtins::Builtins,
  dep::{AssocDepMap, IncludedAtoms},
  folding::ConstantFolder,
  mangling::Mangler,
  module::{ModuleId, Modules},
  scope::{Scoping, call_scope::SpecializationMap},
  utils::ExtraData,
  value::{
    BodyQueues, FnStats, FunctionValue, PendingBodies, ReceiverSummaries,
    literal::symbol::SymbolRegistry,
  },
  vfs::Vfs,
};

pub struct Analyzer<'a> {
  pub vfs: Box<dyn Vfs>,
  pub config: &'a TreeShakeConfig,
  pub allocator: &'a Allocator,
  pub factory: &'a Factory<'a>,

  pub modules: Modules<'a>,
  pub builtins: Builtins<'a>,

  pub current_module: ModuleId,
  pub span_stack: Vec<Span>,
  pub scoping: Scoping<'a>,

  pub data: ExtraData,
  pub(crate) replay_reads: exhaustive::ReplayReads<'a>,
  pub exhaustive_callbacks: FxHashMap<ReadWriteTarget<'a>, FxHashSet<ExhaustiveCallback<'a>>>,
  pub included_atoms: IncludedAtoms,
  pub assoc_deps: AssocDepMap<'a>,
  pub conditional_data: ConditionalDataMap<'a>,
  // pub loop_data: LoopDataMap<'a>,
  pub folder: ConstantFolder<'a>,
  pub mangler: Mangler<'a>,
  // Replaying an invalidated callback starts a separate call chain.
  pub callback_base: Option<usize>,
  // The call that exposed an active function is not a recursive caller
  // of its independently analyzed, unrestricted body.
  pub(crate) publication_base: usize,
  pub(crate) summarize_callbacks: bool,
  pub(crate) pending_bodies: PendingBodies<'a>,
  pub(crate) body_queues: BodyQueues<'a>,
  pub(crate) receiver_summaries: ReceiverSummaries<'a>,
  pub(crate) replay_sites: Option<SpecializationMap<'a>>,
  pub(crate) callback_cf_base: usize,
  pub widening_base: usize,
  pub(crate) specialization_base: Option<usize>,
  /// Call depth at the current union alternative and whether it is being replayed.
  pub(crate) dispatch_arm: Option<(usize, bool)>,
  pub(crate) refinement_budget: Option<u8>,
  pub(crate) deferred_calls: Option<Vec<&'a FunctionValue<'a>>>,
  pub pending_deps: FxHashSet<ExhaustiveCallback<'a>>,
  pub(crate) budget: budget::AnalysisBudget,
  pub diagnostics: BTreeSet<String>,
  aborted: bool,
  pub fn_stats: Option<RefCell<FnStats>>,
  pub symbol_registry: SymbolRegistry<'a>,
}

impl<'a> Analyzer<'a> {
  pub fn new_in(vfs: Box<dyn Vfs>, config: &'a TreeShakeConfig, allocator: &'a Allocator) -> Self {
    let factory = allocator.alloc(Factory::new(allocator, config));
    let scoping = Scoping::new(factory);
    let mangler = Mangler::new(config.mangling.is_some(), factory);
    Analyzer {
      vfs,
      config,
      allocator,
      factory,

      modules: Modules::default(),
      builtins: Builtins::new(config, factory),
      symbol_registry: SymbolRegistry::default(),

      current_module: ModuleId::new(0),
      span_stack: vec![],
      scoping,

      data: Default::default(),
      replay_reads: Default::default(),
      exhaustive_callbacks: Default::default(),
      included_atoms: Default::default(),
      assoc_deps: Default::default(),
      conditional_data: Default::default(),
      // loop_data: Default::default(),
      folder: ConstantFolder::new(allocator),
      mangler,
      callback_base: None,
      publication_base: 0,
      summarize_callbacks: false,
      pending_bodies: Default::default(),
      body_queues: Default::default(),
      receiver_summaries: FxHashMap::default(),
      replay_sites: None,
      callback_cf_base: 0,
      widening_base: 0,
      specialization_base: None,
      dispatch_arm: None,
      refinement_budget: None,
      deferred_calls: None,
      pending_deps: Default::default(),
      budget: Default::default(),
      diagnostics: Default::default(),
      aborted: false,
      fn_stats: config.enable_fn_stats.then(|| RefCell::new(FnStats::new())),
    }
  }

  pub fn throw_builtin_error(&mut self, message: impl Into<String>) {
    if self.exit_by_throw(false) == 0 {
      self.add_diagnostic(message);
    }
  }

  pub(crate) fn abort_analysis(&mut self, message: impl Into<String>) {
    if !self.aborted {
      self.aborted = true;
      self.diagnostics.insert(message.into());
    }
  }

  pub(crate) fn analysis_aborted(&self) -> bool {
    self.aborted
  }

  pub fn add_diagnostic(&mut self, message: impl Into<String>) {
    if !self.span_stack.is_empty() {
      self.diagnostics.insert(format!("{} at {}", message.into(), self.format_current_span()));
    } else {
      self.diagnostics.insert(message.into());
    }
  }

  pub fn current_span(&self) -> Span {
    *self.span_stack.last().unwrap()
  }

  pub fn format_current_span(&self) -> String {
    let path = self.module_info().path;
    let span = self.current_span();
    let start = self.line_index().line_col(span.start.into());
    let end = self.line_index().line_col(span.end.into());
    format!("{}:{}:{}-{}:{}", path, start.line + 1, start.col + 1, end.line + 1, end.col + 1)
  }

  pub fn push_span(&mut self, node: &impl GetSpan) {
    self.span_stack.push(node.span());
  }

  pub fn pop_span(&mut self) {
    self.span_stack.pop();
  }
}
