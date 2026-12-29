use std::{
  cell::{Cell, OnceCell, RefCell},
  hash::{DefaultHasher, Hasher},
  rc::Rc,
};

use oxc::{
  allocator::{Allocator, CloneIn},
  ast::{
    AstBuilder, NONE,
    ast::{
      AssignmentTarget, BinaryOperator, BindingIdentifier, BindingPattern, Expression,
      ForStatementLeft, FormalParameterKind, FunctionType, IdentifierReference, LogicalOperator,
      NumberBase, Program, SimpleAssignmentTarget, Statement, UnaryOperator,
      VariableDeclarationKind,
    },
  },
  semantic::{ScopeId, Semantic, SymbolId},
  span::{Atom, GetSpan, SPAN, Span},
};
use rustc_hash::FxHashMap;

use crate::{
  TreeShakeConfig,
  analyzer::conditional::ConditionalDataMap,
  dep::IncludedAtoms,
  folding::ConstantFolder,
  mangling::{Mangler, ManglingStats},
  utils::ExtraData,
};

pub struct Transformer<'a> {
  pub config: &'a TreeShakeConfig,
  pub allocator: &'a Allocator,
  pub path: Atom<'a>,
  pub data: &'a ExtraData,
  pub included_atoms: &'a IncludedAtoms,
  pub conditional_data: &'a ConditionalDataMap<'a>,
  pub folder: &'a ConstantFolder<'a>,
  pub mangler: Rc<RefCell<&'a mut Mangler<'a>>>,
  pub semantic: Semantic<'a>,
  pub mangling_stats: Option<Rc<RefCell<ManglingStats>>>,

  pub ast: AstBuilder<'a>,

  pub var_decls: RefCell<FxHashMap<SymbolId, bool>>,
  /// The block statement has already exited, so we can and only can transform declarations themselves
  pub declaration_only: Cell<bool>,
  unused_assignment_target_name: OnceCell<Atom<'a>>,
  non_nullish_helper_name: OnceCell<Atom<'a>>,
  reserved_names: OnceCell<RefCell<FxHashMap<Atom<'a>, usize>>>,
  pub has_super_class: RefCell<Vec<bool>>,
}

impl<'a> Transformer<'a> {
  /// Keep a folded wrapper from turning into a direct anonymous function initializer.
  /// Parentheses retain function name inference, while sequences, logical expressions, and
  /// conditionals do not. If folding erased one of those wrappers, preserve that distinction.
  pub fn prevent_inferred_function_name(
    &self,
    original: &Expression<'a>,
    transformed: Option<Expression<'a>>,
  ) -> Option<Expression<'a>> {
    if matches!(
      original.without_parentheses(),
      Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::ClassExpression(_)
    ) {
      return transformed;
    }

    let transformed = transformed?;
    if !transformed.is_anonymous_function_definition() {
      return Some(transformed);
    }

