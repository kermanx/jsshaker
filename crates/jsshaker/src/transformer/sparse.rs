use super::{Transformer, alias::writes_in};
use oxc::{
  ast::{NONE, ast::*},
  span::{Atom, GetSpan, SPAN},
};
use rustc_hash::{FxHashMap, FxHashSet};

// The low five bits carry data. Bit five signals another digit.
// An explicit alphabet keeps the decoder independent of string methods.
const DIGITS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789$_";

fn append(output: &mut String, mut n: u32) {
  while n >= 32 {
    output.push(DIGITS.as_bytes()[(n as usize & 31) | 32] as char);
    n >>= 5;
  }
  output.push(DIGITS.as_bytes()[n as usize] as char);
}

// Leave two tag bits in a nonnegative JS signed word.
fn number(n: &NumericLiteral) -> Option<u32> {
  let value = n.value as u32;
  (!n.value.is_sign_negative() && n.value == value as f64 && value < (1 << 29)).then_some(value)
}

#[derive(Default)]
struct Rows<'a> {
  widths: Vec<usize>,
  values: Vec<Atom<'a>>,
  indices: FxHashMap<Atom<'a>, u32>,
  other: Vec<Expression<'a>>,
  // Property keys and values, the two leading arguments, then pair heads.
  columns: [String; 5],
  distinct: FxHashSet<u32>,
  cells: usize,
}

impl<'a> Rows<'a> {
  fn cell(
    &mut self,
    t: &Transformer<'a>,
    stable: &FxHashSet<Atom<'a>>,
    column: usize,
    expr: &Expression<'a>,
  ) -> Option<()> {
    let word = match expr {
      Expression::NumericLiteral(n) => number(n)? << 2,
      Expression::Identifier(id) if stable.contains(&id.name) => {
        let index = *self.indices.entry(id.name).or_insert_with(|| {
          self.values.push(id.name);
          (self.values.len() - 1) as u32
        });
        if index >= 1 << 29 {
          return None;
        }
        index << 2 | 1
      }
      Expression::ArrayExpression(a) => {
        if let [
          ArrayExpressionElement::NumericLiteral(x),
          ArrayExpressionElement::NumericLiteral(y),
        ] = a.elements.as_slice()
        {
          append(&mut self.columns[4], number(x)?);
          number(y)? << 2 | 3
        } else {
          // May allocate these arrays before earlier calls, but never duplicate or share them.
          if !a.elements.iter().all(|e| matches!(e, ArrayExpressionElement::NumericLiteral(_))) {
            return None;
          }
          self.other.push(t.clone_node(expr));
          2
        }
      }
      _ => return None,
    };
    append(&mut self.columns[column], word);
    self.cells += 1;
    self.distinct.insert(word);
    Some(())
  }

  // Bare objects and calls f(a,b) or f(a,b,{...}). Record the call bit
  // separately from the width so an empty object is not an omitted argument.
  fn collect(
    t: &Transformer<'a>,
    stable: &FxHashSet<Atom<'a>>,
    array: &ArrayExpression<'a>,
  ) -> Option<(Option<Atom<'a>>, Self)> {
    if array.elements.len() < 16 {
      return None;
    }
    let mut rows = Self::default();
    let mut callee = None;
    for element in &array.elements {
      let (object, flag) = match element {
        ArrayExpressionElement::ObjectExpression(o) => (o, 0),
        ArrayExpressionElement::CallExpression(c) if !c.optional => {
          let Expression::Identifier(f) = &c.callee else { return None };
          if !stable.contains(&f.name) || *callee.get_or_insert(f.name) != f.name {
            return None;
          }
          let [a, b, tail @ ..] = c.arguments.as_slice() else { return None };
          rows.cell(t, stable, 2, a.as_expression()?)?;
          rows.cell(t, stable, 3, b.as_expression()?)?;
          match tail {
            [] => {
              rows.widths.push(1);
              continue;
            }
            [Argument::ObjectExpression(o)] => (o, 3),
            _ => return None,
          }
        }
        _ => return None,
      };
      rows.widths.push(object.properties.len() * 2 + flag);
      for entry in &object.properties {
        let p = entry.as_property()?;
        let name = p.key.static_name()?;
        let key = name.parse::<u32>().ok()?;
        if p.computed || key > i32::MAX as u32 || key.to_string() != name {
          return None;
        }
        append(&mut rows.columns[0], key);
        rows.cell(t, stable, 1, &p.value)?;
      }
    }
    Some((callee, rows))
  }
}

