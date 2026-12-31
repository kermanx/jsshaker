use super::Transformer;
use oxc::{
  allocator::TakeIn,
  ast::{NONE, ast::*},
  parser::Parser,
  span::{Atom, ContentEq, GetSpan, SPAN, SourceType, Span},
};
use oxc_ast_visit::{VisitMut, walk_mut};
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeMap;

pub(super) fn key<'a>(p: &ObjectProperty<'a>) -> Option<Atom<'a>> {
  let key = match &p.key {
    PropertyKey::StaticIdentifier(id) => id.name,
    PropertyKey::StringLiteral(s) if !s.lone_surrogates => s.value,
    _ => return None,
  };
  (!p.computed && key != "__proto__").then_some(key)
}

impl<'a> Transformer<'a> {
  // Convert ascending u32 keys to exact deltas. Only numeric literals may change position.
  fn columns(&self, obj: &ObjectExpression<'a>) -> Option<(usize, isize, Expression<'a>)> {
    if obj.properties.len() < 16 {
      return None;
    }
    let mut deltas = Vec::new();
    let mut columns: Vec<Vec<&ArrayExpressionElement>> = Vec::new();
    let (mut last, mut irregular, mut score) = (0, 0, 0);
    for entry in &obj.properties {
      let p = entry.as_property()?;
      let Expression::ArrayExpression(row) = &p.value else { return None };
      let name = p.key.static_name()?;
      let key = name.parse::<u32>().ok()?;
      if p.computed || key.to_string() != name || !(2..=16).contains(&row.elements.len()) {
        return None;
      }
      if columns.is_empty() {
        columns.resize_with(row.elements.len(), Vec::new);
      } else if key <= last || columns.len() != row.elements.len() {
        return None;
      }
      let delta = key - last;
      irregular += usize::from(delta > 9 && deltas.last() != Some(&delta));
      deltas.push(delta);
      let mut changed = 0isize;
      last = key;
      for (column, cell) in columns.iter_mut().zip(&row.elements) {
        match cell {
          ArrayExpressionElement::NumericLiteral(_) => {}
          ArrayExpressionElement::UnaryExpression(e)
            if e.operator == UnaryOperator::UnaryNegation
              && matches!(e.argument, Expression::NumericLiteral(_)) => {}
          _ => return None,
        }
        changed += isize::from(column.last().is_some_and(|prev| !prev.content_eq(cell)));
        column.push(cell);
      }
      // Repeated whole rows already compress well. For distinct rows, weigh the
      // two saved brackets against pairs of changing cells separated by the move.
      if changed > 0 {
        score += 2 - changed * (changed - 1) / 2;
      }
    }
    if irregular * 2 > deltas.len() {
      return None;
    }
    let width = columns.len();
    let keys = deltas.into_iter().map(|d| {
      self.ast.expression_numeric_literal(SPAN, d as f64, None, NumberBase::Decimal).into()
    });
    let mut data = self.ast.vec_with_capacity(obj.properties.len() * (width + 1));
    data.extend(keys);
    data.extend(columns.into_iter().flatten().map(|cell| self.clone_node(cell)));
    Some((width, score, self.ast.expression_array(obj.span, data)))
  }

