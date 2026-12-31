use oxc::{
  ast::{AstKind, ast::Expression},
  semantic::{ScopeId, Semantic},
  span::GetSpan,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analyzer::MAX_DEPTH;

// A published function uses a call frame and an exhaustive frame. Reserve
// half the stack for the enclosing activation and calls outside the chain.
const CHAIN_LIMIT: usize = MAX_DEPTH / 4;

// Find long paths of direct calls between siblings before choosing an entry
// point. This is a scheduling hint, never evidence that a call is unreachable.
pub(super) fn long_chains(semantic: &Semantic<'_>) -> FxHashSet<ScopeId> {
  let scopes = semantic.scoping();
  let nodes = semantic.nodes();
  let mut result = FxHashSet::default();
  for scope in scopes.scope_descendants_from_root() {
    if scopes.get_bindings(scope).len() < CHAIN_LIMIT {
      continue;
    }
    let mut edges = FxHashMap::<ScopeId, Vec<ScopeId>>::default();
    for symbol in scopes.iter_bindings_in(scope) {
      let target = match nodes.kind(scopes.symbol_declaration(symbol)) {
        AstKind::Function(f) => f.scope_id(),
        AstKind::VariableDeclarator(v) => match &v.init {
          Some(Expression::ArrowFunctionExpression(f)) => f.scope_id(),
          Some(Expression::FunctionExpression(f)) => f.scope_id(),
          _ => continue,
        },
        _ => continue,
      };
      for reference in semantic.symbol_references(symbol) {
        let node = nodes.get_node(reference.node_id());
        let callee = match nodes.parent_kind(reference.node_id()) {
          AstKind::CallExpression(c) => &c.callee,
          AstKind::NewExpression(c) => &c.callee,
          _ => continue,
        };
        if callee.span() == node.span()
          && let Some(caller) =
            scopes.scope_ancestors(node.scope_id()).find(|&s| scopes.scope_flags(s).is_function())
          && scopes.scope_parent_id(caller) == Some(scope)
        {
          edges.entry(caller).or_default().push(target);
        }
      }
    }
    if edges.len() < CHAIN_LIMIT {
      continue;
    }
    // Iterative postorder. A back edge contributes zero until its caller
    // finishes. Follow the deepest suffix so unrelated helpers stay precise.
    let mut tails = FxHashMap::<ScopeId, (usize, Option<ScopeId>)>::default();
    let mut stack = vec![];
    for &root in edges.keys() {
      stack.push((root, false));
      while let Some((node, exit)) = stack.pop() {
        if !exit {
          if !tails.contains_key(&node)
            && let Some(children) = edges.get(&node)
          {
            tails.insert(node, (0, None));
            stack.push((node, true));
            stack.extend(children.iter().map(|&child| (child, false)));
          }
          continue;
        }
        let (depth, next) = edges[&node]
          .iter()
          .filter_map(|id| tails.get(id).map(|tail| (tail.0, Some(*id))))
          .max_by_key(|&(length, _)| length)
          .unwrap_or_default();
        tails.insert(node, (depth + 1, next));
        if depth + 1 >= CHAIN_LIMIT {
          let mut current = Some(node);
          while let Some(id) = current
            && result.insert(id)
          {
            current = tails[&id].1;
          }
        }
      }
    }
  }
  result
}