impl<'a> Transformer<'a> {
  pub(super) fn group_sparse_rows(&self, program: &mut Program<'a>) {
    // Only the direct body of an anonymous IIFE in a module initializer.
    // Advance identifier reads only for initialized, never reassigned locals.
    let mut candidates = vec![];
    let mut score = 0;
    for stmt in &mut program.body {
      let Statement::VariableDeclaration(top) = stmt else { continue };
      for item in &mut top.declarations {
        let Some(Expression::CallExpression(call)) = &mut item.init else { continue };
        let Expression::FunctionExpression(f) = call.callee.without_parentheses_mut() else {
          continue;
        };
        if f.id.is_some()
          || f.r#async
          || f.generator
          || !f.params.items.is_empty()
          || f.params.rest.is_some()
        {
          continue;
        }
        let Some(body) = &mut f.body else { continue };
        let writes = writes_in(body);
        let mut stable = FxHashSet::default();
        for stmt in &mut body.statements {
          let Statement::VariableDeclaration(d) = stmt else { continue };
          for var in &mut d.declarations {
            let initialized = var.init.is_some();
            if let Some(Expression::ObjectExpression(o)) = &mut var.init {
              for prop in &mut o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = prop else { continue };
                if let Expression::ArrayExpression(a) = &p.value
                  && let Some((callee, rows)) = Rows::collect(self, &stable, a)
                {
                  // Repeated rows are already cheap in gzip. Limit the credit
                  // for a table to four cells per distinct encoded value.
                  score += rows.cells.min(4 * rows.distinct.len());
                  candidates.push((&mut p.value, callee, rows));
                }
              }
            }
            if initialized
              && let BindingPattern::BindingIdentifier(id) = &var.id
              && writes.get(&id.name) == Some(&1)
            {
              stable.insert(id.name);
            }
          }
        }
      }
    }

    // Amortize the decoder and its lookups across large groups.
    if score < 1024 {
      return;
    }
    let ast = self.ast;
    let helper = self.reserve_generated_name("__readRows");
    let data = self.reserve_generated_name("__rowData");
    let mut tables = ast.vec();
    let id = |name| ast.expression_identifier(SPAN, name);
    let num = |n: usize| ast.expression_numeric_literal(SPAN, n as f64, None, NumberBase::Decimal);
    for (expr, callee, rows) in candidates {
      let slot = ast.member_expression_computed(SPAN, id(data), num(tables.len()), false);
      let columns = ast.vec_from_iter(
        rows
          .columns
          .into_iter()
          .map(|s| ast.expression_string_literal(SPAN, ast.atom(&s), None).into()),
      );
      tables.push(ast.expression_array(SPAN, columns).into());
      let bindings = ast.vec_from_iter(rows.values.into_iter().map(|v| id(v).into()));
      let widths = ast.vec_from_iter(rows.widths.into_iter().map(|w| num(w).into()));
      let extras = ast.vec_from_iter(rows.other.into_iter().map(Into::into));
      let args = ast.vec_from_array([
        callee.map(id).unwrap_or_else(|| ast.void_0(SPAN)).into(),
        ast.expression_array(SPAN, bindings).into(),
        ast.expression_array(SPAN, widths).into(),
        ast.expression_array(SPAN, extras).into(),
        slot.into(),
      ]);
      *expr = ast.expression_call(expr.span(), id(helper), NONE, args, false);
    }
    let item = self.const_declarator(data, ast.expression_array(SPAN, tables));
    let at = program.body.iter().take_while(|s| s.span() == SPAN).count();
    let d = ast.declaration_variable(SPAN, VariableDeclarationKind::Const, ast.vec1(item), false);
    program.body.insert(at, Statement::from(d));
    // The widths double as dense output storage. Only read own slots, and
    // construct on a null prototype before restoring ordinary object semantics.
    program.body.push(self.parse_table_helper(format!(
      "function {helper}(f,u,s,z,data){{
       const id={{__proto__:null}},abc='{DIGITS}';
       for(let i=0;i<abc.length;i++)id[abc[i]]=i;
       function stream(text){{let q=0;return function(){{
         let n=0,i=0;for(;;){{let h=id[text[q++]];n|=(h&31)<<i;if(h<32)return n;i+=5}}
       }}}}
       let key=stream(data[0]),val=stream(data[1]),x=stream(data[2]),y=stream(data[3]),head=stream(data[4]),j=0;
       function read(next){{let a=next(),tag=a&3,n=a>>2;
         return tag===0?n:tag===1?u[n]:tag===3?[head(),n]:z[j++]}}
       for(let i=0;i<s.length;i++){{
         let r=s[i],call=r&1,a,b;
         if(call){{a=read(x);b=read(y);if(r===1){{s[i]=f(a,b);continue}}r-=3}}
         let o={{__proto__:null}};for(;r>0;r-=2)o[key()]=read(val);
         s[i]=call?f(a,b,{{...o}}):{{...o}}
       }}return s}}"
    )));
  }
}
