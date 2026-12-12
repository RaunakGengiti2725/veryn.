//! The value-numbered text form of a function: the IR text with every operand replaced by
//! its value label, blocks named and ordered by RPO position (`b0`, `b1`, …), phis listed at
//! block entry, and effects appended. Depends only on the CFG's shape and contents, never on
//! block ids or builder call order. Display-only (I3).

use std::collections::BTreeSet;
use std::fmt::{self, Formatter, Write as _};

use veryn_core::ir::{
    BlockId, FunctionIr, Instr, InstrRef, InstrText, LocalId, Naming, Point, TerminatorText,
    coverage_text,
};

use super::{ValueId, ValueNumbering};

struct Labels<'a> {
    vn: &'a ValueNumbering,
}

impl Naming for Labels<'_> {
    fn dst(&self, f: &mut Formatter<'_>, at: InstrRef, _local: LocalId) -> fmt::Result {
        f.write_str(self.vn.def_label(at).unwrap_or("?"))
    }

    fn local(&self, f: &mut Formatter<'_>, at: Point, local: LocalId) -> fmt::Result {
        match self.vn.read(at, local) {
            Some(value) => f.write_str(self.vn.label(value)),
            None => f.write_str("?"),
        }
    }

    fn block(&self, f: &mut Formatter<'_>, block: BlockId) -> fmt::Result {
        match self.vn.cfg.position(block) {
            Some(position) => write!(f, "b{position}"),
            None => f.write_str("b?"),
        }
    }
}

impl ValueNumbering {
    /// The value-numbered text of `function`, which must be the function numbered.
    pub fn render(&self, function: &FunctionIr) -> String {
        let mut out = String::new();
        // Writing to a String never fails.
        let _ = self.write(&mut out, function);
        out
    }

    fn sorted_labels(&self, values: &BTreeSet<ValueId>) -> String {
        let labels: BTreeSet<&str> = values.iter().map(|value| self.label(*value)).collect();
        labels.into_iter().collect::<Vec<_>>().join(", ")
    }

    fn write(&self, out: &mut String, function: &FunctionIr) -> fmt::Result {
        let naming = Labels { vn: self };
        let key = function.key();
        write!(
            out,
            "vn {}::{} [d={}] (",
            key.repo_path(),
            key.qualified_symbol(),
            key.disambiguator()
        )?;
        for index in 0..function.params().len() {
            if index > 0 {
                out.push_str(", ");
            }
            let value = u32::try_from(index)
                .ok()
                .and_then(|index| self.param(index));
            out.push_str(value.map_or("?", |value| self.label(value)));
        }
        writeln!(out, ") {}", coverage_text(self.coverage))?;
        let unreachable = self.cfg.unreachable();
        if unreachable > 0 {
            writeln!(out, "unreachable {unreachable}")?;
        }
        for (position, block) in self.cfg.rpo().iter().enumerate() {
            writeln!(out, "b{position}:")?;
            if let Some(values) = self.block(*block) {
                for phi in &values.phis {
                    write!(out, "  {} = phi(", self.label(phi.value))?;
                    for (index, input) in phi.inputs.iter().enumerate() {
                        if index > 0 {
                            out.push_str(", ");
                        }
                        match (
                            input.from.and_then(|from| self.cfg.position(from)),
                            input.failure,
                        ) {
                            (Some(from), Some(index)) => write!(out, "b{from}@{index}: ")?,
                            (Some(from), None) => write!(out, "b{from}: ")?,
                            (None, _) => out.push_str("entry: "),
                        }
                        out.push_str(self.label(input.value));
                    }
                    out.push_str(")\n");
                }
            }
            let body = &function.blocks()[block.index()];
            for (index, instr) in body.instrs().iter().enumerate() {
                let at = InstrRef {
                    block: *block,
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                };
                write!(
                    out,
                    "  {}",
                    InstrText {
                        at,
                        instr,
                        naming: &naming,
                    }
                )?;
                if let Some(effects) = self.instr(at) {
                    if let (Some(value), Some(def)) = (effects.def, self.def_label(at))
                        && !matches!(instr, Instr::Assign { .. })
                        && self.label(value) != def
                    {
                        write!(out, " => {}", self.label(value))?;
                    }
                    if effects.opaque_call {
                        out.push_str(" ; opaque");
                    }
                    if effects.suspends {
                        out.push_str(" ; suspends");
                    }
                    if !effects.escaped.is_empty() {
                        write!(out, " ; escapes [{}]", self.sorted_labels(&effects.escaped))?;
                    }
                    if !effects.clobbered.is_empty() {
                        write!(
                            out,
                            " ; clobbers [{}]",
                            self.sorted_labels(&effects.clobbered)
                        )?;
                    }
                }
                out.push('\n');
            }
            writeln!(
                out,
                "  {}",
                TerminatorText {
                    block: *block,
                    term: body.terminator(),
                    naming: &naming,
                }
            )?;
        }
        Ok(())
    }
}
