mod arguments;
pub mod bound;
mod builtin;
pub mod cache;
pub mod call;
pub mod stats;

use std::cell::{Cell, OnceCell};

use oxc::span::GetSpan;
use rustc_hash::FxHashMap;

use super::{
  AbstractIterator, EnumeratedProperties, LiteralValue, ObjectId, ObjectPrototype, ObjectValue,
  PropertyKeyValue, TypeofResult, ValueTrait, cacheable::Cacheable, escaped,
};
use crate::{
  analyzer::{
    Analyzer, Factory,
    rw_tracking::{ReadWriteTarget, TrackReadCacheable},
  },
  builtin_string,
  dep::{Dep, DepAtom, LazyDep},
  entity::Entity,
  scope::{VariableScopeId, call_scope::MAX_SPECIALIZATIONS},
  utils::{CalleeInfo, CalleeInstanceId, CalleeNode, ast::AstKind2},
  value::{
    UnionHint,
    cache::{FnCache, FnCacheTrackDeps},
    react_element::ComponentFrame,
  },
};
pub use arguments::*;
pub use builtin::*;
pub use stats::FnStats;

pub(crate) struct PreparedBody<'a> {
  deps: &'a FnCacheTrackDeps<'a>,
  this: Entity<'a>,
  args: ArgumentsValue<'a>,
}

pub(crate) type PendingBodies<'a> = FxHashMap<CalleeInstanceId, PreparedBody<'a>>;

pub(crate) type BodyQueues<'a> =
  FxHashMap<VariableScopeId, Vec<(&'a FunctionValue<'a>, Entity<'a>, ArgumentsValue<'a>)>>;

pub(crate) type ReceiverSummaries<'a> =
  FxHashMap<(CalleeInstanceId, ObjectId), FxHashMap<(DepAtom, usize), &'a FnCacheTrackDeps<'a>>>;

#[derive(Debug)]
pub struct FunctionValue<'a> {
  pub callee: CalleeInfo<'a>,
  pub lexical_scope: Option<VariableScopeId>,
  // The callback activation that allocated this closure, when present.
  created_in: Option<VariableScopeId>,
  in_long_chain: bool,
  pub finite_recursion: bool,
  pub statics: &'a ObjectValue<'a>,

  body_registered: Cell<bool>,
  body_included: Cell<Option<&'a FnCacheTrackDeps<'a>>>,

  cache: FnCache<'a>,
  returns_undefined: OnceCell<bool>,
  literal_returns: OnceCell<LazyDep<'a, DepAtom>>,
}

// Function.prototype has throwing accessors for caller and arguments.
// The initial name and length properties are also read-only. An own
// property may shadow a restriction, so leave the operation to the runtime.
fn may_be_restricted<'a>(analyzer: &Analyzer<'a>, key: Entity<'a>, write: bool) -> bool {
  key.test_typeof().contains(TypeofResult::String)
    && key.get_literals(analyzer).is_none_or(|keys| {
      keys.into_iter().any(|key| {
        let LiteralValue::String(name, _) = key else { return false };
        matches!(name.as_str(), "caller" | "arguments")
          || write && matches!(name.as_str(), "length" | "name")
      })
    })
}

