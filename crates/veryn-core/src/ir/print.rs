//! The deterministic IR text form (IMPLEMENTATION_PLAN.md §10 A5), used by IR goldens and
//! the A7/A13 lowering snapshots.
//!
//! Locals print as variables, not values: value labels (`ws#0`) come from value numbering,
//! which reuses this printer through [`Naming`].
//! - A temporary prints as `%t<k>`, where `k` is its definition's position in block, then
//!   instruction order.
//! - A source local prints as its name. When several locals share a name, each prints as
//!   `name$<k>`, ranked by parameter position, then first definition in block and
//!   instruction order, then (never-defined locals only) declaration order.
//! - Strings print quoted with `"`, `\`, and control characters escaped. Numbers print as
//!   their source text.

use std::collections::BTreeMap;
use std::fmt::{self, Display, Formatter, Write as _};

use crate::id::SiteKind;

use super::{
    AllocKind, BlockId, Callee, ConstValue, Field, FunctionCoverage, FunctionIr, ImportedName,
    Instr, InstrRef, LocalId, LocalName, ModuleIr, OpaqueReason, Operand, Point, Terminator,
    UnsupportedReason, index_u32,
};

/// How the printer names locals, operands, and blocks. The IR text names variables; value
/// numbering names values at each point.
pub trait Naming {
    /// The local an instruction defines.
    fn dst(&self, f: &mut Formatter<'_>, at: InstrRef, local: LocalId) -> fmt::Result;
    /// An operand read at a point. Constants and `this` have fixed text by default.
    fn local(&self, f: &mut Formatter<'_>, at: Point, local: LocalId) -> fmt::Result;
    /// A block reference.
    fn block(&self, f: &mut Formatter<'_>, block: BlockId) -> fmt::Result;
}

/// One instruction's text under a [`Naming`].
pub struct InstrText<'a> {
    /// Where the instruction is.
    pub at: InstrRef,
    /// The instruction.
    pub instr: &'a Instr,
    /// How to name things.
    pub naming: &'a dyn Naming,
}

/// One terminator's text under a [`Naming`].
pub struct TerminatorText<'a> {
    /// The block it ends.
    pub block: BlockId,
    /// The terminator.
    pub term: &'a Terminator,
    /// How to name things.
    pub naming: &'a dyn Naming,
}

impl FunctionIr {
    /// The function's IR text (see the module docs). Equal functions print equal text.
    pub fn to_text(&self) -> String {
        self.to_string()
    }
}

impl ModuleIr {
    /// The module's IR text: imports, functions that were not lowered, then each function.
    pub fn to_text(&self) -> String {
        self.to_string()
    }
}

impl Display for ModuleIr {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        writeln!(f, "module {}", Quoted(self.path.as_str()))?;
        for import in &self.imports {
            write!(
                f,
                "import {} = import({})",
                import.local,
                Quoted(&import.specifier)
            )?;
            match &import.imported {
                ImportedName::Named(name) => writeln!(f, ".{}", FieldText(name))?,
                ImportedName::Default => writeln!(f, " default")?,
                ImportedName::Namespace => writeln!(f, " *")?,
            }
        }
        for (key, cause) in &self.coverage.not_lowered {
            writeln!(
                f,
                "not-lowered {}::{} [d={}] {}",
                key.repo_path(),
                key.qualified_symbol(),
                key.disambiguator(),
                cause.as_str()
            )?;
        }
        for function in &self.functions {
            writeln!(f)?;
            Display::fmt(function, f)?;
        }
        Ok(())
    }
}

impl Display for FunctionIr {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let names = Names::new(self);
        write!(
            f,
            "fn {}::{} [d={}] (",
            self.key.repo_path(),
            self.key.qualified_symbol(),
            self.key.disambiguator()
        )?;
        for (index, param) in self.params.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            f.write_str(names.get(*param))?;
        }
        writeln!(f, ") {}", coverage_text(self.coverage()))?;
        for (i, body) in self.finalizers.iter().enumerate() {
            write!(f, "finally f{i} entry bb{} body [", body.entry.index())?;
            for (n, id) in body.body.iter().enumerate() {
                if n > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "bb{}", id.index())?;
            }
            writeln!(f, "]")?;
        }
        for (index, block) in self.blocks.iter().enumerate() {
            let block_id = BlockId(index_u32(index));
            writeln!(f, "bb{index}:")?;
            for (position, instr) in block.instrs.iter().enumerate() {
                let text = InstrText {
                    at: InstrRef {
                        block: block_id,
                        index: index_u32(position),
                    },
                    instr,
                    naming: &names,
                };
                writeln!(f, "  {text}")?;
            }
            let text = TerminatorText {
                block: block_id,
                term: &block.term,
                naming: &names,
            };
            writeln!(f, "  {text}")?;
        }
        Ok(())
    }
}