  pub(super) fn group_numeric_tables(&self, program: &mut Program<'a>) {
    // Only module initialization. Never introduce a loop in a function.
    let mut groups = BTreeMap::<_, (usize, isize, Vec<_>)>::new();
    let mut pending = Vec::new();
    let mut dictionaries = Vec::new();
    for stmt in &mut program.body {
      if let Statement::VariableDeclaration(d) = stmt {
        pending.extend(d.declarations.iter_mut().filter_map(|v| v.init.as_mut()));
      }
    }
    while let Some(expr) = pending.pop() {
      let Expression::ObjectExpression(obj) = &*expr else { continue };
      if let Some((width, score, data)) = self.columns(obj) {
        let (rows, total_score, tables) = groups.entry(width).or_default();
        *rows += obj.properties.len();
        *total_score += score;
        tables.push((expr, data));
      } else if let Expression::ObjectExpression(obj) = expr {
        if obj.properties.len() >= 32
          && !obj.properties.iter().any(|p| {
            p.as_property().is_some_and(|p| matches!(p.value, Expression::ObjectExpression(_)))
          })
        {
          dictionaries.push(&mut **obj);
          continue;
        }
        for entry in &mut obj.properties {
          if let ObjectPropertyKind::ObjectProperty(p) = entry {
            pending.push(&mut p.value);
          }
        }
      }
    }
    let ast = self.ast;
    let mut helpers = ast.vec();
    for (width, (rows, score, tables)) in groups {
      // Amortize the helper across large groups with regular keys.
      if rows < 256 || score < 0 {
        continue;
      }
      let name = self.reserve_generated_name(&format!("__rows{width}"));
      for (expr, data) in tables {
        let callee = ast.expression_identifier(SPAN, name);
        *expr = ast.expression_call(expr.span(), callee, NONE, ast.vec1(data.into()), false);
      }
      helpers.push(self.table_helper(name, width));
    }
    let budget = program.source_text.len().saturating_mul(4);
    if let Some((data, helper)) = self.share_word_tables(dictionaries, budget) {
      let at = program.body.iter().take_while(|s| s.span() == SPAN).count();
      program.body.insert(at, data);
      helpers.push(helper);
    }
    program.body.extend(helpers);
  }

