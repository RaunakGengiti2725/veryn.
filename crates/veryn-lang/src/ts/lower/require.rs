use super::{CallExpression, Expression, Semantic};
use oxc_syntax::reference::Reference;

/// Semantic status of the callee, independent of any runtime binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequireBinding {
    MissingReference,
    Unresolved,
    Bound,
}

impl RequireBinding {
    pub(super) fn from_reference(reference: Option<&Reference>) -> Self {
        match reference {
            None => Self::MissingReference,
            Some(r) if r.symbol_id().is_some() => Self::Bound,
            Some(_) => Self::Unresolved,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequireArgument {
    /// A single ordinary string literal. A lone surrogate has no UTF-8 value.
    Literal(Option<String>),
    /// Includes zero or multiple arguments. Spread positions live in SourceMap.
    Dynamic { count: usize },
}

/// Syntax alone implies neither execution nor a trusted CommonJS loader.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequireSite {
    pub binding: RequireBinding,
    pub optional: bool,
    pub argument: RequireArgument,
}

/// A host candidate permits discovery under an explicit CommonJS assumption,
/// even when lowering emitted no call. Lookup still needs a supported request.
/// Matching an instruction requires an exact emission at the classified site.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequireOrigin {
    HostCandidate,
    Unproven,
}

impl RequireSite {
    pub(super) fn origin(&self, scope_clear: bool) -> RequireOrigin {
        if scope_clear && self.binding == RequireBinding::Unresolved && !self.optional {
            RequireOrigin::HostCandidate
        } else {
            RequireOrigin::Unproven
        }
    }
}

pub(super) fn inspect(call: &CallExpression<'_>, semantic: &Semantic<'_>) -> Option<RequireSite> {
    let Expression::Identifier(id) = call.callee.get_inner_expression() else {
        return None;
    };
    if id.name.as_str() != "require" {
        return None;
    }
    let reference = id
        .reference_id
        .get()
        .map(|r| semantic.scoping().get_reference(r));
    let argument = if let [arg] = call.arguments.as_slice()
        && let Some(Expression::StringLiteral(literal)) =
            arg.as_expression().map(Expression::get_inner_expression)
    {
        RequireArgument::Literal(literal.value.as_str().map(str::to_owned))
    } else {
        RequireArgument::Dynamic {
            count: call.arguments.len(),
        }
    };
    Some(RequireSite {
        binding: RequireBinding::from_reference(reference),
        optional: call.optional,
        argument,
    })
}

// Both classified keys are available only after indexing the inner call.
// Use the exact object node even when several calls share a start byte.
pub(super) fn link_members(
    index: &super::Index<'_, '_>,
    locations: &super::BTreeMap<super::SemanticKey, super::SourceMap>,
    members: &mut super::Members,
) {
    for (&id, outer) in &index.calls {
        let super::AstKind::CallExpression(call) = index.sem.nodes().kind(id) else {
            continue;
        };
        let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
            continue;
        };
        let Expression::CallExpression(loader) = member.object.get_inner_expression() else {
            continue;
        };
        let Some(inner) = index.calls.get(&loader.node_id.get()) else {
            continue;
        };
        let map = &locations[outer.site.function()];
        if !call.optional
            && !member.optional
            && !loader.optional
            && !map.spread.contains_key(&outer.site)
            && inner.site.function() == outer.site.function()
            && map.requires.contains_key(&inner.site)
        {
            members.insert(
                outer.site.clone(),
                (inner.site.clone(), member.property.name.as_str().to_owned()),
            );
        }
    }
}