/// The printed form of a coverage.
pub fn coverage_text(coverage: FunctionCoverage) -> &'static str {
    match coverage {
        FunctionCoverage::Complete => "complete",
        FunctionCoverage::Partial => "partial",
    }
}

/// Display names of one function's locals (the IR text's [`Naming`]).
pub struct Names {
    names: Vec<String>,
}

impl Names {
    /// Names every local of a function (see the module docs).
    pub fn new(function: &FunctionIr) -> Self {
        // Order every local by first appearance: parameters, then definitions in block and
        // instruction order, then declaration order for locals never defined.
        let mut order: Vec<LocalId> = Vec::with_capacity(function.locals.len());
        let mut placed = vec![false; function.locals.len()];
        let mut place = |local: LocalId, order: &mut Vec<LocalId>| {
            if let Some(slot) = placed.get_mut(local.index())
                && !*slot
            {
                *slot = true;
                order.push(local);
            }
        };
        for param in &function.params {
            place(*param, &mut order);
        }
        for block in &function.blocks {
            for instr in &block.instrs {
                if let Some(dst) = instr.dst() {
                    place(dst, &mut order);
                }
            }
        }
        for index in 0..function.locals.len() {
            place(LocalId(index_u32(index)), &mut order);
        }

        let mut shared: BTreeMap<&str, usize> = BTreeMap::new();
        for name in &function.locals {
            if let LocalName::Source(text) = name {
                *shared.entry(text.as_str()).or_default() += 1;
            }
        }
        let mut names = vec![String::new(); function.locals.len()];
        let mut temps = 0_usize;
        let mut ranks: BTreeMap<&str, usize> = BTreeMap::new();
        for local in order {
            let name = match &function.locals[local.index()] {
                LocalName::Temp => {
                    temps += 1;
                    format!("%t{}", temps - 1)
                }
                LocalName::Source(text) if shared.get(text.as_str()) == Some(&1) => text.clone(),
                LocalName::Source(text) => {
                    let rank = ranks.entry(text.as_str()).or_default();
                    *rank += 1;
                    format!("{text}${}", *rank - 1)
                }
            };
            names[local.index()] = name;
        }
        Self { names }
    }

    /// One local's name.
    pub fn get(&self, local: LocalId) -> &str {
        self.names.get(local.index()).map_or("?", String::as_str)
    }
}

impl Naming for Names {
    fn dst(&self, f: &mut Formatter<'_>, _at: InstrRef, local: LocalId) -> fmt::Result {
        f.write_str(self.get(local))
    }

    fn local(&self, f: &mut Formatter<'_>, _at: Point, local: LocalId) -> fmt::Result {
        f.write_str(self.get(local))
    }

    fn block(&self, f: &mut Formatter<'_>, block: BlockId) -> fmt::Result {
        write!(f, "bb{}", block.0)
    }
}

fn operand(
    naming: &dyn Naming,
    f: &mut Formatter<'_>,
    at: Point,
    operand: &Operand,
) -> fmt::Result {
    match operand {
        Operand::Local(local) => naming.local(f, at, *local),
        Operand::Const(value) => write!(f, "{}", ConstText(value)),
        Operand::This => f.write_str("this"),
    }
}

fn list<'o>(
    naming: &dyn Naming,
    f: &mut Formatter<'_>,
    at: Point,
    operands: impl IntoIterator<Item = &'o Operand>,
) -> fmt::Result {
    for (index, item) in operands.into_iter().enumerate() {
        if index > 0 {
            f.write_str(", ")?;
        }
        operand(naming, f, at, item)?;
    }
    Ok(())
}

