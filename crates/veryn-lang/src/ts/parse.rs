use super::{TypeScript, keys};
use crate::{
    frontend::{Outcome, UastFrontend},
    prescan,
};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

pub(super) fn index(path: &RepoPath, bytes: &[u8]) -> Outcome {
    if !TypeScript.handles(path) {
        return Err(UnknownCause::SkippedFile);
    }
    let ty = SourceType::from_path(path.as_str()).map_err(|_| UnknownCause::SkippedFile)?;
    checked(bytes, |source, offset| {
        let arena = Allocator::default();
        let parsed = Parser::new(&arena, source, ty).parse();
        if parsed.fatal_error || !parsed.diagnostics.is_empty() {
            return Err(UnknownCause::ParseError);
        }
        let built = SemanticBuilder::new()
            .with_build_nodes(true)
            .with_check_syntax_error(true)
            .build(&parsed.program);
        if !built.diagnostics.is_empty() {
            return Err(UnknownCause::ParseError);
        }
        keys::collect(path, offset, &built.semantic, &parsed.module_record)
    })
}

fn checked(bytes: &[u8], parse: impl FnOnce(&str, u32) -> Outcome) -> Outcome {
    let text = prescan::check(bytes)?;
    match text.strip_prefix('\u{feff}') {
        Some(source) => parse(source, 3),
        None => parse(text, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prescan_rejects_100k_before_parser() {
        assert_eq!(
            checked(&vec![b'('; 100_000], |_, _| panic!("parser entered")),
            Err(UnknownCause::DepthCap)
        );
    }
    #[test]
    fn prescan_accepts_intermediate_depth_on_worker() {
        for depth in [64, 65, 128, 256, 511, 768, 1024] {
            let source = format!("{}0{}", "(".repeat(depth), ")".repeat(depth));
            super::super::test_index(&source);
        }
    }
}