    let span = transformed.span();
    let mut expressions = self.ast.vec();
    expressions.push(self.build_unused_expression(SPAN));
    expressions.push(transformed);
    Some(self.ast.expression_sequence(span, expressions))
  }

  pub fn new(
    config: &'a TreeShakeConfig,
    allocator: &'a Allocator,
    path: Atom<'a>,
    data: &'a ExtraData,
    included_atoms: &'a IncludedAtoms,
    conditional_data: &'a ConditionalDataMap<'a>,
    folder: &'a ConstantFolder<'a>,
    mangler: Rc<RefCell<&'a mut Mangler<'a>>>,
    semantic: Semantic<'a>,
    mangling_stats: Option<Rc<RefCell<ManglingStats>>>,
  ) -> Self {
    Transformer {
      config,
      allocator,
      path,
      data,
      included_atoms,
      conditional_data,
      folder,
      mangler,
      semantic,
      mangling_stats,

      ast: AstBuilder::new(allocator),

      var_decls: Default::default(),
      declaration_only: Cell::new(false),
      unused_assignment_target_name: OnceCell::new(),
      non_nullish_helper_name: OnceCell::new(),
      reserved_names: OnceCell::new(),
      has_super_class: Default::default(),
    }
  }

  pub fn transform_program(&self, node: &'a Program<'a>) -> Program<'a> {
    let Program { span, source_type, source_text, comments, hashbang, directives, body, .. } = node;

    let mut transformed_body = self.ast.vec();

    for statement in body {
      if let Some(statement) = self.transform_statement(statement) {
        transformed_body.push(statement);
      }
    }

    self.patch_var_declarations(node.scope_id.get().unwrap(), &mut transformed_body);

    if let Some(&name) = self.unused_assignment_target_name.get() {
      transformed_body.push(self.build_unused_assignment_target_definition(name));
    }
    if let Some(&name) = self.non_nullish_helper_name.get() {
      transformed_body.insert(0, self.build_non_nullish_helper_definition(name));
    }

    self.ast.program(
      *span,
      *source_type,
      source_text,
      self.clone_node(comments),
      self.clone_node(hashbang),
      self.clone_node(directives),
      transformed_body,
    )
  }

  pub fn update_var_decl_state(&self, symbol: SymbolId, is_declaration: bool) {
    if !self.semantic.scoping().symbol_flags(symbol).is_function_scoped_declaration() {
      return;
    }
    let mut var_decls = self.var_decls.borrow_mut();
    if is_declaration {
      var_decls.insert(symbol, false);
    } else {
      var_decls.entry(symbol).or_insert(true);
    }
  }

  /// Append missing var declarations at the end of the function body or program
  pub fn patch_var_declarations(
    &self,
    scope_id: ScopeId,
    statements: &mut oxc::allocator::Vec<'a, Statement<'a>>,
  ) {
    let bindings = self.semantic.scoping().get_bindings(scope_id);
    if bindings.is_empty() {
      return;
    }

    let var_decls = self.var_decls.borrow();
    let mut declarations = self.ast.vec();
    for symbol_id in bindings.values() {
      if var_decls.get(symbol_id) == Some(&true) {
        let name = self.semantic.scoping().symbol_name(*symbol_id);
        let span = self.semantic.scoping().symbol_span(*symbol_id);
        declarations.push(self.ast.variable_declarator(
          span,
          VariableDeclarationKind::Var,
          self.ast.binding_pattern_binding_identifier(span, self.ast.atom(name)),
          NONE,
          None,
          false,
        ));
      }
    }

    if !declarations.is_empty() {
      statements.push(Statement::from(self.ast.declaration_variable(
        SPAN,
        VariableDeclarationKind::Var,
        declarations,
        false,
      )));
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn clone_node<T: CloneIn<'a>>(&self, node: &T) -> T::Cloned {
    node.clone_in(self.allocator)
  }

  fn reserve_generated_name(&self, preferred: &str) -> Atom<'a> {
    let mut reserved_names = self
      .reserved_names
      .get_or_init(|| {
        let scoping = self.semantic.scoping();
        RefCell::new(
          scoping
            .symbol_names()
            .chain(scoping.root_unresolved_references().keys().copied())
            .map(|name| (self.ast.atom(name), 0))
            .collect(),
        )
      })
      .borrow_mut();
    let preferred = self.ast.atom(preferred);
    let mut name = preferred;
    while reserved_names.contains_key(&name) {
      let suffix = reserved_names.get_mut(&preferred).unwrap();
      name = self.ast.atom(&format!("{preferred}_{suffix}"));
      *suffix += 1;
    }
    reserved_names.insert(name, 0);
    name
  }

  pub fn build_unused_binding_identifier(&self, span: Span) -> BindingIdentifier<'a> {
    let text = self.semantic.source_text().as_bytes();
    let start = 5.max(span.start as usize) - 5;
    let end = text.len().min(span.end as usize + 5);

    let mut hasher = DefaultHasher::new();
    hasher.write(&text[start..end]);
    let hash = hasher.finish() % 0xFFFF;
    let name = self.reserve_generated_name(&format!("__unused_{hash:04X}"));
    self.ast.binding_identifier(span, name)
  }

  pub fn build_unused_binding_pattern(&self, span: Span) -> BindingPattern<'a> {
    BindingPattern::BindingIdentifier(self.ast.alloc(self.build_unused_binding_identifier(span)))
  }

  pub fn build_unused_identifier_reference_write(&self, span: Span) -> IdentifierReference<'a> {
    let name =
      self.unused_assignment_target_name.get_or_init(|| self.reserve_generated_name("__unused__"));
    self.ast.identifier_reference(span, *name)
  }

  pub fn build_unused_simple_assignment_target(&self, span: Span) -> SimpleAssignmentTarget<'a> {
    SimpleAssignmentTarget::AssignmentTargetIdentifier(
      self.ast.alloc(self.build_unused_identifier_reference_write(span)),
    )
  }

  pub fn build_unused_assignment_target(&self, span: Span) -> AssignmentTarget<'a> {
    // The commented doesn't work because nullish value can't be destructured
    // self.ast.assignment_target_assignment_target_pattern(
    //   self.ast.assignment_target_pattern_object_assignment_target(
    //     span,
    //     self.ast.vec(),
    //     None,
    //   ),
    // )
    AssignmentTarget::from(self.build_unused_simple_assignment_target(span))
  }

  pub fn build_unused_assignment_target_in_rest(&self, span: Span) -> AssignmentTarget<'a> {
    AssignmentTarget::from(self.build_unused_simple_assignment_target(span))
  }

  pub fn build_unused_for_statement_left(&self, span: Span) -> ForStatementLeft<'a> {
    ForStatementLeft::from(self.build_unused_assignment_target(span))
  }

  pub fn build_unused_expression(&self, span: Span) -> Expression<'a> {
    self.ast.expression_numeric_literal(span, 0.0, None, NumberBase::Decimal)
  }

  pub fn build_negate_expression(&self, expression: Expression<'a>) -> Expression<'a> {
    self.ast.expression_unary(expression.span(), UnaryOperator::LogicalNot, expression)
  }

  pub fn build_object_spread_effect(&self, span: Span, argument: Expression<'a>) -> Expression<'a> {
    self.ast.expression_object(
      span,
      self.ast.vec1(self.ast.object_property_kind_spread_property(span, argument)),
    )
  }

  fn build_unused_assignment_target_definition(&self, name: Atom<'a>) -> Statement<'a> {
    Statement::from(self.ast.declaration_variable(
      SPAN,
      VariableDeclarationKind::Var,
      self.ast.vec1(self.ast.variable_declarator(
        SPAN,
        VariableDeclarationKind::Var,
        self.ast.binding_pattern_binding_identifier(SPAN, name),
        NONE,
        None,
        false,
      )),
      false,
    ))
  }

  fn build_non_nullish_helper_definition(&self, name: Atom<'a>) -> Statement<'a> {
    Statement::from(self.ast.declaration_function(
      SPAN,
      FunctionType::FunctionDeclaration,
      Some(self.ast.binding_identifier(SPAN, name)),
      false,
      false,
      false,
      NONE,
      NONE,
      self.ast.formal_parameters(
        SPAN,
        FormalParameterKind::FormalParameter,
        self.ast.vec1(self.ast.formal_parameter(
          SPAN,
          self.ast.vec(),
          self.ast.binding_pattern_binding_identifier(SPAN, "v"),
          NONE,
          NONE,
          false,
          None,
          false,
          false,
        )),
        NONE,
      ),
      NONE,
      Some(self.ast.function_body(
        SPAN,
        self.ast.vec(),
        self.ast.vec1(self.ast.statement_return(
          SPAN,
          Some(self.ast.expression_logical(
            SPAN,
            self.ast.expression_binary(
              SPAN,
              self.ast.expression_identifier(SPAN, "v"),
              BinaryOperator::StrictInequality,
              self.ast.expression_null_literal(SPAN),
            ),
            LogicalOperator::And,
            self.ast.expression_binary(
              SPAN,
              self.ast.expression_identifier(SPAN, "v"),
              BinaryOperator::StrictInequality,
              self.ast.void_0(SPAN),
            ),
          )),
        )),
      )),
    ))
  }

  pub fn build_chain_expression_mock(
    &self,
    span: Span,
    left: Expression<'a>,
    right: Expression<'a>,
  ) -> Expression<'a> {
    let name =
      self.non_nullish_helper_name.get_or_init(|| self.reserve_generated_name("__non_nullish__"));
    self.ast.expression_logical(
      span,
      self.ast.expression_call(
        left.span(),
        self.ast.expression_identifier(span, *name),
        NONE,
        self.ast.vec1(left.into()),
        false,
      ),
      LogicalOperator::And,
      right,
    )
  }
}
