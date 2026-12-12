use super::*;
use veryn_core::ir::FunctionCoverage::{Complete, Partial};

#[test]
fn real_source_matches_hand_built_ir() {
    let source =
        include_bytes!("../../../../../fixtures/ts/cp01_workspace_family/src/workspace.ts");
    let expected = include_bytes!("../../../../veryn-verify/tests/ir/cp01.ir.txt");
    let path = RepoPath::new("src/workspace.ts").unwrap();
    let output = file(&path, source, |call| {
        let Some(Callee::Import {
            specifier,
            imported_name,
            member_path,
        }) = &call.resolved
        else {
            return SiteKind::Call;
        };
        match (
            specifier.as_str(),
            imported_name.as_str(),
            member_path.as_slice(),
        ) {
            ("./auth", "requireServiceWrite" | "requireWorkspaceAdmin", []) => SiteKind::Guard,
            ("./db", "saveWorkspace", []) => SiteKind::Sink,
            _ => SiteKind::Call,
        }
    })
    .unwrap();
    assert_eq!(output.module.to_text().as_bytes(), expected);
    assert_eq!(output.module.imports().len(), 4);
    let functions = output.module.functions();
    assert_eq!(functions.len(), 3);
    assert_eq!(
        functions
            .iter()
            .map(|f| (f.key().qualified_symbol(), f.coverage()))
            .collect::<Vec<_>>(),
        [
            ("renameDynamic", Partial),
            ("renameJoin", Complete),
            ("renameWrongResource", Complete)
        ]
    );
    assert_eq!(functions[0].unsupported().len(), 1);
    assert_eq!(functions[0].unsupported()[0].reason, Reason::ComputedCallee);
    let mut calls = Vec::new();
    for f in functions {
        let map = &output.locations[f.key()];
        for block in f.block_ids() {
            for (i, instr) in f.block(block).unwrap().instrs().iter().enumerate() {
                if let Instr::Call { site, .. } = instr {
                    let loc = map.points[&Point::Instr(InstrRef {
                        block,
                        index: i as u32,
                    })];
                    assert_eq!(loc, map.sites[site]);
                    calls.push((loc.line, loc.column, site.callee_hint(), site.ordinal()));
                }
            }
        }
    }
    calls.sort();
    assert_eq!(
        calls,
        [
            (6, 20, "loadWorkspace", 0),
            (8, 11, "requireServiceWrite", 0),
            (10, 11, "requireWorkspaceAdmin", 0),
            (12, 9, "saveWorkspace", 0),
            (17, 20, "loadWorkspace", 0),
            (18, 23, "loadWorkspace", 1),
            (19, 9, "requireWorkspaceAdmin", 0),
            (20, 9, "saveWorkspace", 0),
            (25, 20, "loadWorkspace", 0),
            (26, 9, "<dynamic>", 0),
            (27, 9, "saveWorkspace", 0)
        ]
    );
}
