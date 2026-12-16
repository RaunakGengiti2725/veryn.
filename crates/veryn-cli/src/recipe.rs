//! Fix recipe text shared by the agent brief and the PR comment.

pub(crate) enum Advice<'a> {
    AddCheck(&'a str),
    Absent,
    Unknown,
    Other,
}

pub(crate) fn advice<'a>(head: Option<(&str, &'a str)>) -> Advice<'a> {
    match head {
        None => Advice::Absent,
        Some((state, at)) => match state {
            "StaticCandidate" | "ReproducedViolation" | "ReproducedRegression" => {
                Advice::AddCheck(at)
            }
            "Unknown" => Advice::Unknown,
            _ => Advice::Other,
        },
    }
}

pub(crate) struct Requirement<'a> {
    pub(crate) pred: &'a str,
    pub(crate) principal: Option<&'a str>,
    pub(crate) action: &'a str,
    pub(crate) resource: Option<&'a str>,
}

pub(crate) fn markdown(
    advice: &Advice<'_>,
    req: &Requirement<'_>,
    span: fn(&str) -> String,
) -> String {
    match advice {
        Advice::Absent => "none; the head records no obligation for this requirement".into(),
        Advice::Unknown | Advice::Other => without_requirement(advice).into(),
        Advice::AddCheck(at) => {
            let principal = req
                .principal
                .map(|p| format!(" by {}", span(p)))
                .unwrap_or_default();
            let resource = req.resource.map_or_else(|| "(no resource)".into(), span);
            format!(
                "add a check of {} for {}{principal} on {resource} on every path to {}, then rerun veryn diff",
                span(req.pred),
                span(req.action),
                span(at)
            )
        }
    }
}

/// The recipe for an entry without a requirement. Both readers accept such an
/// entry only with Unknown states, so there is never a check to add.
pub(crate) fn without_requirement(advice: &Advice<'_>) -> &'static str {
    match advice {
        Advice::Absent => "none; the head records no obligation at this site",
        Advice::Unknown => "none; resolve the Unknown causes first, then rerun veryn diff",
        Advice::Other | Advice::AddCheck(_) => "none for this head state",
    }
}