  fn table_helper(&self, name: Atom<'a>, width: usize) -> Statement<'a> {
    // Avoid inherited setters on the temporary. Spread restores the ordinary prototype.
    let row = (1..=width).map(|j| format!("a[i+{j}*n]")).collect::<Vec<_>>().join(",");
    self.parse_table_helper(format!(
      "function {name}(a){{let t={{__proto__:null}},k=0;
       for(let i=0,n=a.length/{};i<n;i++)t[k+=a[i]]=[{row}];return {{...t}}}}",
      width + 1
    ))
  }

  // A dense index can start at a nonzero value and wrap once. Record which
  // of its entries also have an inverse instead of storing those strings twice.
  fn index_pair(&self, pair: &[ObjectPropertyKind<'a>]) -> Option<(usize, [Argument<'a>; 5])> {
    let x = pair[0].as_property()?;
    let y = pair[1].as_property()?;
    let Expression::ObjectExpression(a) = &x.value else { return None };
    let Expression::ObjectExpression(b) = &y.value else { return None };
    let n = a.properties.len();
    // Each key costs a flag, even when the inverse has no entry.
    if n < 16 || b.properties.len() * 2 < n || b.properties.len() > n {
      return None;
    }
    let (x, y) = (key(x)?, key(y)?);
    let mut keys = Vec::with_capacity(n);
    let mut first = 0;
    for (i, entry) in a.properties.iter().enumerate() {
      let p = entry.as_property()?;
      let Expression::NumericLiteral(number) = &p.value else { return None };
      if i == 0 {
        first = number.value as usize;
      }
      if first >= n || number.value.is_sign_negative() || number.value != ((first + i) % n) as f64 {
        return None;
      }
      keys.push(key(p)?);
    }
    let mut flags = vec![b'0'; n];
    for entry in &b.properties {
      let p = entry.as_property()?;
      let Expression::StringLiteral(s) = &p.value else { return None };
      let name = p.key.static_name()?;
      let k = name.parse::<usize>().ok()?;
      if p.computed || k >= n || k.to_string() != name || s.lone_surrogates {
        return None;
      }
      let pos = (k + n - first) % n;
      if keys[pos] != s.value || flags[pos] == b'1' {
        return None;
      }
      flags[pos] = b'1';
    }

    let ast = self.ast;
    let string = |value| ast.expression_string_literal(SPAN, value, None);
    let flags = ast.atom(std::str::from_utf8(&flags).unwrap());
    let names = ast.vec_from_iter(keys.into_iter().map(|v| string(v).into()));
    Some((
      n,
      [
        ast.expression_array(SPAN, names).into(),
        ast.expression_numeric_literal(SPAN, first as f64, None, NumberBase::Decimal).into(),
        string(flags).into(),
        string(x).into(),
        string(y).into(),
      ],
    ))
  }

  pub(super) fn group_index_pairs(&self, program: &mut Program<'a>) {
    // Only declarations evaluated once, including direct module IIFEs.
    let mut bodies = vec![&mut program.body[..]];
    let mut total = 0;
    let mut groups = vec![];
    while let Some(body) = bodies.pop() {
      for stmt in body {
        let Statement::VariableDeclaration(d) = stmt else { continue };
        for init in d.declarations.iter_mut().filter_map(|v| v.init.as_mut()) {
          match init.without_parentheses_mut() {
            Expression::CallExpression(c) => {
              if let Expression::FunctionExpression(f) = c.callee.without_parentheses_mut()
                && f.id.is_none()
                && let Some(body) = &mut f.body
              {
                bodies.push(&mut body.statements[..]);
              }
            }
            Expression::ObjectExpression(o) => {
              let mut pairs = Vec::new();
              for (i, pair) in o.properties.windows(2).enumerate() {
                if let Some((n, args)) = self.index_pair(pair) {
                  total += n;
                  pairs.push((i, args));
                }
              }
              if !pairs.is_empty() {
                groups.push((o, pairs));
              }
            }
            _ => {}
          }
        }
      }
    }
    // Amortize the helper over at least 64 repeated names.
    if total < 128 {
      return;
    }
    let ast = self.ast;
    let name = self.reserve_generated_name("__indexPair");
    for (o, pairs) in groups {
      let mut pairs = pairs.into_iter().peekable();
      let mut entries = o.properties.take_in(ast).into_iter().enumerate();
      while let Some((i, property)) = entries.next() {
        let Some((_, args)) = pairs.next_if(|(start, _)| *start == i) else {
          o.properties.push(property);
          continue;
        };
        entries.next();
        let span = property.span();
        let callee = ast.expression_identifier(SPAN, name);
        let call = ast.expression_call(span, callee, NONE, ast.vec_from_array(args), false);
        o.properties.push(ast.object_property_kind_spread_property(span, call));
      }
    }
    program.body.push(self.parse_table_helper(format!(
      "function {name}(a,k,m,x,y){{let t={{__proto__:null}},r={{__proto__:null}};
       for(let i=0;i<a.length;i++){{t[a[i]]=k;if(m[i]==='1')r[k]=a[i];if(++k===a.length)k=0}}
       return {{[x]:{{...t}},[y]:{{...r}}}}}}"
    )));
  }

  pub(super) fn parse_table_helper(&self, source: String) -> Statement<'a> {
    let source = self.allocator.alloc_str(&source);
    let mut helper =
      Parser::new(self.allocator, source, SourceType::mjs()).parse().program.body.pop().unwrap();
    // Template offsets are unrelated to the module source.
    struct Synthetic;
    impl VisitMut<'_> for Synthetic {
      fn visit_span(&mut self, span: &mut Span) {
        *span = SPAN;
      }
    }
    Synthetic.visit_statement(&mut helper);
    helper
  }
}

// A switch at the end of a function can return its constant results from a
// private array. Keep the effectful cases in the switch, evaluating the key
// once even when the remaining code changes its original binding.
struct SwitchTables<'a, 't> {
  transformer: &'t Transformer<'a>,
  helper: Atom<'a>,
  tables: oxc::allocator::Vec<'a, VariableDeclarator<'a>>,
}

// A conditional break before the return could bypass it.
fn table_result(case: &SwitchCase) -> bool {
  let Some((Statement::ReturnStatement(r), prefix)) = case.consequent.split_last() else {
    return false;
  };
  r.argument.as_ref().is_some_and(|v| v.is_literal() && !matches!(v, Expression::RegExpLiteral(_)))
    && prefix.iter().all(|stmt| matches!(stmt, Statement::ExpressionStatement(_)))
}

