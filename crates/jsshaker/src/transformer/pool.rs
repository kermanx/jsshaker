use super::{Transformer, share::WINDOW};
use crate::mangling::{SINGLE_CHAR_NAMES, get_mangled_name};
use oxc::{
  allocator::TakeIn,
  ast::{AstType, ast::*},
  span::{Atom, GetSpan, SPAN},
};
use oxc_ast_visit::{VisitMut, walk_mut};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Default)]
struct Uses<'a> {
  first: usize,
  last: usize,
  count: usize,
  distant: usize,
  saved: usize,
  // The second estimate also counts data keys. It must not promote
  // them into the slots reserved for distant literals and members.
  total: usize,
  start: usize,
  last_region: usize,
  regions: usize,
  frequent_only: bool,
  name: Option<Atom<'a>>,
}

struct Strings<'a, 't> {
  transformer: &'t Transformer<'a>,
  uses: FxHashMap<Atom<'a>, Uses<'a>>,
  pos: usize,
  replacing: bool,
}

// The other references trade either quotes or a dot for an identifier.
// Changing a data key to [name] has its own cost and eligibility rules.
const DATA_KEY: usize = 0;
const MIN_USES: usize = 6;

impl<'a> Strings<'a, '_> {
  fn reference(&mut self, value: Atom<'a>, overhead: usize) -> Option<Atom<'a>> {
    if value.len() < 4 {
      return None;
    }
    if self.replacing {
      let u = self.uses.get(&value)?;
      if overhead == DATA_KEY && (!u.frequent_only && value.len() < 6 || u.total < MIN_USES) {
        return None;
      }
      return u.name;
    }
    let entry =
      self.uses.entry(value).or_insert_with(|| Uses { start: self.pos, ..Uses::default() });
    // Half windows reduce the effect of arbitrary block boundaries.
    let region = self.pos / (WINDOW / 2);
    if entry.total == 0 || entry.last_region != region {
      entry.regions += 1;
      entry.last_region = region;
    }
    entry.total += 1;
    // Keep the original member and literal cost model independent of keys.
    if overhead == DATA_KEY {
      return None;
    }
    if entry.count == 0 {
      entry.last = self.pos;
      entry.first = self.pos;
    }
    if self.pos > entry.last + WINDOW {
      entry.distant += value.len();
      entry.last = self.pos;
    }
    entry.saved += value.len().saturating_sub(overhead);
    entry.count += 1;
    None
  }
}

