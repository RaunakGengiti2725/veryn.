use super::{
    EdgeClass, Graph, Node,
    layout::{Card, HEIGHT, PITCH, WIDTH, shorten},
};
use crate::view3d::{UnknownSink, unknown_sink};
use std::{collections::BTreeMap, fmt::Write};

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{fffe}'
            | '\u{ffff}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => out.push(' '),
            c if c.is_control() => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

impl EdgeClass {
    fn style(self) -> (&'static str, &'static str) {
        match self {
            Self::Established => ("#00765f", "none"),
            Self::Bounded => ("#126383", "12 3"),
            Self::Observed => ("#ad3d35", "8 3 2 3"),
            Self::Possible => ("#a05c0c", "6 4"),
            Self::Convention => ("#715092", "1 4"),
            Self::Conflict => ("#b62356", "10 3 4 3"),
            Self::Unknown => ("#52667c", "3 3"),
            Self::Unresolved => ("#677278", "2 6"),
        }
    }
}

pub(super) fn draw(graph: &Graph, cards: &BTreeMap<&Node, Card>, summary: Option<&str>) -> String {
    use EdgeClass::*;
    let h = cards.values().map(|c| c.y).max().unwrap_or(162) + HEIGHT + 36;
    let width = PITCH * 3;
    let count = cards.len() - usize::from(cards.contains_key(&Node::NoData));
    let obligations = graph.edges.len();
    let mut description = format!(
        "From left to right, the columns show entrypoints, guards or assumptions, and sinks. \
         This drawing shows {count} card{} and {obligations} obligation{}.",
        if count == 1 { "" } else { "s" },
        if obligations == 1 { "" } else { "s" },
    );
    if graph.edges.is_empty() {
        write!(description, " There is {}.", super::NO_DATA).unwrap();
    }
    if let Some(summary) = summary {
        description.push(' ');
        description.push_str(summary);
    }
    let description = escape(&description);
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{h}" viewBox="0 0 {width} {h}" font-family="monospace" font-size="12" fill="#183249"><title>WhyFlow</title><desc>{description}</desc><rect width="100%" height="100%" fill="#f3f7fa"/><text x="56" y="57" font-size="26" font-weight="bold">WhyFlow</text>"##
    );
    if let Some(summary) = summary {
        let mut lines = summary.splitn(2, " | Shared files: ");
        write!(
            out,
            r#"<text class="coverage" x="56" y="98">{}</text>"#,
            escape(lines.next().unwrap())
        )
        .unwrap();
        if let Some(shared) = lines.next() {
            write!(
                out,
                r#"<text class="coverage" x="56" y="112">Shared files: {}</text>"#,
                escape(shared)
            )
            .unwrap();
        }
    }
    for (i, class) in [
        Established,
        Bounded,
        Observed,
        Possible,
        Convention,
        Conflict,
        Unknown,
        Unresolved,
    ]
    .into_iter()
    .enumerate()
    {
        let (color, dash) = class.style();
        let (x, y) = (274 + i % 4 * 252, 34 + i / 4 * 28);
        let note = if class == Convention {
            " (advisory)"
        } else {
            ""
        };
        write!(out,r#"<g class="legend" transform="translate({x} {y})"><path d="M0 0h42" stroke="{color}" stroke-width="3" stroke-dasharray="{dash}"/><text x="52" y="4">{class:?}{note}</text></g>"#).unwrap();
    }
    for (i, name) in ["ENTRYPOINT", "GUARD / ASSUMPTION", "SINK"]
        .iter()
        .enumerate()
    {
        let x = i * PITCH + 57;
        write!(out,r##"<text x="{x}" y="126" letter-spacing="2" font-weight="bold">{name}</text><path d="M{x} 140h{WIDTH}" stroke="#bfced8"/>"##).unwrap();
    }
    for edge in graph.edges.values() {
        let id = escape(&edge.id);
        write!(
            out,
            r#"<g data-obligation="{id}" fill="none" stroke-width="2.5"><title>{id}: {}</title>"#,
            escape(&edge.label)
        )
        .unwrap();
        for (class, offset) in
            std::iter::once((edge.class, 0)).chain(edge.advisory.then_some((Convention, 7)))
        {
            let (color, dash) = class.style();
            write!(
                out,
                r#"<g class="edge-{class:?}" stroke="{color}" stroke-dasharray="{dash}">"#
            )
            .unwrap();
            for mid in &edge.via {
                for (left, right) in [(&edge.root, mid), (mid, &edge.sink)] {
                    let a = &cards[left];
                    let b = &cards[right];
                    let (x, y, u, v) = (
                        a.x + WIDTH,
                        a.y + HEIGHT / 2 + offset,
                        b.x,
                        b.y + HEIGHT / 2 + offset,
                    );
                    let cx = (x + u) / 2;
                    write!(out, r#"<path d="M{x} {y}C{cx} {y} {cx} {v} {u} {v}"/>"#).unwrap();
                }
            }
            out.push_str("</g>");
        }
        out.push_str("</g>");
    }
    for (node, card) in cards {
        let (x, y) = (card.x, card.y);
        let (kind, dash) = match node {
            Node::Guard(_) => ("guard", "none"),
            Node::Assumption(..) => ("assumption", "6 3"),
            Node::NoData => ("missing", "2 4"),
            Node::Entrypoint(_) => ("entry", "none"),
            Node::Sink(_) => ("sink", "none"),
        };
        let [first, second] = card.lines.each_ref().map(|s| escape(s));
        let title = escape(&graph.labels[node].join(" "));
        if let Node::Sink(key) = node
            && let Some((kind, cause)) = unknown_sink(key)
        {
            let class = match kind {
                UnknownSink::Syntax => "syntax",
                UnknownSink::Shared => "shared",
                UnknownSink::File => "file",
            };
            let line = escape(&shorten(&format!("Unknown ({cause})")));
            let cause = escape(&cause);
            let (color, dash) = EdgeClass::Unknown.style();
            write!(out,r##"<g class="sink {class}" data-state="Unknown" data-cause="{cause}" transform="translate({x} {y})"><title>Unknown ({cause}): {title}</title><rect width="{WIDTH}" height="{HEIGHT}" rx="8" fill="#ffffff" stroke="{color}" stroke-dasharray="{dash}"/><text x="14" y="27" font-weight="bold">{first}</text><text x="14" y="48" fill="#435f73">{second}</text><text x="14" y="62" font-size="10" fill="{color}">{line}</text></g>"##).unwrap();
            continue;
        }
        write!(out,r##"<g class="{kind}" transform="translate({x} {y})"><title>{title}</title><rect width="{WIDTH}" height="{HEIGHT}" rx="8" fill="#ffffff" stroke="#7993a7" stroke-dasharray="{dash}"/><text x="14" y="27" font-weight="bold">{first}</text><text x="14" y="48" fill="#435f73">{second}</text></g>"##).unwrap();
    }
    out.push_str("</svg>\n");
    out
}
