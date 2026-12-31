use crate::{
  Analyzer,
  ast::AstKind2,
  dep::{Dep, DepAtom},
  entity::Entity,
  scope::call_scope::{MAX_SPECIALIZATIONS, SpecializationKey, SpecializationMap},
  utils::CalleeNode,
  value::{
    ArgumentsValue, FunctionValue, ObjectPrototype, TypeofResult,
    cache::{CacheScope, FnCache, FnCacheTrackDeps},
  },
};

#[derive(Debug, Clone, Copy)]
pub struct FnCallInfo<'a> {
  pub func: &'a FunctionValue<'a>,
  pub call_dep: Dep<'a>,
  pub call_id: DepAtom,
  pub(crate) cache_scope: Option<CacheScope>,
  pub this: Entity<'a>,
  pub args: ArgumentsValue<'a>,
  pub include: bool,
}

impl<'a> FunctionValue<'a> {
  pub fn call_impl<const IS_CTOR: bool>(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    this: Entity<'a>,
    args: ArgumentsValue<'a>,
    include: bool,
  ) -> Entity<'a> {
    analyzer.with_analysis_frame(|analyzer| {
      self.call_inner::<IS_CTOR>(analyzer, dep, this, args, include)
    })
  }

  fn call_inner<const IS_CTOR: bool>(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    mut this: Entity<'a>,
    mut args: ArgumentsValue<'a>,
    include: bool,
  ) -> Entity<'a> {
    let fn_name = self.callee.debug_name;

    if let Some(stats) = &analyzer.fn_stats {
      let mut stats = stats.borrow_mut();
      stats.overall.total_calls += 1;
      stats.get_or_create_fn_stats(fn_name).total_calls += 1;
    }

    let call_id = DepAtom::from_counter();
    let call_dep = analyzer.dep((self.callee.into_node(), dep, call_id));

    // Including a body consumes its return values. Its empty return list
    // is not a result that an ordinary call can reuse.
    let cache_key = if include || analyzer.refinement_budget.is_some() {
      None
    } else {
      FnCache::get_key::<IS_CTOR>(analyzer, this, args, fn_name)
    };
    if let Some(key) = cache_key
      && let Some(ret) = self.cache.retrieve(analyzer, &key, call_dep, this, args, fn_name)
    {
      return ret;
    }

    if !include
      && self.widen_repeated_call::<IS_CTOR>(analyzer, dep, this, args, cache_key.is_some())
    {
      // Even an empty constructor can expose its allocated receiver and
      // the prototype in effect at this call, independently of its body.
      return if IS_CTOR {
        analyzer.factory.computed_unknown(this)
      } else {
        self.widened_return(analyzer)
      };
    }
    let track_deps =
      cache_key.map(|_| FnCacheTrackDeps::wrap::<false>(analyzer, call_id, &mut this, &mut args));

    let info = FnCallInfo {
      func: self,
      call_id,
      call_dep,
      cache_scope: cache_key.as_ref().map(|key| key.scope()),
      this,
      args,
      include,
    };

    let (ret_val, tracking_data) = match self.callee.node {
      CalleeNode::Function(node) => analyzer.call_function(node, &info),
      CalleeNode::ArrowFunctionExpression(node) => {
        analyzer.call_arrow_function_expression(node, &info)
      }
      CalleeNode::ClassConstructor(node, class_data) => {
        // if !CTOR {
        analyzer.call_class_constructor(node, class_data, &info)
        // } else {
        //   analyzer.throw_builtin_error("Cannot invoke class constructor without 'new'");
        //   analyzer.factory.unknown
        // }
      }
      CalleeNode::BoundFunction(bound_fn) => {
        analyzer.call_bound_function::<IS_CTOR>(bound_fn, &info)
      }
      _ => unreachable!(),
    };

    if analyzer.analysis_aborted() {
      return analyzer.factory.unknown;
    }
    let ret_val = if IS_CTOR { analyzer.constructor_result(ret_val, this) } else { ret_val };

    if let Some(cache_key) = cache_key {
      let has_global_effects = analyzer.is_included(call_id);
      self.cache.update(
        analyzer,
        cache_key,
        ret_val,
        track_deps.unwrap(),
        tracking_data,
        has_global_effects,
        fn_name,
      );
    }

    analyzer.factory.computed(ret_val, call_dep)
  }

  // Fan-out can exhaust the graph budget even when the stack is shallow.
  // Charge only cache misses to the outer activation. A hot helper in one
  // exported callback must not make it imprecise in another callback.
  fn widen_repeated_call<const IS_CTOR: bool>(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    mut this: Entity<'a>,
    mut args: ArgumentsValue<'a>,
    cacheable: bool,
  ) -> bool {
    let base = analyzer.callback_base.max(analyzer.specialization_base);
    let start = base.unwrap_or(0);
    let calls = &analyzer.scoping.call[start..];
    let Some(first) = calls
      .iter()
      .position(|scope| !matches!(scope.callee.node, CalleeNode::Module | CalleeNode::Root))
    else {
      return false;
    };
    let root = start + first;
    // Active recursion has its own depth policy. Only widen sibling calls.
    if analyzer.scoping.call[root..]
      .iter()
      .any(|scope| scope.callee.instance_id == self.callee.instance_id)
    {
      return false;
    }
    // In replayable callbacks the same inner site can be reached through
    // independent wrappers. Separate the two nearest callers without using
    // activation IDs, which would reset the bound on every invocation.
    let mut sites = [DepAtom::placeholder(); 3];
    // Direct calls can keep literal arguments when widened. Forwarded or
    // synthetic calls can inherit the same call site with different inputs.
    sites[0] = match args.source.and_then(|args| args.first()) {
      Some(arg) => AstKind2::Argument(arg).into(),
      None => analyzer.scoping.current_callsite.into(),
    };
    if base.is_some() {
      // Draining a pending callback can insert synthetic frames between
      // the same two source calls. They must not displace either caller.
      let callers = analyzer.scoping.call[root..]
        .iter()
        .rev()
        .filter(|caller| caller.callsite != AstKind2::ENVIRONMENT);
      for (slot, caller) in sites[1..].iter_mut().zip(callers) {
        *slot = caller.callsite.into();
      }
    }
    // Alternatives can reach the same helper through common wrappers.
    // A conflict replay must not spend the original arm's budget again.
    let calls = &analyzer.scoping.call;
    // An async call already returns an unknown promise. Repeating the body
    // for each input registers a fresh subtree of callbacks on every replay.
    // Share a summary from the first visit, including the initial analysis.
    let summarize = base.is_some() && (analyzer.summarize_callbacks || self.callee.node.is_async());
    let (arm, mut owner) = match analyzer.dispatch_arm {
      Some((depth, replay)) if base.is_some() && (root..calls.len()).contains(&depth) => {
        let arm = calls[depth].callee.into_node().into();
        // Async tasks may replay without their original caller. Charge
        // the arm's synchronous work to the task in both cases. Keep
        // nested async calls and retries bounded by the outer callback.
        let owner = if summarize {
          root
        } else {
          root
            + calls[root..depth]
              .iter()
              .rposition(|s| s.is_async && s.callsite != AstKind2::ENVIRONMENT)
              .unwrap_or(0)
        };
        (Some((arm, replay)), owner)
      }
      _ => (None, root),
    };
    // Explicit undefined selects a default too, but still counts towards
    // arguments.length. Keep arity and the shape of the suffix separate.
    let mut key = SpecializationKey {
      callee: self.callee.instance_id,
      sites,
      arm,
      loop_entry: analyzer.scoping.call[root].loop_entry,
      cache_path: Default::default(),
      arity: args.elements.len(),
      trailing_undefined: args.trailing_undefined(),
      has_rest: args.rest.is_some(),
    };
    // A shared hit skips its entire subtree. A cold traversal of that
    // subtree must not spend the budget of a callback-local path, even
    // when both reach this site through the same forwarding functions.
    if cacheable && base.is_some() && !summarize {
      let path = calls[root..].iter().rev().filter_map(|s| s.cache_scope);
      for (depth, scope) in path.enumerate() {
        if scope == CacheScope::Callback {
          key.cache_path[depth / 64] |= 1 << (depth % 64);
        }
      }
    }
    // Calls on objects allocated in this invocation cannot share a receiver
    // with sibling invocations. Keep their budget with the allocating caller.
    // Do not renew it on consecutive local receivers: a chain of factories
    // or constructors could otherwise expand a whole tree of fresh objects.
    let caller = calls.len() - 1;
    let local = |value: Entity<'a>, frame: usize| {
      value.as_object().is_some_and(|object| {
        analyzer.find_first_different_cf_scope(object.cf_scope.0) > calls[frame].cf_scope_depth
      })
    };
    if base.is_some() && !summarize && caller > root && local(this, caller) {
      let outer = analyzer.scoping.variable.get(calls[caller].body_variable_scope).this;
      if !outer.is_some_and(|receiver| local(receiver, caller - 1)) {
        owner = caller;
      }
    }
    let site = analyzer.specializations(owner, summarize).entry(key).or_default();
    if !summarize && site.count < MAX_SPECIALIZATIONS {
      site.count += 1;
      return false;
    }
    let summary = site.summary;
    if !IS_CTOR && self.summarize_receiver::<false>(analyzer, dep, this, args) {
      return true;
    }
    if IS_CTOR {
      analyzer.include(self.literal_returns(analyzer));
    }
    if summary.is_none() {
      let tracker =
        FnCacheTrackDeps::wrap::<true>(analyzer, DepAtom::placeholder(), &mut this, &mut args);
      analyzer.specializations(owner, summarize).get_mut(&key).unwrap().summary =
        Some(analyzer.allocator.alloc(tracker));
    }
    analyzer.global_effect();
    analyzer.include(dep);
    if let Some(tracker) = summary {
      tracker.assoc::<false>(analyzer, dep, this, &args);
    } else {
      self.run_included_body(analyzer, this, args);
    }
    true
  }

  pub fn construct_impl(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    dep: Dep<'a>,
    args: ArgumentsValue<'a>,
    prototype: Entity<'a>,
  ) -> Entity<'a> {
    let target = if let Some(p) = prototype.as_object() {
      let target = analyzer.new_empty_object(ObjectPrototype::Custom(p), p.mangling_group.get());
      target.add_extra_dep(prototype.get_shallow_dep(analyzer.factory));
      target
    } else {
      analyzer.new_empty_object(ObjectPrototype::Unknown(analyzer.dep(prototype)), None)
    };
    self.call_impl::<true>(analyzer, dep, target.into(), args, false)
  }
}

impl<'a> Analyzer<'a> {
  pub fn constructor_result(&self, result: Entity<'a>, this: Entity<'a>) -> Entity<'a> {
    let ty = result.test_typeof();
    let nullish = result.test_nullish();
    if ty.is_empty() {
      self.factory.never
    } else if nullish == Some(true) || !ty.intersects(TypeofResult::Object | TypeofResult::Function)
    {
      this
    } else if nullish.is_none() || ty.intersects(TypeofResult::_Primitive) {
      self.factory.union((result, this))
    } else {
      result
    }
  }

  fn specializations(&mut self, root: usize, summarize: bool) -> &mut SpecializationMap<'a> {
    // Only a fully widened summary is independent of which callback ran first.
    if summarize && self.callback_base.is_some() {
      self.replay_sites.get_or_insert_with(Default::default)
    } else {
      &mut self.scoping.call[root].specializations
    }
  }
}
