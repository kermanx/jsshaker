use super::Transformer;
use oxc::{
  allocator::TakeIn,
  ast::{NONE, ast::*},
  span::{Atom, GetSpan, SPAN},
};
use rustc_hash::FxHashMap;

fn entry<'a, 'v>(p: &'v ObjectPropertyKind<'a>) -> Option<(Atom<'a>, &'v Expression<'a>)> {
  let p = p.as_property()?;
  Some((super::table::key(p)?, &p.value))
}

fn word(n: &NumericLiteral) -> Option<u32> {
  let value = n.value as u32;
  (n.value.to_bits() == (value as f64).to_bits()).then_some(value)
}

// Width counts big-endian bytes, or hex digits if a prefix is present.
// The string prefix and digit width must match throughout a run.
#[derive(Clone, Copy, PartialEq)]
struct Format<'a>(usize, Option<&'a str>);

fn matches_word<'a>(x: u32, value: &Expression<'a>) -> Option<Format<'a>> {
  match value {
    Expression::ArrayExpression(a) if (1..=4).contains(&a.elements.len()) => {
      let mut packed = 0;
      for e in &a.elements {
        let ArrayExpressionElement::NumericLiteral(n) = e else { return None };
        let byte = word(n).filter(|v| *v < 256)?;
        packed = packed << 8 | byte;
      }
      (packed == x).then_some(Format(a.elements.len(), None))
    }
    Expression::StringLiteral(s) if !s.lone_surrogates => {
      let text = s.value.as_str();
      let prefix = text.strip_suffix(&format!("{x:x}"))?.trim_end_matches('0');
      let width = text.len() - prefix.len();
      (width <= 8).then_some(Format(width, Some(prefix)))
    }
    _ => None,
  }
}

struct Run<'a> {
  at: usize,
  start: usize,
  len: usize,
  format: Format<'a>,
}

impl<'a> Transformer<'a> {
  // Compare candidate dictionaries against exact unsigned integer tables.
  // Bound repeated scans and emit at most one shared table in a module.
  pub(super) fn share_word_tables(
    &self,
    mut tables: Vec<&mut ObjectExpression<'a>>,
    mut budget: usize,
  ) -> Option<(Statement<'a>, Statement<'a>)> {
    let ast = self.ast;
    for base in 0..tables.len() {
      let source = &tables[base].properties;
      if source.len() < 64 {
        continue;
      }
      let mut words = Vec::new();
      let mut index = FxHashMap::default();
      for p in source {
        let Some((key, Expression::NumericLiteral(n))) = entry(p) else { break };
        let Some(x) = word(n) else { break };
        if index.insert(key, (words.len(), x)).is_some() {
          break;
        }
        words.push((key, x));
      }
      if words.len() != source.len() {
        continue;
      }

      let mut plans = Vec::new();
      let mut saved = 0;
      let mut minimum = 128;
      for (i, o) in tables.iter().enumerate() {
        if i == base {
          continue;
        }
        budget = budget.checked_sub((o.span.size() as usize).max(o.properties.len()))?;
        let mut runs = Vec::<Run>::new();
        for (at, p) in o.properties.iter().enumerate() {
          let Some((key, value)) = entry(p) else { continue };
          let Some(&(start, x)) = index.get(&key) else { continue };
          let Some(format) = matches_word(x, value) else { continue };
          if let Some(r) = runs.last_mut()
            && r.start + r.len == start
            && r.at + r.len == at
            && r.format == format
          {
            r.len += 1;
          } else {
            runs.push(Run { at, start, len: 1, format });
          }
        }
        runs.retain(|r| r.len >= 8);
        // The first range replaces the table. Charge half a minimum run
        // for each extra spread and call on fragmented dictionaries.
        minimum += 4 * runs.len().saturating_sub(1);
        for r in &runs {
          saved += r.len;
        }
        if !runs.is_empty() {
          plans.push((i, runs));
        }
      }
      // Cover the helper and the extra storage for the key/value pairs.
      if saved < words.len().max(minimum) {
        continue;
      }
      plans.push((base, vec![Run { at: 0, start: 0, len: words.len(), format: Format(0, None) }]));
      let data = self.reserve_generated_name("__words");
      let helper = self.reserve_generated_name("__wordRange");
      let num = |x: f64| ast.expression_numeric_literal(SPAN, x, None, NumberBase::Decimal);
      let mut slots = ast.vec_with_capacity(2 * words.len());
      for (k, v) in words {
        slots.push(ast.expression_string_literal(SPAN, k, None).into());
        slots.push(num(v as f64).into());
      }
      let var = self.const_declarator(data, ast.expression_array(SPAN, slots));
      let decl =
        ast.declaration_variable(SPAN, VariableDeclarationKind::Const, ast.vec1(var), false);
      for (i, runs) in plans {
        let props = &mut tables[i].properties;
        let mut old = props.take_in(ast).into_iter().enumerate();
        let mut runs = runs.into_iter().peekable();
        while let Some((j, p)) = old.next() {
          let Some(r) = runs.next_if(|r| r.at == j) else {
            props.push(p);
            continue;
          };
          old.nth(r.len - 2);
          let Format(width, prefix) = r.format;
          let mut args = ast.vec_from_array([
            num((2 * r.start) as f64).into(),
            num((2 * (r.start + r.len)) as f64).into(),
            num(width as f64).into(),
          ]);
          if let Some(prefix) = prefix {
            args.push(ast.expression_string_literal(SPAN, ast.atom(prefix), None).into());
          }
          let call = ast.expression_call(
            p.span(),
            ast.expression_identifier(SPAN, helper),
            NONE,
            args,
            false,
          );
          props.push(ast.object_property_kind_spread_property(p.span(), call));
        }
      }
      // Spread the temporary object to retain ordinary property descriptors.
      // Every array write is to an existing own slot, even under hostile setters.
      let helper = self.parse_table_helper(format!(
        "function {helper}(i,n,w,p){{let t={{__proto__:null}},h='0123456789abcdef';
         for(;i<n;i+=2){{let x={data}[i+1],v=x;
          if(p!==void 0){{v='';for(let j=w;j;j--){{v=h[x&15]+v;x>>>=4}}v=p+v}}
          else if(w){{v=[0,0,0,0];v.length=w;for(let j=w;j;){{v[--j]=x&255;x>>>=8}}}}
          t[{data}[i]]=v}}return t}}"
      ));
      return Some((Statement::from(decl), helper));
    }
    None
  }
}
