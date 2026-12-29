use oxc::allocator;
use rustc_hash::FxHashMap;

use super::{ObjectValue, get::GetPropertyContext};
use crate::{
  analyzer::{Analyzer, rw_tracking::ReadWriteTarget},
  dep::Dep,
  value::{EnumeratedProperties, PropertyKeyValue, Value, escaped},
};

impl<'a> ObjectValue<'a> {
  pub fn enumerate_properties(
    &'a self,
    analyzer: &mut Analyzer<'a>,
    this: Value<'a>,
    dep: Dep<'a>,
  ) -> EnumeratedProperties<'a> {
    if self.included.get() {
      return escaped::enumerate_properties(this, analyzer, dep);
    }

    let mut context = GetPropertyContext {
      this,
      key: analyzer.factory.never,
      values: vec![],
      getters: vec![],
      extra_deps: analyzer.factory.vec(),
      mangable: false,
    };

    self.unknown.borrow_mut().get_value(analyzer, &mut context);
    if let Some(rest) = &self.rest {
      rest.borrow_mut().get_value(analyzer, &mut context);
    }
    let unknown = analyzer
      .factory
      .try_union(allocator::Vec::from_iter_in(context.values.drain(..), analyzer.allocator));

    let mut known = FxHashMap::default();
    let mangable = self.is_mangable();
    for (&key, property) in self.keyed.borrow_mut().iter_mut() {
      if !property.enumerable {
        continue;
      }
      let key_entity = property.key.unwrap_or_else(|| match key {
        PropertyKeyValue::String(name) => {
          analyzer.factory.string(name, mangable.then(|| property.mangling.unwrap()))
        }
        PropertyKeyValue::Symbol(id) => analyzer.factory.symbol(id),
      });
      property.get_value(analyzer, &mut context);
      if let Some(value) = analyzer
        .factory
        .try_union(allocator::Vec::from_iter_in(context.values.drain(..), analyzer.allocator))
      {
        known.insert(key, (property.definite, key_entity, value));
      }
    }

    // Property maps have no JS key order. A getter can change or expose
    // the receiver between reads, so leave these reads to the runtime.
    if !context.getters.is_empty() {
      analyzer.include(this);
      return escaped::enumerate_properties(this, analyzer, dep);
    }

    if !self.immutable {
      analyzer.track_read(self.cf_scope.0, ReadWriteTarget::ObjectAll(self.object_id()), None);
    }

    EnumeratedProperties { known, unknown, dep: analyzer.dep((dep, context.extra_deps)) }
  }
}