impl Display for InstrText<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self { at, instr, naming } = *self;
        let point = Point::Instr(at);
        if let Some(dst) = instr.dst() {
            naming.dst(f, at, dst)?;
            f.write_str(" = ")?;
        }
        match instr {
            Instr::Assign { src, .. } => operand(naming, f, point, src),
            Instr::Call {
                callee, args, site, ..
            } => {
                f.write_str("call ")?;
                write_callee(naming, f, point, callee)?;
                f.write_char('(')?;
                list(naming, f, point, args)?;
                write!(
                    f,
                    ") @{}/{}#{}",
                    site_kind(site.kind()),
                    Quoted(site.callee_hint()),
                    site.ordinal()
                )
            }
            Instr::IsNullish { src, .. } => {
                f.write_str("is_nullish ")?;
                operand(naming, f, point, src)
            }
            Instr::Await { src, .. } => {
                f.write_str("await ")?;
                operand(naming, f, point, src)
            }
            Instr::FieldRead { obj, field, .. } => {
                f.write_str("proj ")?;
                operand(naming, f, point, obj)?;
                write!(f, ".{}", FieldText(field.as_str()))
            }
            Instr::FieldWrite { obj, field, val } => {
                f.write_str("store ")?;
                operand(naming, f, point, obj)?;
                write!(f, ".{} = ", FieldText(field.as_str()))?;
                operand(naming, f, point, val)
            }
            Instr::Alloc { kind, .. } => match kind {
                AllocKind::Object => f.write_str("alloc object"),
                AllocKind::Array(elements) => {
                    f.write_str("alloc array [")?;
                    list(naming, f, point, elements)?;
                    f.write_char(']')
                }
                AllocKind::Closure { func, captures } => {
                    write!(
                        f,
                        "alloc closure {}::{} [d={}] captures (",
                        func.repo_path(),
                        func.qualified_symbol(),
                        func.disambiguator()
                    )?;
                    for (index, local) in captures.iter().enumerate() {
                        if index > 0 {
                            f.write_str(", ")?;
                        }
                        naming.local(f, point, *local)?;
                    }
                    f.write_char(')')
                }
            },
            Instr::Unsupported {
                reason, operands, ..
            } => {
                write!(f, "unsupported {}(", reason_text(*reason))?;
                list(naming, f, point, operands)?;
                f.write_char(')')
            }
        }
    }
}

fn write_callee(
    naming: &dyn Naming,
    f: &mut Formatter<'_>,
    at: Point,
    callee: &Callee,
) -> fmt::Result {
    match callee {
        Callee::Import {
            specifier,
            imported_name,
            member_path,
        } => {
            write!(
                f,
                "import({}).{}",
                Quoted(specifier),
                FieldText(imported_name)
            )?;
            member_path
                .iter()
                .try_for_each(|member: &Field| write!(f, ".{}", FieldText(member.as_str())))
        }
        Callee::Local(key) => write!(
            f,
            "local({}::{} [d={}])",
            key.repo_path(),
            key.qualified_symbol(),
            key.disambiguator()
        ),
        Callee::Opaque {
            reason,
            name,
            receiver,
        } => {
            let reason = match reason {
                OpaqueReason::UnresolvedGlobal => "global",
                OpaqueReason::MethodOnValue => "method",
            };
            write!(f, "opaque.{reason}(")?;
            if let Some(receiver) = receiver {
                operand(naming, f, at, receiver)?;
            }
            write!(f, ").{}", FieldText(name))
        }
        Callee::Dynamic(target) => {
            f.write_str("dynamic(")?;
            operand(naming, f, at, target)?;
            f.write_char(')')
        }
    }
}

