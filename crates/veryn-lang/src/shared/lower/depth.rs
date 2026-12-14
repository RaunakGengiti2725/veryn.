use super::{Operation, UnknownCause};

/// Spec 7.13: count parent edges over shared operations, not Oxc nodes.
/// The function or module root has depth zero.
pub const DEPTH_CAP_EDGES: usize = 64;

pub(super) fn edges(ops: &[Operation], mut i: usize) -> usize {
    let mut count = 0;
    while let Some(parent) = ops[i].parent {
        if ops[parent].owner != ops[i].owner {
            break;
        }
        count += 1;
        if count > DEPTH_CAP_EDGES {
            break;
        }
        i = parent;
    }
    count
}

pub(super) fn check(
    ops: &[Operation],
    group: &[usize],
    owner: Option<usize>,
) -> Result<(), UnknownCause> {
    // A group may also contain boundary expressions owned by a nested function.
    for &i in group {
        if ops[i].owner == owner && edges(ops, i) > DEPTH_CAP_EDGES {
            return Err(UnknownCause::DepthCap);
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn depth_resets_at_synthetic_owner() {
    use super::{Kind, Location, Role};

    let ops: Vec<_> = (0usize..=66)
        .map(|i| Operation {
            kind: if i < 2 { Kind::Function } else { Kind::Block },
            syntax: "synthetic".into(),
            span: i..67,
            location: Location {
                offset: i,
                line: 1,
                column: i + 1,
            },
            parent: i.checked_sub(1),
            role: Role::Body,
            owner: Some(usize::from(i > 0)),
            call: None,
        })
        .collect();
    let group: Vec<_> = (1..=66).collect();
    assert_eq!(check(&ops, &group[..65], Some(1)), Ok(()));
    assert_eq!(check(&ops, &group, Some(1)), Err(UnknownCause::DepthCap));
}