impl<'a> ValueTrait<'a> for FunctionValue<'a> {
  fn include(&'a self, analyzer: &mut Analyzer<'a>) {
    // Exposing a function makes its result observable. Sharing the body
    // at a recursion cutoff alone does not.
    analyzer.include(self.literal_returns(analyzer));
    if self.register_body(analyzer) || self.reopen_for(analyzer.factory.unknown_arguments) {
      if let Some(queue) = &mut analyzer.deferred_calls {
        queue.push(self);
      } else {
        self.flush_body(analyzer);
      }
    }
    // A function used as a value exposes its signature. Calling it directly
    // only includes the body, so unused trailing parameters can still go.
    match self.callee.node {
      CalleeNode::Function(f) => analyzer.include_atom(AstKind2::FormalParameters(&f.params)),
      CalleeNode::ArrowFunctionExpression(f) => {
        analyzer.include_atom(AstKind2::FormalParameters(&f.params))
      }
      CalleeNode::ClassConstructor(class, _) => {
        analyzer.include_atom(AstKind2::ClassConstructor(class))
      }
      CalleeNode::BoundFunction(bound) => analyzer.include(bound.target),
      _ => {}
    }
    self.statics.include(analyzer);
  }

  fn unknown_mutate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) {
    self.include(analyzer);
    escaped::unknown_mutate(analyzer, dep);
  }

  fn get_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
  ) -> Entity<'a> {
    if may_be_restricted(analyzer, key, false) {
      // An uncalled function can still expose its strictness to the getter.
      if let CalleeNode::Function(f) = self.callee.node
        && f.has_use_strict_directive()
      {
        analyzer.include_atom(AstKind2::Function(f));
      }
      analyzer.include((dep, key));
      analyzer.global_effect();
    }
    self.statics.get_property(analyzer, self, dep, key)
  }

  fn set_property(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    key: Entity<'a>,
    value: Entity<'a>,
  ) {
    if may_be_restricted(analyzer, key, true) {
      analyzer.include(self);
      return escaped::set_property(analyzer, dep, key, value);
    }
    if self.callee.node.is_generator()
      && analyzer.op_strict_eq(key, builtin_string!("prototype"), true).0 == Some(true)
    {
      return escaped::set_property(analyzer, dep, key, value);
    }
    self.statics.set_property(analyzer, dep, key, value);
  }

  fn delete_property(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>, key: Entity<'a>) {
    self.statics.delete_property(analyzer, dep, key);
  }

  fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    self.statics.enumerate_properties(analyzer, self, dep)
  }

  fn call(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    if let Some(track_deps) = self.shared_body(analyzer, this, args) {
      return self.shared_return(analyzer, dep, this, &args, track_deps);
    }

    if self.check_recursion(analyzer, this.as_object()) {
      if self.summarize_receiver::<true>(analyzer, dep, this, args) {
        return self.widened_return(analyzer);
      }
      analyzer.global_effect();
      analyzer.include(dep);
      // Inclusion consumes return dependencies. The call at the limit can
      // still return, just like later calls to the already included body.
      self.include_body(analyzer, this, args);
      return self.widened_return(analyzer);
    }

    self.call_impl::<false>(analyzer, dep, this, args, false)
  }

  fn construct(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    args: ArgumentsValue<'a>,
  ) -> Entity<'a> {
    // Read the prototype before entering the body. Recursive constructors
    // can replace it, and a later call can reuse the same body summary.
    let prototype = self.get_prototype(analyzer, dep);
    if let Some(track_deps) = self.shared_body(analyzer, analyzer.factory.unknown, args) {
      analyzer.global_effect();
      analyzer.include(self.literal_returns(analyzer));
      track_deps.assoc::<false>(analyzer, dep, analyzer.factory.unknown, &args);
      return analyzer.factory.computed_unknown(prototype);
    }

    if self.check_recursion(analyzer, None) {
      analyzer.global_effect();
      analyzer.include(dep);
      analyzer.include(self.literal_returns(analyzer));
      self.include_body(analyzer, analyzer.factory.unknown, args);
      return analyzer.factory.computed_unknown(prototype);
    }

    self.construct_impl(analyzer, dep, args, prototype)
  }

  fn jsx(&'a self, analyzer: &mut Analyzer<'a>, props: Entity<'a>) -> Entity<'a> {
    // React constructs class components and invokes their lifecycle methods.
    if matches!(self.callee.node, CalleeNode::ClassConstructor(..)) {
      return escaped::jsx(self, analyzer, props);
    }
    let frame = (!self.finite_recursion)
      .then(|| ComponentFrame { id: self.statics.object_id(), callee: Some(&self.callee) });
    analyzer.render_component(self, frame, props)
  }

  fn r#await(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> Entity<'a> {
    escaped::r#await(analyzer, dep)
  }

  fn iterate(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> AbstractIterator<'a> {
    self.include(analyzer);
    escaped::iterate(analyzer, dep)
  }

  fn coerce_string(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    escaped::coerce_string(analyzer)
  }

  fn coerce_number(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    escaped::coerce_numeric(analyzer)
  }

  fn coerce_primitive(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.r#true
  }

  fn coerce_property_key(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    self.coerce_string(analyzer)
  }

  fn coerce_jsx_child(&'a self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    analyzer.factory.unknown
  }

  fn get_keys(
    &'a self,
    analyzer: &Analyzer<'a>,
    check_proto: bool,
  ) -> Option<Vec<(bool, Entity<'a>)>> {
    self.statics.get_keys(analyzer, check_proto)
  }

  fn get_constructor_prototype(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
  ) -> Option<(Dep<'a>, ObjectPrototype<'a>, ObjectPrototype<'a>)> {
    let prototype = self.get_prototype(analyzer, dep);
    Some((
      prototype.get_shallow_dep(analyzer.factory),
      ObjectPrototype::Custom(self.statics),
      if let Some(prototype) = prototype.as_object() {
        ObjectPrototype::Custom(prototype)
      } else {
        ObjectPrototype::Unknown(analyzer.factory.dep(prototype))
      },
    ))
  }

  fn as_object(&'a self) -> Option<&'a ObjectValue<'a>> {
    self.statics.as_object()
  }

  fn test_typeof(&self) -> TypeofResult {
    TypeofResult::Function
  }

  fn test_truthy(&self) -> Option<bool> {
    Some(true)
  }

  fn test_nullish(&self) -> Option<bool> {
    Some(false)
  }

  fn test_has_own(&self, key: PropertyKeyValue<'a>, check_proto: bool) -> Option<bool> {
    // Configurable own name and length are implicit. Absence from the
    // tracked statics does not prove that they were deleted.
    match (self.statics.test_has_own(key, check_proto), key) {
      (Some(false), PropertyKeyValue::String(key)) if matches!(key.as_str(), "name" | "length") => {
        None
      }
      (result, _) => result,
    }
  }

  fn get_union_hint(&self) -> UnionHint {
    UnionHint::Object
  }

  fn as_cacheable(&self, _factory: &Factory<'a>) -> Option<Cacheable<'a>> {
    Some(Cacheable::Function(self.callee.instance_id))
  }
}