impl<'a> VisitMut<'a> for SwitchTables<'a, '_> {
  fn visit_function(&mut self, f: &mut Function<'a>, flags: ScopeFlags) {
    // An explicit return in an async generator awaits even undefined.
    // A miss used to fall off the end without an additional microtask.
    if !f.r#async || !f.generator {
      walk_mut::walk_function(self, f, flags);
    }
  }

  fn visit_function_body(&mut self, body: &mut FunctionBody<'a>) {
    walk_mut::walk_function_body(self, body);
    let Some(Statement::SwitchStatement(s)) = body.statements.last_mut() else { return };
    if s.cases.len() < 8 || !matches!(s.discriminant, Expression::Identifier(_)) {
      return;
    }
    // Require increasing integer labels, no default, and no fallthrough.
    let (mut entries, mut removed, mut width) = (0, 0, 0);
    for c in &s.cases {
      let Some(Expression::NumericLiteral(n)) = &c.test else { return };
      let i = n.value as usize;
      if n.value != i as f64 || i < width || i >= 2 * s.cases.len() {
        return;
      }
      width = i + 1;
      match c.consequent.last() {
        Some(Statement::ReturnStatement(_)) if table_result(c) => {
          entries += 1;
          removed += usize::from(c.consequent.len() == 1);
        }
        Some(
          Statement::ReturnStatement(_)
          | Statement::BreakStatement(_)
          | Statement::ThrowStatement(_),
        ) => {}
        _ => return,
      }
    }
    // A deleted case label and return pay for about two explicit void slots.
    if entries < 8 || removed < 4 || width - entries > 2 * removed {
      return;
    }

    let t = self.transformer;
    let ast = t.ast;
    let mut values = ast.vec_with_capacity(width);
    s.cases.retain_mut(|c| {
      let Some(Expression::NumericLiteral(n)) = &c.test else { unreachable!() };
      // Fill gaps explicitly so inherited getters cannot affect misses.
      while values.len() < n.value as usize {
        values.push(ast.void_0(SPAN).into());
      }
      if table_result(c) {
        let Some(Statement::ReturnStatement(r)) = c.consequent.pop() else { unreachable!() };
        values.push(r.unbox().argument.unwrap().into());
        if c.consequent.is_empty() {
          return false;
        }
        c.consequent.push(ast.statement_break(SPAN, None));
      } else {
        values.push(ast.void_0(SPAN).into());
      }
      !matches!(c.consequent.as_slice(), [Statement::BreakStatement(b)] if b.label.is_none())
    });

    let name = t.reserve_generated_name("__results");
    let key = t.reserve_generated_name("__key");
    let kind = VariableDeclarationKind::Const;
    let var = |id: Atom<'a>| ast.expression_identifier(SPAN, id);
    let value = std::mem::replace(&mut s.discriminant, var(key));
    let empty = s.cases.is_empty();
    self.tables.push(t.const_declarator(name, ast.expression_array(SPAN, values)));
    let key = if empty {
      body.statements.pop();
      value
    } else {
      let binding =
        ast.declaration_variable(SPAN, kind, ast.vec1(t.const_declarator(key, value)), false);
      let before = body.statements.len() - 1;
      body.statements.insert(before, Statement::from(binding));
      var(key)
    };
    let call = ast.expression_call(
      SPAN,
      var(self.helper),
      NONE,
      ast.vec_from_array([key.into(), var(name).into()]),
      false,
    );
    body.statements.push(ast.statement_return(SPAN, Some(call)));
  }
}

impl<'a> Transformer<'a> {
  pub(super) fn table_returns(&self, program: &mut Program<'a>) {
    if !self.semantic.source_text().contains("switch") {
      return;
    }
    let helper = self.reserve_generated_name("__lookup");
    let mut pass = SwitchTables { transformer: self, helper, tables: self.ast.vec() };
    pass.visit_program(program);
    if pass.tables.is_empty() {
      return;
    }
    let decl =
      self.ast.declaration_variable(SPAN, VariableDeclarationKind::Const, pass.tables, false);
    program.body.insert(0, Statement::from(decl));
    // Reject non-numbers before any conversion. Only read own, in-bounds slots.
    program.body.push(self.parse_table_helper(format!(
      "function {helper}(x,a){{if(typeof x==='number'&&x>>>0===x&&x<a.length)return a[x]}}"
    )));
  }
}