impl Display for TerminatorText<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self {
            block,
            term,
            naming,
        } = *self;
        let point = Point::Terminator(block);
        match term {
            Terminator::EnterFinally {
                finalizer,
                kind,
                resume,
                ..
            } => write!(
                f,
                "enter finally f{} {kind} resume bb{}",
                finalizer.index(),
                resume.index()
            ),
            Terminator::ExitFinally { finalizer, .. } => {
                write!(f, "exit finally f{}", finalizer.index())
            }
            Terminator::Goto(target) => {
                f.write_str("goto ")?;
                naming.block(f, *target)
            }
            Terminator::Branch { cond, then_, else_ } => {
                f.write_str("branch ")?;
                operand(naming, f, point, cond)?;
                f.write_str(" -> ")?;
                naming.block(f, *then_)?;
                f.write_str(", ")?;
                naming.block(f, *else_)
            }
            Terminator::Region {
                marks,
                normal,
                unwind,
            } => {
                write!(f, "region {marks:?} normal ")?;
                naming.block(f, *normal)?;
                f.write_str(", unwind ")?;
                naming.block(f, *unwind)
            }
            Terminator::Completion { normal, unwind } => {
                f.write_str("completion normal ")?;
                naming.block(f, *normal)?;
                f.write_str(", unwind ")?;
                naming.block(f, *unwind)
            }
            Terminator::Return(None) => f.write_str("return"),
            Terminator::Return(Some(value)) => {
                f.write_str("return ")?;
                operand(naming, f, point, value)
            }
            Terminator::Throw(value) => {
                f.write_str("throw ")?;
                operand(naming, f, point, value)
            }
            Terminator::Unknown(reason) => write!(f, "unknown {}", reason_text(*reason)),
        }
    }
}

/// The printed name of an unsupported reason: the variant name, except that a captured
/// read prints as the `Expression` it refines, so no rendered text changes.
pub fn reason_text(reason: UnsupportedReason) -> &'static str {
    match reason {
        UnsupportedReason::ComputedCallee => "ComputedCallee",
        UnsupportedReason::ComputedRead => "ComputedRead",
        UnsupportedReason::ComputedWrite => "ComputedWrite",
        UnsupportedReason::SpreadArgument => "SpreadArgument",
        UnsupportedReason::NamedArgument => "NamedArgument",
        UnsupportedReason::Destructuring => "Destructuring",
        UnsupportedReason::ExceptionHandling => "ExceptionHandling",
        UnsupportedReason::ScopedResource => "ScopedResource",
        UnsupportedReason::Generator => "Generator",
        UnsupportedReason::DynamicCode => "DynamicCode",
        UnsupportedReason::ControlFlow => "ControlFlow",
        UnsupportedReason::Expression | UnsupportedReason::CapturedRead => "Expression",
        UnsupportedReason::Iteration => "Iteration",
        UnsupportedReason::Operator => "Operator",
    }
}

/// The printed name of a site's role.
fn site_kind(kind: SiteKind) -> &'static str {
    match kind {
        SiteKind::Guard => "guard",
        SiteKind::Sink => "sink",
        SiteKind::Loader => "loader",
        SiteKind::Call => "call",
    }
}

/// A constant's text form.
pub struct ConstText<'a>(pub &'a ConstValue);

impl Display for ConstText<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.0 {
            ConstValue::Str(text) => write!(f, "{}", Quoted(text)),
            ConstValue::Num(text) => f.write_str(text),
            ConstValue::Bool(true) => f.write_str("true"),
            ConstValue::Bool(false) => f.write_str("false"),
            ConstValue::Null => f.write_str("null"),
            ConstValue::Undefined => f.write_str("undefined"),
        }
    }
}

/// A field or member name: bare when it is a plain identifier (`[A-Za-z_$][A-Za-z0-9_$]*`),
/// otherwise quoted in brackets.
pub struct FieldText<'a>(pub &'a str);

impl Display for FieldText<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut chars = self.0.chars();
        let plain = chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '$')
            && chars.all(|rest| rest.is_ascii_alphanumeric() || rest == '_' || rest == '$');
        if plain {
            f.write_str(self.0)
        } else {
            write!(f, "[{}]", Quoted(self.0))
        }
    }
}

/// A double-quoted string with `"`, `\`, and control characters escaped.
pub struct Quoted<'a>(pub &'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        for ch in self.0.chars() {
            match ch {
                '"' => f.write_str("\\\"")?,
                '\\' => f.write_str("\\\\")?,
                '\n' => f.write_str("\\n")?,
                '\r' => f.write_str("\\r")?,
                '\t' => f.write_str("\\t")?,
                ch if ch.is_control() => write!(f, "\\u{{{:x}}}", u32::from(ch))?,
                ch => f.write_char(ch)?,
            }
        }
        f.write_char('"')
    }
}
