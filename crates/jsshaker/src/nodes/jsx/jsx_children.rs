use oxc::{
  allocator,
  ast::ast::{Expression, JSXChild, JSXExpression},
  span::GetSpan,
};

use crate::{analyzer::Analyzer, ast::AstKind2, transformer::Transformer, value::ArgumentsValue};

impl<'a> Analyzer<'a> {
  pub fn exec_jsx_children(
    &mut self,
    node: &'a allocator::Vec<'a, JSXChild<'a>>,
    intrinsic: bool,
  ) -> ArgumentsValue<'a> {
    let mut values = self.factory.vec();
    let mut has_spread = false;
    for child in node {
      let value = match child {
        JSXChild::Text(node) => {
          // Multiline indentation does not produce a child, but a space does.
          if node.value.contains(['\n', '\r'])
            && node.value.trim_matches([' ', '\t', '\n', '\r']).is_empty()
          {
            continue;
          }
          self.exec_jsx_text(node)
        }
        JSXChild::Element(node) => self.exec_jsx_element(node),
        JSXChild::Fragment(node) => self.exec_jsx_fragment(node),
        JSXChild::ExpressionContainer(node) => {
          if matches!(node.expression, JSXExpression::EmptyExpression(_)) {
            continue;
          }
          if intrinsic {
            self.exec_jsx_expression_container_as_jsx_child(node)
          } else {
            self.exec_expression(node.expression.to_expression())
          }
        }
        JSXChild::Spread(node) => {
          has_spread = true;
          self.exec_jsx_spread_child(node)
        }
      };
      values.push(self.factory.computed(value, AstKind2::JSXChild(child)));
    }
    if has_spread {
      self.factory.arguments(&[], Some(self.factory.computed_unknown(values)))
    } else {
      self.factory.arguments(values.into_bump_slice(), None)
    }
  }
}

impl<'a> Transformer<'a> {
  pub fn transform_jsx_children_effect_only(
    &self,
    node: &'a allocator::Vec<'a, JSXChild<'a>>,
  ) -> Vec<Expression<'a>> {
    node.iter().filter_map(|child| self.transform_jsx_child_effect_only(child)).collect()
  }

  fn transform_jsx_child_effect_only(&self, child: &'a JSXChild<'a>) -> Option<Expression<'a>> {
    match child {
      JSXChild::Text(node) => self.transform_jsx_text_effect_only(node),
      JSXChild::Element(node) => self.transform_jsx_element_effect_only(node),
      JSXChild::Fragment(node) => self.transform_jsx_fragment_effect_only(node),
      JSXChild::ExpressionContainer(node) => {
        self.transform_jsx_expression_container_effect_only(node)
      }
      JSXChild::Spread(node) => self.transform_jsx_spread_child_effect_only(node),
    }
  }

  pub fn transform_jsx_children_need_val(
    &self,
    node: &'a allocator::Vec<'a, JSXChild<'a>>,
  ) -> allocator::Vec<'a, JSXChild<'a>> {
    let mut transformed = self.ast.vec_with_capacity(node.len());

    for child in node.iter() {
      transformed.push(match child {
        JSXChild::Text(node) => self.transform_jsx_text_need_val(node),
        JSXChild::ExpressionContainer(node)
          if matches!(node.expression, JSXExpression::EmptyExpression(_)) =>
        {
          JSXChild::ExpressionContainer(self.transform_jsx_expression_container_need_val(node))
        }
        _ if !self.is_included(AstKind2::JSXChild(child)) => {
          // Preserve sibling indices when the component reads only some children.
          let effect = self
            .transform_jsx_child_effect_only(child)
            .unwrap_or_else(|| self.build_unused_expression(child.span()));
          self.ast.jsx_child_expression_container(child.span(), JSXExpression::from(effect))
        }
        JSXChild::Element(node) => JSXChild::Element(self.transform_jsx_element_need_val(node)),
        JSXChild::Fragment(node) => JSXChild::Fragment(self.transform_jsx_fragment_need_val(node)),
        JSXChild::ExpressionContainer(node) => {
          JSXChild::ExpressionContainer(self.transform_jsx_expression_container_need_val(node))
        }
        JSXChild::Spread(node) => JSXChild::Spread(self.transform_jsx_spread_child_need_val(node)),
      })
    }

    transformed
  }
}
