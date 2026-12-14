//! Each optional link bypasses the rest of its spine, including arguments.
//! Compute the outermost expression in source preorder, without recursion.
use super::*;

#[derive(Default)]
pub(super) struct Chains {
    pub roots: BTreeSet<usize>,
    pub tests: BTreeMap<usize, usize>,
}

impl Chains {
    pub fn new(ops: &[Operation], children: &[Vec<usize>]) -> Self {
        let mut chains = Self::default();
        let mut outer = Vec::with_capacity(ops.len());
        for (i, op) in ops.iter().enumerate() {
            let root = op
                .parent
                .filter(|&p| match ops[p].syntax.as_str() {
                    "member_expression" => op.role == Role::Receiver,
                    "call_expression" => op.role == Role::Callee,
                    "non_null_expression" => op.role == Role::Value,
                    "subscript_expression" => children[p].first() == Some(&i),
                    _ => false,
                })
                .map_or(i, |p| outer[p]);
            outer.push(root);
            if matches!(op.kind, Kind::Member | Kind::Call)
                && children[i].iter().any(|&j| {
                    ops[j].kind == Kind::Trivia
                        && matches!(ops[j].syntax.as_str(), "optional_chain" | "?.")
                })
            {
                chains.roots.insert(root);
                chains.tests.insert(i, root);
            }
        }
        chains
    }

    pub fn optional_calls(
        &self,
        ops: &[Operation],
        sites: &[Option<(usize, InstrRef)>],
    ) -> BTreeSet<usize> {
        self.linked_calls(ops)
            .into_iter()
            .filter(|&site| sites[site].is_some())
            .collect()
    }

    /// Original call indices with an optional link on the call itself or
    /// along its callee, whether or not a site was kept.
    pub fn linked_calls(&self, ops: &[Operation]) -> BTreeSet<usize> {
        let mut calls = BTreeSet::new();
        if self.tests.is_empty() {
            return calls;
        }
        // Reverse preorder carries each link outwards once. Parentheses stop
        // control-flow bypass but preserve the optional origin of a callee.
        let mut linked = vec![false; ops.len()];
        for &i in self.tests.keys() {
            linked[i] = true;
        }
        for (i, op) in ops.iter().enumerate().rev() {
            if !linked[i] {
                continue;
            }
            if let Some(site) = op.call {
                calls.insert(site);
            }
            if let Some(p) = op.parent
                && matches!(
                    (ops[p].kind, op.role),
                    (Kind::Member, Role::Receiver)
                        | (Kind::Call, Role::Callee)
                        | (Kind::Transparent, Role::Value)
                )
            {
                linked[p] = true;
            }
        }
        calls
    }

    pub fn ends_inside(&self, c: usize, t: &Tree<'_>) -> bool {
        self.roots
            .range(c..)
            .next()
            .is_some_and(|&r| t.ops[r].span.start < t.ops[c].span.end)
    }
}

pub(super) struct Exit {
    pub bypass: BlockId,
    pub ready: BTreeSet<LocalId>,
}

impl State<'_> {
    pub(super) fn nullish(
        &mut self,
        t: &Tree<'_>,
        i: usize,
        src: Operand,
    ) -> Result<Operand, UnknownCause> {
        let dst = self.builder.temp();
        self.emit(t, i, Instr::IsNullish { dst, src })?;
        Ok(Operand::Local(dst))
    }

    // A statically resolved import has a callee identity but no local slot.
    // Keep its value opaque. Never substitute that value for the call target.
    pub(super) fn opaque_binding(
        &mut self,
        t: &Tree<'_>,
        i: usize,
    ) -> Result<Operand, UnknownCause> {
        let dst = self.builder.temp();
        self.emit(
            t,
            i,
            Instr::Unsupported {
                dst: Some(dst),
                reason: veryn_core::ir::UnsupportedReason::Expression,
                operands: vec![],
            },
        )?;
        Ok(Operand::Local(dst))
    }

    pub(super) fn tested_value(&mut self, t: &Tree<'_>, i: usize) -> Result<Operand, UnknownCause> {
        if t.ops[i].kind == Kind::Member {
            return self
                .values
                .get(&t.one(i, Role::Receiver)?)
                .cloned()
                .ok_or(UNSUPPORTED);
        }
        let c = t.one(i, Role::Callee)?;
        if let Some(value) = self.values.get(&c) {
            return Ok(value.clone());
        }
        if matches!(t.proof.targets.get(&i), Some(Callee::Import { .. })) {
            return self.opaque_binding(t, c);
        }
        // A method callee normally retains only its receiver and name.
        // Snapshot its property before evaluating any arguments.
        if t.ops[c].kind == Kind::Member && !t.proof.skip.contains(&c) {
            let obj = self
                .values
                .get(&t.one(c, Role::Receiver)?)
                .cloned()
                .ok_or(UNSUPPORTED)?;
            let field = Field::new(t.text(t.one(c, Role::Property)?));
            let dst = self.builder.temp();
            self.emit(t, c, Instr::FieldRead { dst, obj, field })?;
            return Ok(Operand::Local(dst));
        }
        Err(UNSUPPORTED)
    }
}
