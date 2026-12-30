use super::Transformer;
use oxc::{
  ast::{NONE, ast::*},
  parser::Parser,
  span::{Atom, ContentEq, GetSpan, SPAN, SourceType, Span},
};
use oxc_ast_visit::VisitMut;
use std::collections::BTreeMap;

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
    program.body.extend(helpers);
  }

  fn table_helper(&self, name: Atom<'a>, width: usize) -> Statement<'a> {
    // Avoid inherited setters on the temporary. Spread restores the ordinary prototype.
    let row = (1..=width).map(|j| format!("a[i+{j}*n]")).collect::<Vec<_>>().join(",");
    let source = self.allocator.alloc_str(&format!(
      "function {name}(a){{let t={{__proto__:null}},k=0;
       for(let i=0,n=a.length/{};i<n;i++)t[k+=a[i]]=[{row}];return {{...t}}}}",
      width + 1
    ));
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
