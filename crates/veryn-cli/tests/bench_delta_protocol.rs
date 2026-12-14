const PROTOCOL: &str = include_str!("../../../benchmarks/authz-delta/PROTOCOL.md");

#[test]
fn protocol_lists_classes() {
    let lines: Vec<_> = PROTOCOL
        .lines()
        .filter(|line| line.starts_with("Regress:") || line.starts_with("Preserve:"))
        .collect();
    assert_eq!(
        lines,
        [
            concat!(
                "Regress: `drop_guard`, `guard_after_sink`, `sink_in_catch`, `swallowed_guard`, ",
                "`dropped_await`, `wrong_resource`, `wrong_principal`, `weaker_guard`, ",
                "`branch_bypass`, `loop_only_guard`, `reassign_after_guard`, `early_exit_skip`."
            ),
            concat!(
                "Preserve: `rename_identifiers`, `comment_whitespace`, `reorder_independent`, ",
                "`alias_resource`, `extract_helper`, `duplicate_guard`, `restructure_branches`, ",
                "`add_unrelated_code`, `move_function`, `string_change`."
            ),
        ]
    );
}

#[test]
fn protocol_has_sections_in_order() {
    let headings: Vec<_> = PROTOCOL
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect();
    assert_eq!(
        headings,
        [
            "Pairs",
            "Classes",
            "Size and split",
            "Layout",
            "How a pair is run",
            "Outcomes (veryn)",
            "Metrics (VerynBench D1)",
            "Other tools",
            "Threats to validity",
            "Freeze record",
        ]
    );
}

#[test]
fn protocol_targets_unchanged() {
    for target in [
        "Target 0.",
        "Target at least 90 percent.",
        "Target at most 2 percent.",
        "No pair is excluded from scoring for any reason.",
    ] {
        assert_eq!(PROTOCOL.matches(target).count(), 1, "{target}");
    }
}