impl<'a> FunctionValue<'a> {
  fn shared_return(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: &ArgumentsValue<'a>,
    track_deps: &FnCacheTrackDeps<'a>,
  ) -> Entity<'a> {
    analyzer.global_effect();
    track_deps.assoc::<false>(analyzer, dep, this, args);
    if analyzer.refinement_budget == Some(0) || !self.can_refine_return(analyzer, *args) {
      return self.widened_return(analyzer);
    }
    // Sibling calls through a chain of guards share a single work limit.
    let outer = analyzer.refinement_budget.is_none();
    *analyzer.refinement_budget.get_or_insert(MAX_SPECIALIZATIONS) -= 1;
    let result = self.call_impl::<false>(analyzer, dep, this, *args, false);
    if outer {
      analyzer.refinement_budget = None;
    }
    // The retained call still contains its argument literals.
    if let Some(crate::value::LiteralValue::String(text, _)) = result.get_literal(analyzer)
      && text.len() > analyzer.config.max_folding_string_length
    {
      return self.widened_return(analyzer);
    }
    result
  }

  // An escaped helper still needs its shared body. For a call with only
  // literal inputs, re-use normal call analysis to select its return arm.
  fn can_refine_return(&self, analyzer: &Analyzer<'a>, args: ArgumentsValue<'a>) -> bool {
    use oxc::ast::ast::{Expression, Statement};
    if !analyzer.config.advanced
      || args.rest.is_some()
      || args.elements.is_empty()
      || !args.elements.iter().all(|arg| arg.get_literal(analyzer).is_some())
    {
      return false;
    }
    let (params, body, expression) = match self.callee.node {
      CalleeNode::Function(f) if !f.r#async && !f.generator => {
        (&f.params, f.body.as_deref(), false)
      }
      CalleeNode::ArrowFunctionExpression(f) if !f.r#async => {
        (&f.params, Some(f.body.as_ref()), f.expression)
      }
      _ => return false,
    };
    let Some(body) = body else { return false };
    let result = match body.statements.as_slice() {
      [Statement::ReturnStatement(r)] => r.argument.as_ref(),
      [Statement::ExpressionStatement(e)] if expression => Some(&e.expression),
      _ => None,
    };
    params.rest.is_none()
      && params.items.iter().all(|p| p.initializer.is_none() && p.pattern.is_binding_identifier())
      && matches!(
        result,
        Some(Expression::ConditionalExpression(_) | Expression::LogicalExpression(_))
      )
      && !analyzer.scoping.call.iter().any(|frame| {
        frame.callee.module_id == self.callee.module_id && frame.callee.node == self.callee.node
      })
  }

  fn get_prototype(&'a self, analyzer: &mut Analyzer<'a>, dep: Dep<'a>) -> Entity<'a> {
    self.statics.get_property(analyzer, self, dep, builtin_string!("prototype"))
  }

  // A summary may be reused recursively before its first return, or
  // replayed after a caller has already consumed its result.
  pub(crate) fn literal_returns(&self, analyzer: &Analyzer<'a>) -> Option<LazyDep<'a, DepAtom>> {
    match self.callee.node {
      CalleeNode::Function(f) if !f.r#async && !f.generator => {}
      CalleeNode::ArrowFunctionExpression(f) if !f.r#async && !f.expression => {}
      _ => return None,
    }
    if *self.returns_undefined.get_or_init(|| self.callee.node.returns_undefined()) {
      return None;
    }
    Some(*self.literal_returns.get_or_init(|| analyzer.factory.lazy_dep(analyzer.factory.vec())))
  }

  // Entering a cycle through a different function can move the recursion
  // cutoff. Keep facts that hold for every possible invocation.
  fn widened_return(&self, analyzer: &Analyzer<'a>) -> Entity<'a> {
    if *self.returns_undefined.get_or_init(|| self.callee.node.returns_undefined()) {
      analyzer.factory.undefined
    } else {
      analyzer.factory.optional_computed(analyzer.factory.unknown, self.literal_returns(analyzer))
    }
  }

  // Escape or a recursion cutoff can later replace precise calls with a
  // shared summary. Replay previous readers and invalidate cached wrappers.
  fn track_specialization(&'a self, analyzer: &mut Analyzer<'a>) {
    let id = ReadWriteTarget::FunctionBody(self.callee.instance_id);
    analyzer.track_read(
      self.statics.cf_scope.0,
      id,
      Some(TrackReadCacheable::Callee { registered: &self.body_registered, depth: 1 }),
    );
  }

  fn register_body(&self, analyzer: &mut Analyzer<'a>) -> bool {
    if self.body_registered.replace(true) {
      return false;
    }
    let depth = analyzer.find_first_different_cf_scope(self.statics.cf_scope.0);
    analyzer.track_write(depth, ReadWriteTarget::FunctionBody(self.callee.instance_id));
    true
  }

  fn in_body_queue(&self, analyzer: &Analyzer<'a>) -> bool {
    (analyzer.summarize_callbacks || self.in_long_chain)
      && self.lexical_scope.is_some_and(|scope| analyzer.body_queues.contains_key(&scope))
  }

  fn publish_pending_inputs(
    &self,
    analyzer: &mut Analyzer<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) {
    // A sibling can mutate these inputs before returning, whether its
    // first traversal is pending or already finished.
    if self.in_body_queue(analyzer) {
      analyzer.include((this, args));
      return;
    }
    // A recursive call may supply a local object or closure before the
    // shared body has reached its first use of that parameter. The caller
    // can read the result of a synchronous write as soon as the call returns.
    let Some(depth) = analyzer.scoping.call.iter().rev().find_map(|frame| {
      (frame.callee.instance_id == self.callee.instance_id
        && frame.callsite == AstKind2::ENVIRONMENT)
        .then_some(frame.cf_scope_depth)
    }) else {
      return;
    };
    // Reads of objects from outside this invocation already subscribe to
    // later writes. Unknown values have no local state to invalidate.
    for input in std::iter::once(this).chain(args.elements.iter().copied()).chain(args.rest) {
      if input.test_nullish() != Some(true)
        && input.test_typeof().intersects(TypeofResult::Object | TypeofResult::Function)
        && !matches!(input.as_cacheable(analyzer.factory), Some(Cacheable::Unknown))
        && input
          .as_object()
          .is_none_or(|obj| analyzer.find_first_different_cf_scope(obj.cf_scope.0) > depth)
      {
        analyzer.include(input);
      }
    }
  }

  fn check_recursion(&self, analyzer: &Analyzer<'a>, receiver: Option<&ObjectValue<'a>>) -> bool {
    if self.finite_recursion {
      return false;
    }
    // Sibling summaries in one activation share a fixed point. Another
    // activation of the same factory has distinct captured bindings.
    if self.in_body_queue(analyzer)
      || self.in_long_chain && analyzer.specialization_base.is_some()
      || analyzer
        .replay_reads
        .at_recursion_limit(self.callee.instance_id, analyzer.config.max_recursion_depth)
    {
      return true;
    }
    // A widened callback may use a fresh recursion allowance. Nested
    // callbacks must not reset the same function's allowance indefinitely.
    let start = analyzer.recursion_start();
    let limit = analyzer.config.max_recursion_depth;
    let mut local_depth = 0;
    let mut total_depth = 0;
    for (i, scope) in analyzer.scoping.call.iter().enumerate().skip(start).rev() {
      if scope.callee.instance_id == self.callee.instance_id {
        total_depth += 1;
        // Multiple fresh callbacks can re-enter a pre-existing method
        // on the same locally allocated instance. They share its budget.
        let reentered = || {
          let (Some(root), Some(receiver)) = (analyzer.specialization_base, receiver) else {
            return false;
          };
          let owner = &analyzer.scoping.call[root];
          let outer = analyzer.scoping.variable.get(scope.body_variable_scope).this;
          self.created_in != Some(owner.body_variable_scope)
            && analyzer.find_first_different_cf_scope(receiver.cf_scope.0) > owner.cf_scope_depth
            && outer
              .and_then(|v| v.as_object())
              .is_some_and(|o| o.object_id() == receiver.object_id())
        };
        if i >= analyzer.widening_base || reentered() {
          local_depth += 1;
        }
        if local_depth >= limit || total_depth >= limit.saturating_mul(2) {
          return true;
        }
      }
    }
    false
  }

  // A recursion cutoff can prove trailing parameters absent. A different
  // arity, spread or escape upgrades that summary once to the full signature.
  fn reopen_for(&self, args: ArgumentsValue<'a>) -> bool {
    if self.body_included.get().is_some_and(|deps| !deps.covers(args)) {
      self.body_included.set(None);
      return true;
    }
    false
  }

  fn shared_body(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) -> Option<&'a FnCacheTrackDeps<'a>> {
    self.track_specialization(analyzer);
    // A registered sibling will run when its publication group drains. With
    // only primitive inputs it cannot call back into, or mutate, caller locals
    // through its arguments. Link those arguments now without nesting bodies.
    // A reopened signature has no pending traversal and must run immediately.
    if !self.reopen_for(args)
      && self.body_registered.get()
      && self.body_included.get().is_none()
      && !analyzer.summarize_callbacks
      && !self.in_long_chain
      && this.test_is_undefined() == Some(true)
      && args.rest.is_none()
      && args.elements.iter().all(|arg| {
        matches!(
          arg.as_cacheable(analyzer.factory),
          Some(Cacheable::Primitive(_) | Cacheable::Literal(_))
        )
      })
    {
      let id = self.callee.instance_id;
      if let Some(body) = analyzer.pending_bodies.get(&id) {
        return Some(body.deps);
      }
      let body =
        self.prepare_body(analyzer, analyzer.factory.unknown, analyzer.factory.unknown_arguments);
      let deps = body.deps;
      analyzer.pending_bodies.insert(id, body);
      return Some(deps);
    }
    self.flush_body(analyzer);
    let tracker = self.body_included.get()?;
    self.publish_pending_inputs(analyzer, this, args);
    Some(tracker)
  }

  // A synchronous sibling call needs the callee's argument dependencies
  // before it can read locals written by a callback passed into that call.
  pub(crate) fn flush_body(&'a self, analyzer: &mut Analyzer<'a>) {
    if self.body_registered.get() && self.body_included.get().is_none() {
      analyzer.with_callback_scope(|analyzer| {
        self.include_body(analyzer, analyzer.factory.unknown, analyzer.factory.unknown_arguments);
      });
    }
  }

  fn prepare_body(
    &self,
    analyzer: &mut Analyzer<'a>,
    mut this: Entity<'a>,
    mut args: ArgumentsValue<'a>,
  ) -> PreparedBody<'a> {
    // A function-wide summary may be reused at other call sites.
    args.source = None;
    // An unrestricted call needs one slot per named parameter and a joined tail.
    let count = match self.callee.node {
      CalleeNode::Function(f) => f.params.items.len(),
      CalleeNode::ArrowFunctionExpression(f) => f.params.items.len(),
      CalleeNode::ClassConstructor(_, data) => data
        .try_borrow()
        .ok()
        .and_then(|data| data.constructor)
        .map_or(0, |ctor| ctor.value.params.items.len()),
      _ => 0,
    };
    if args.rest.is_some() || args.elements.len() >= count {
      let (fixed, tail) = args.split_at(analyzer, count);
      args.elements =
        oxc::allocator::Vec::from_iter_in(fixed, analyzer.allocator).into_bump_slice();
      args.rest = Some(analyzer.factory.computed_unknown(tail));
    }
    let track_deps =
      FnCacheTrackDeps::wrap::<true>(analyzer, DepAtom::placeholder(), &mut this, &mut args);
    PreparedBody { deps: analyzer.allocator.alloc(track_deps), this, args }
  }

  pub fn include_body(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) {
    // A global effect at the recursion cutoff can replay a callback
    // that installs this summary before the original call resumes.
    if let Some(deps) = self.body_included.get()
      && deps.covers(args)
    {
      self.publish_pending_inputs(analyzer, this, args);
      deps.assoc::<false>(analyzer, analyzer.factory.no_dep, this, &args);
      return;
    }

    let inputs = (this, args);
    let PreparedBody { deps, this, args } = analyzer
      .pending_bodies
      .remove(&self.callee.instance_id)
      .unwrap_or_else(|| self.prepare_body(analyzer, this, args));
    self.body_included.set(Some(deps));

    // A callback exposed during its own call starts a separate chain.
    // A union arm can also hit a recursion cutoff while a sibling exposes
    // that callback. Both paths install the same shared body, so neither
    // can inherit the caller suspended outside the choice. Recursion
    // wholly inside one arm still shares the ordinary cycle budget.
    let calls = &analyzer.scoping.call;
    let boundary = if self.body_registered.get() {
      calls.len()
    } else {
      analyzer.dispatch_arm.map_or(0, |(depth, _)| depth)
    };
    let previous = analyzer.publication_base;
    // Draining a registered sibling during a call must give it the
    // same recursion budget as draining it from the original queue.
    let sibling = self.body_registered.get()
      && self.lexical_scope.is_some()
      && analyzer.specialization_base.and_then(|root| calls.get(root)).is_some_and(|owner| {
        self.lexical_scope == analyzer.scoping.variable.get_parent(owner.body_variable_scope)
      });
    if boundary > previous
      && (sibling
        || calls
          .iter()
          .rposition(|s| s.callee.instance_id == self.callee.instance_id)
          .is_some_and(|active| active < boundary))
    {
      analyzer.publication_base = calls.len();
    }

    let registered_here = self.register_body(analyzer);
    let id = ReadWriteTarget::FunctionBody(self.callee.instance_id);
    analyzer.request_exhaustive_callbacks(id);
    // Start the worklist at the first published member of a long chain,
    // even if the other members have not been published. On a resource
    // retry all sibling summaries in callbacks share the same worklist.
    if (self.in_long_chain
      || analyzer.summarize_callbacks
        && (registered_here || analyzer.specialization_base.is_some()))
      && let Some(scope) = self.lexical_scope
    {
      if let Some(queue) = analyzer.body_queues.get_mut(&scope) {
        // The tracker is installed, so another call can join the summary.
        // Publish the actual inputs now, before the caller resumes.
        queue.push((self, this, args));
        analyzer.include(inputs);
      } else {
        analyzer.body_queues.insert(scope, Vec::new());
        self.run_included_body(analyzer, this, args);
        while let Some((func, this, args)) = analyzer.body_queues.get_mut(&scope).unwrap().pop() {
          if analyzer.analysis_aborted() {
            break;
          }
          func.run_included_body(analyzer, this, args);
        }
        analyzer.body_queues.remove(&scope);
      }
    } else {
      self.run_included_body(analyzer, this, args);
    }
    analyzer.publication_base = previous;
  }

  // Widen the arguments of a hot or recursive method without making every
  // member of its receiver escape. The included body tracks actual field
  // reads and writes, and a real escape still includes the whole object.
  fn summarize_receiver<const RECURSIVE: bool>(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    mut args: ArgumentsValue<'a>,
  ) -> bool {
    let Some(receiver) = this.as_object() else { return false };
    let CalleeNode::Function(method) = self.callee.node else { return false };
    if receiver.included.get()
      || receiver.included_as_prototype.get()
      || receiver.immutable
      || receiver.global_namespace
      || self.body_registered.get()
      || this.test_typeof() != TypeofResult::Object
      || args.rest.is_some()
      || method.r#async
      || method.generator
      // Each additional arity can expand a whole mutually recursive method
      // graph. Use the declared arity so the first call cannot pick the shape.
      || args.elements.len() != method.params.items.len()
    {
      return false;
    }
    // Match the inputs that wrap::<true> keeps precise. Fully widened
    // arguments can share a tracker even across different call sites.
    let arity = args.elements.len();
    let trailing_undefined = args.trailing_undefined();
    let literal_site = if let Some(first) = args.source.and_then(|list| list.first())
      && (trailing_undefined != 0
        || (0..arity).any(|i| args.is_literal(analyzer, i) || args.literal_array_len(i).is_some()))
    {
      AstKind2::Argument(first).into()
    } else {
      DepAtom::placeholder()
    };
    let key = (self.callee.instance_id, receiver.object_id());
    let shape = (literal_site, trailing_undefined);
    let sites = analyzer.receiver_summaries.get(&key);
    let summary = sites.and_then(|sites| sites.get(&shape)).copied();
    let factory = analyzer.factory;
    if summary.is_none() {
      // A hot call already has a site-local fallback. Once it sees incompatible
      // inputs, use that fallback instead of expanding the same receiver again.
      if !RECURSIVE && sites.is_some() {
        return false;
      }
      // Recursive factories can allocate a fresh receiver at every step.
      // Reuse an active summary, but do not nest new ones for this method.
      if analyzer.scoping.call[analyzer.callback_base.unwrap_or(0)..].iter().any(|scope| {
        scope.callee.instance_id == self.callee.instance_id
          && scope.callsite == AstKind2::ENVIRONMENT
      }) {
        return false;
      }
      let mut ignored_receiver = factory.unknown;
      let tracker = FnCacheTrackDeps::wrap::<true>(
        analyzer,
        DepAtom::placeholder(),
        &mut ignored_receiver,
        &mut args,
      );
      // Install the tracker before following recursive edges.
      analyzer
        .receiver_summaries
        .entry(key)
        .or_default()
        .insert(shape, analyzer.allocator.alloc(tracker));
    }
    analyzer.include((dep, this.get_shallow_dep(factory)));
    analyzer.global_effect();
    if let Some(tracker) = summary {
      tracker.assoc::<false>(analyzer, dep, factory.unknown, &args);
    } else {
      self.run_included_body(analyzer, this, args);
    }
    true
  }

  fn run_included_body(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
  ) {
    analyzer.include(self.callee.into_node());

    #[cfg(feature = "flame")]
    let name = self.callee.debug_name;
    #[cfg(not(feature = "flame"))]
    let name = "";

    // Only a fresh callback starts a new recursion budget. Resetting it
    // at a recursive cutoff would let the next member of the cycle keep
    // facts that depend on which entry point was analyzed first.
    let calls = &analyzer.scoping.call;
    let escaped = self.body_included.get().is_some();
    let fresh = (escaped || self.lexical_scope == analyzer.scoping.variable.top())
      && !calls.iter().any(|scope| {
        scope.callee.module_id == self.callee.module_id && scope.callee.node == self.callee.node
      });
    analyzer.exec_included_fn(name, move |analyzer| {
      // Registration can precede execution. Use the stack of the actual invocation.
      let previous = analyzer.widening_base;
      if fresh {
        analyzer.widening_base = analyzer.scoping.call.len();
      }
      let parent = analyzer.specialization_base;
      // Only closures allocated by this activation can multiply its work.
      // A pre-existing function can be published by several unrelated
      // callbacks. It must get the same precision regardless of who ran first.
      if escaped
        && parent.is_none_or(|root| {
          self.created_in != Some(analyzer.scoping.call[root].body_variable_scope)
        })
      {
        analyzer.specialization_base = Some(analyzer.scoping.call.len());
      }
      let ret = self.call_impl::<false>(analyzer, analyzer.factory.no_dep, this, args, true);
      analyzer.specialization_base = parent;
      analyzer.widening_base = previous;
      ret
    });
  }
}

impl<'a> Analyzer<'a> {
  fn recursion_start(&self) -> usize {
    self.publication_base.max(self.callback_base.unwrap_or(0))
  }

  pub fn new_function(
    &mut self,
    node: CalleeNode<'a>,
    has_prototype: bool,
  ) -> (&'a FunctionValue<'a>, Option<&'a ObjectValue<'a>>) {
    if let Some(stats) = self.fn_stats.as_mut() {
      let mut stats = stats.borrow_mut();
      stats.overall.function_declarations.insert(AstKind2::from(node).into());
      stats.overall.function_instances += 1;
    }

    let statics = self.new_function_object(node.into());

    let function = self.factory.alloc(FunctionValue {
      callee: self.new_callee_info(node),
      lexical_scope: self.scoping.variable.top(),
      created_in: self
        .specialization_base
        .and_then(|root| self.scoping.call.get(root))
        .map(|s| s.body_variable_scope),
      in_long_chain: match node {
        CalleeNode::Function(f) => self.module_info().long_chains.contains(&f.scope_id()),
        CalleeNode::ArrowFunctionExpression(f) => {
          self.module_info().long_chains.contains(&f.scope_id())
        }
        _ => false,
      },
      finite_recursion: self.has_finite_recursion_notation(node.span()),
      statics,
      body_registered: Cell::new(false),
      body_included: Cell::new(None),
      cache: FnCache::new_in(self.allocator),
      returns_undefined: OnceCell::new(),
      literal_returns: OnceCell::new(),
    });

    let prototype = has_prototype.then(|| self.attach_prototype_object(function, node.into()));

    // A component can recursively create a fresh closure on every render.
    // An independent callback can interrupt an older call at this site.
    // Closures created by that callback still share its recursion budget,
    // even if one gets a fresh widening budget for its own arguments.
    let owner = self.specialization_base.unwrap_or(0).min(self.widening_base);
    let calls = &self.scoping.call[self.recursion_start().max(owner)..];
    let calls = calls.iter().rev().map(|scope| &scope.callee);
    let renders =
      self.builtins.react_data.render_stack.iter().rev().filter_map(|frame| frame.callee);
    if calls
      .chain(renders)
      .any(|callee| callee.module_id == self.current_module && callee.node == node)
    {
      // A hoisted closure can capture bindings that have not been initialized.
      // Defer widening until its creator finishes, unless it is used earlier.
      self.call_scope_mut().recursive_closures.push(function);
    }

    (function, prototype)
  }
}
