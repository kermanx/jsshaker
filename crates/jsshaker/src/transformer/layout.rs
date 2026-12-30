use super::{
  Transformer,
  share::{MIN_SHARED_BODY, WINDOW, retained_size},
};
use oxc::{
  ast::{NONE, ast::*},
  span::{GetSpan, SPAN, Span},
};
use rustc_hash::{FxHashMap, FxHashSet};

// Match source fragments only to decide where to put code. Even an
// accidental match leaves every function and every call distinct.
fn groups<T>(
  source: &str,
  items: Vec<(Span, usize, T)>,
  min_match: usize,
  estimate: impl Fn(&T) -> Option<usize>,
) -> impl Iterator<Item = Vec<(usize, T)>> {
  // The original text is often twice as long as the minified code.
  // Use twice the compression window as the source gap and group budget.
  // Index each substantial line once to bound work on common boilerplate.
  let mut first = FxHashMap::default();
  let mut groups = Vec::<(u32, usize, Vec<_>)>::new();
  for (span, index, item) in items {
    let raw = span.size() as usize;
    // Generated wrappers may have lost most of their body to earlier
    // passes. Budget large wrappers by the retained code instead.
    let size = if raw > WINDOW {
      let Some(size) = estimate(&item) else { continue };
      size
    } else {
      raw
    };
    if !(128..=2 * WINDOW).contains(&size) {
      continue;
    }
    let mut scores = FxHashMap::default();
    let mut seen = FxHashSet::default();
    let (mut best, mut score) = (groups.len(), 0);
    for line in span.source_text(source).lines().map(str::trim) {
      if line.len() < 24 || !seen.insert(line) {
        continue;
      }
      if let Some(&id) = first.get(line) {
        let (end, bytes, _) = &groups[id];
        if span.start.saturating_sub(*end) < 2 * WINDOW as u32 || bytes + size > 2 * WINDOW {
          continue;
        }
        let total = scores.entry(id).or_insert(0);
        *total += line.len();
        if *total > score {
          score = *total;
          best = id;
        }
      }
    }
    // Moving a large body for a short match can separate it from more
    // useful neighbors. Require a tenth of the source up to one window.
    if score < min_match || score * 10 < raw.min(WINDOW) {
      best = groups.len();
      groups.push((span.end, 0, Vec::new()));
    }
    for line in seen {
      first.entry(line).or_insert(best);
    }
    groups[best].1 += size;
    groups[best].2.push((index, item));
  }
  groups.into_iter().map(|(_, _, g)| g).filter(|g| g.len() > 1)
}

impl<'a> Transformer<'a> {
  pub(super) fn group_functions(&self, program: &mut Program<'a>) {
    let mut functions = Vec::new();
    let mut callbacks = Vec::new();
    let mut methods = Vec::new();
    for (i, stmt) in program.body.iter_mut().enumerate() {
      match stmt {
        Statement::FunctionDeclaration(f) => functions.push((f.span, i, ())),
        Statement::VariableDeclaration(d) => {
          for item in &mut d.declarations {
            let Some(Expression::CallExpression(c)) = &mut item.init else { continue };
            for arg in c.arguments.iter_mut().filter_map(Argument::as_expression_mut) {
              if matches!(
                arg,
                Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
              ) {
                callbacks.push((arg.span(), i, arg));
              } else if let Expression::ObjectExpression(obj) = arg
                && let [ObjectPropertyKind::ObjectProperty(p)] = obj.properties.as_slice()
                && obj.span.size() as usize >= MIN_SHARED_BODY
                && p.method
                && !p.computed
              {
                // The static key needs no evaluation. Keep the method on
                // its original object so super retains its home object.
                methods.push((arg.span(), i, arg));
              }
            }
          }
        }
        _ => {}
      }
    }
    let ast = self.ast;
    let mut additions = Vec::new();
    let callbacks = groups(program.source_text, callbacks, 64, |_| None);
    // Short wrappers often have little in common beyond their prologue.
    let methods = groups(program.source_text, methods, MIN_SHARED_BODY, |e| Some(retained_size(e)));
    for group in callbacks.chain(methods) {
      // Each top-level initializer runs at most once. A private array
      // preserves anonymous names as well as each function's lexical scope.
      let index = group[0].0;
      let name = self.reserve_generated_name("__callbacks");
      let mut elements = ast.vec_with_capacity(group.len());
      for (_, expr) in group {
        let object = ast.expression_identifier(SPAN, name);
        let key =
          ast.expression_numeric_literal(SPAN, elements.len() as f64, None, NumberBase::Decimal);
        let slot = ast.member_expression_computed(expr.span(), object, key, false);
        elements.push(std::mem::replace(expr, slot.into()).into());
      }
      let kind = VariableDeclarationKind::Const;
      let item = ast.variable_declarator(
        SPAN,
        kind,
        ast.binding_pattern_binding_identifier(SPAN, name),
        NONE,
        Some(ast.expression_array(SPAN, elements)),
        false,
      );
      additions.push((
        index,
        Statement::from(ast.declaration_variable(SPAN, kind, ast.vec1(item), false)),
      ));
    }
    // A module instantiates its function declarations before evaluation.
    let mut moves = FxHashMap::default();
    for group in groups(program.source_text, functions, 64, |_| None) {
      for &(index, _) in &group[1..] {
        moves.insert(index, group[0].0);
      }
    }
    if additions.is_empty() && moves.is_empty() {
      return;
    }
    additions.extend(
      program.body.drain(..).enumerate().map(|(i, s)| (moves.get(&i).copied().unwrap_or(i), s)),
    );
    additions.sort_by_key(|(i, _)| *i);
    program.body.extend(additions.into_iter().map(|(_, s)| s));
  }
}
