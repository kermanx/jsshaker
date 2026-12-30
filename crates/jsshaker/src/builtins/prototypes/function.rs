use super::{BuiltinPrototype, object::create_object_prototype};
use crate::{
  analyzer::Factory,
  init_prototype,
  utils::CalleeNode,
  value::{ArgumentsValue, TypeofResult, bound::BoundFunction},
};

pub fn create_function_prototype<'a>(factory: &'a Factory<'a>) -> BuiltinPrototype<'a> {
  init_prototype!("Function", create_object_prototype(factory), {
    "toString": factory.implemented_builtin_fn("Function::toString", |analyzer, dep, this, args| {
      if this.test_typeof() != TypeofResult::Function {
        return analyzer.factory.unknown.call(analyzer, dep, this, args);
      }
      analyzer.factory.pure_fn_returns_string.call(analyzer, dep, this, args)
    }),
    "apply": factory.implemented_builtin_fn("Function::apply", |analyzer, dep, this, args| {
      // Validate the receiver before reading any array-like getters.
      if this.test_typeof() != TypeofResult::Function {
        return analyzer.factory.unknown.call(analyzer, dep, this, args);
      }
      let this_arg = args.get(analyzer, 0);
      let arg = args.get(analyzer, 1);
      let Some((values, dep)) = ArgumentsValue::from_array_like(analyzer, arg, dep) else {
        return analyzer.factory.unknown.call(analyzer, dep, this, args);
      };
      this.call(analyzer, dep, this_arg, values)
    }),
    "call": factory.implemented_builtin_fn("Function::call", |analyzer, dep, this, args| {
      if this.test_typeof() != TypeofResult::Function {
        return analyzer.factory.unknown.call(analyzer, dep, this, args);
      }
      let (this_arg, args_arg) = args.split_at(analyzer, 1);
      this.call(analyzer, dep, this_arg[0], args_arg)
    }),
    "bind": factory.implemented_builtin_fn("Function::bind", |analyzer, dep, target, args| {
      if target.test_typeof() != TypeofResult::Function {
        return analyzer.factory.unknown.call(analyzer, dep, target, args);
      }
      let (bound_this, bound_args) = args.split_at(analyzer, 1);
      let bound_this = bound_this[0];
      let span = analyzer.current_span();
      let bound_fn = analyzer.factory.alloc(BoundFunction {
        span,
        target,
        bound_this,
        bound_args,
      });
      analyzer.factory.computed(analyzer.new_function(CalleeNode::BoundFunction(bound_fn), false).0.into(), (dep, args.get_last_shallow_dep(analyzer)))
    }),
    "length" => factory.unknown_number,
    "arguments" => factory.unknown,
    "caller" => factory.unknown,
    "name" => factory.unknown_string,
  })
}