impl<'a> VisitMut<'a> for Strings<'a, '_> {
  fn enter_node(&mut self, _: AstType) {
    self.pos += 2;
  }
  fn visit_string_literal(&mut self, s: &mut StringLiteral<'a>) {
    self.pos += s.value.len() + 2;
  }
  // A computed __proto__ creates an own property instead of setting the
  // prototype. Also leave shorthand, methods and inferred names alone.
  fn visit_object_property(&mut self, p: &mut ObjectProperty<'a>) {
    let key = match &p.key {
      PropertyKey::StaticIdentifier(id) => Some(id.name),
      PropertyKey::StringLiteral(s) if !s.lone_surrogates => Some(s.value),
      _ => None,
    };
    if !p.computed
      && !p.method
      && !matches!(
        p.value.without_parentheses(),
        Expression::FunctionExpression(_)
          | Expression::ClassExpression(_)
          | Expression::ArrowFunctionExpression(_)
      )
      && !p.shorthand
      && p.kind == PropertyKind::Init
      && let Some(key) = key
      && key != "__proto__"
      && let Some(name) = self.reference(key, DATA_KEY)
    {
      p.key = self.transformer.ast.expression_identifier(p.key.span(), name).into();
      p.computed = true;
    }
    walk_mut::walk_object_property(self, p);
  }
  // Keep remaining keys and module and asset specifiers in their original syntax.
  fn visit_property_key(&mut self, _: &mut PropertyKey<'a>) {}
  fn visit_import_expression(&mut self, _: &mut ImportExpression<'a>) {}
  fn visit_call_expression(&mut self, c: &mut CallExpression<'a>) {
    if !c.callee.is_specific_id("require")
      && !c.callee.is_specific_member_access("require", "resolve")
    {
      walk_mut::walk_call_expression(self, c);
    }
  }
  fn visit_new_expression(&mut self, c: &mut NewExpression<'a>) {
    if !c.callee.is_specific_id("URL")
      && !c.callee.is_specific_id("Worker")
      && !c.callee.is_specific_id("SharedWorker")
    {
      walk_mut::walk_new_expression(self, c);
    }
  }
  fn visit_expression(&mut self, expr: &mut Expression<'a>) {
    if let Expression::StringLiteral(s) = expr
      && !s.lone_surrogates
      && let Some(name) = self.reference(s.value, 1)
    {
      *expr = self.transformer.ast.expression_identifier(s.span, name);
    } else {
      walk_mut::walk_expression(self, expr);
    }
  }
  fn visit_member_expression(&mut self, member: &mut MemberExpression<'a>) {
    walk_mut::walk_member_expression(self, member);
    if let MemberExpression::StaticMemberExpression(s) = member
      && !matches!(s.object, Expression::Super(_))
      && let Some(name) = self.reference(s.property.name, 4)
    {
      let ast = self.transformer.ast;
      let key = ast.expression_identifier(s.property.span, name);
      *member = ast.member_expression_computed(s.span, s.object.take_in(ast), key, s.optional);
    }
  }
}

impl<'a> Transformer<'a> {
  pub(super) fn pool_constants(&self, program: &mut Program<'a>) {
    // An import cycle can invoke an exported function before the first
    // declaration runs. Keep new lexical dependencies out of early callees.
    let scoping = self.semantic.scoping();
    let early = program.body.iter().any(|stmt| match stmt {
      Statement::ExportDefaultDeclaration(d) => {
        matches!(d.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(_))
      }
      Statement::ExportNamedDeclaration(d) if d.source.is_none() => {
        matches!(d.declaration, Some(Declaration::FunctionDeclaration(_)))
          || d.specifiers.iter().any(|s| {
            scoping
              .get_root_binding(s.local.name().as_str())
              .is_none_or(|id| scoping.symbol_flags(id).is_function())
          })
      }
      _ => false,
    });
    let blocked = if early {
      let Some(names) = super::alias::early_functions(program) else { return };
      Some(names)
    } else {
      self.table_returns(program);
      None
    };
    let ast = self.ast;
    let mut strings =
      Strings { transformer: self, uses: FxHashMap::default(), pos: 0, replacing: false };
    visit_evaluated(&mut strings, program, blocked.as_ref());
    // Require a raw size benefit after counting a three-character name
    // (plus brackets for members), and substantial reuse across windows.
    let mut distant = 0;
    let mut distributed = 0;
    strings.uses.retain(|k, u| {
      if u.distant >= 32 && u.saved >= k.len() + 6 {
        distant += u.distant;
        distributed += u.distant.min(256);
        return true;
      }
      // Short names and dense clusters may not pass the distant-use test.
      // Estimate their effective repetition by the geometric mean of uses
      // and occupied regions, charging two bytes for the reference itself.
      // Compare the squared score so the estimate needs no floating point.
      let score_squared =
        u.total.saturating_mul(u.regions).saturating_mul((k.len() - 2).saturating_pow(2));
      u.frequent_only = u.total >= MIN_USES && u.regions >= 2 && score_squared >= 80 * 80;
      u.frequent_only
    });
    // Long literals and runs of similar data can skew the byte estimate.
    // Smaller pools need 4 KiB of reuse (up to 256 bytes per string)
    // and 16 frequent short names across several regions. A computed
    // data key costs extra brackets and cannot justify the pool by itself.
    if distant < WINDOW
      && (distributed < WINDOW / 8
        || strings
          .uses
          .iter()
          .filter(|(k, u)| k.len() < 32 && u.count >= MIN_USES && u.regions >= 3)
          .count()
          < 16)
    {
      return;
    }

    // Manglers often reserve the first names in nested scopes for locals.
    // Eight bindings covered 95% of measured function scopes. Put the least
    // used strings there, then move the most used into the remaining short
    // slots. Keep the rest in source order for compression locality.
    const LOCALS: usize = 8;
    let mut entries: Vec<_> = strings.uses.iter_mut().collect();
    // Keep the additional entries out of the short-name competition.
    entries.sort_unstable_by_key(|(_, u)| u.frequent_only);
    let end = entries.partition_point(|(_, u)| !u.frequent_only);
    entries[end..].sort_unstable_by_key(|(k, u)| (u.start, k.as_str()));
    let primary = &mut entries[..end];
    let mut start = 0;
    if primary.len() > SINGLE_CHAR_NAMES {
      primary.sort_unstable_by_key(|(k, u)| (u.count, u.first, k.as_str()));
      primary[LOCALS..].rotate_right(SINGLE_CHAR_NAMES - LOCALS);
      start = SINGLE_CHAR_NAMES;
    }
    primary[start..].sort_unstable_by_key(|(k, u)| (u.first, k.as_str()));

    let mut declarations = ast.vec_with_capacity(entries.len());
    for (&value, entry) in entries {
      let name = get_mangled_name(declarations.len());
      let name = self.reserve_generated_name(&format!("${name}"));
      entry.name = Some(name);
      declarations
        .push(self.const_declarator(name, ast.expression_string_literal(SPAN, value, None)));
    }
    strings.replacing = true;
    visit_evaluated(&mut strings, program, blocked.as_ref());
    program.body.insert(
      0,
      Statement::from(ast.declaration_variable(
        SPAN,
        VariableDeclarationKind::Const,
        declarations,
        false,
      )),
    );
  }
}

// A function declaration reached through an early export may be used before
// the pool exists. Count and replace exactly the same subset of statements.
fn visit_evaluated<'a>(
  strings: &mut Strings<'a, '_>,
  program: &mut Program<'a>,
  blocked: Option<&FxHashSet<Atom<'a>>>,
) {
  let Some(names) = blocked else {
    return strings.visit_program(program);
  };
  for stmt in &mut program.body {
    match stmt {
      Statement::FunctionDeclaration(f)
        if f.id.as_ref().is_some_and(|id| names.contains(&id.name)) =>
      {
        continue;
      }
      Statement::ExportDefaultDeclaration(_) | Statement::ExportNamedDeclaration(_) => continue,
      _ => strings.visit_statement(stmt),
    }
  }
}
