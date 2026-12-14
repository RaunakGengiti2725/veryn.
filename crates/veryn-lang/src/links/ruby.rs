use super::wave1::*;

fn context(file: &File<'_>, n: Node<'_>, classic: bool, base: bool) -> Option<bool> {
    let mut mounted = false;
    for p in ancestors(n) {
        match p.kind() {
            "method" | "singleton_method" | "module" => return None,
            "class" => {
                return (base
                    && field(p, "superclass").is_some_and(|s| {
                        file.raw(s).trim_start_matches('<').trim() == "Sinatra::Base"
                    }))
                .then_some(mounted);
            }
            "call" => {
                if file.name(p, "method") == "draw"
                    && file.name(p, "receiver") == "Rails.application.routes"
                {
                    return Some(mounted);
                }
                if matches!(file.name(p, "method"), "scope" | "namespace" | "mount")
                    && field(p, "receiver").is_none()
                {
                    mounted = true
                } else {
                    return None;
                }
            }
            _ => {}
        }
    }
    classic.then_some(mounted)
}

pub(super) fn collect(mut file: File<'_>) -> Output {
    let (mut classic, mut base, mut net, mut faraday) = (false, false, false, false);
    for n in walk(file.root).filter(|n| n.kind() == "call") {
        let method = file.name(n, "method");
        let recv = file.name(n, "receiver");
        let args = arguments(n);
        let Some(&first) = args.first() else { continue };
        match (recv, method) {
            ("", "require") if n.parent() == Some(file.root) => {
                match file.literal(first).as_deref() {
                    Some("sinatra") => {
                        classic = true;
                        base = true;
                    }
                    Some("sinatra/base") => base = true,
                    Some("net/http") => net = true,
                    Some("faraday") => faraday = true,
                    _ => {}
                }
            }
            ("", verb) if is_verb(verb) => {
                if let Some(mounted) = context(&file, n, classic, base)
                    && (field(n, "block").is_some()
                        || args
                            .iter()
                            .any(|&a| a.kind() == "pair" && file.name(a, "key") == "to"))
                {
                    file.route(
                        n,
                        Some(verb.into()),
                        file.literal(first).as_deref(),
                        "",
                        mounted,
                    );
                }
            }
            ("Net::HTTP", "get" | "get_response")
                if net
                    && file.name(first, "method") == "URI"
                    && field(first, "receiver").is_none() =>
            {
                if let Some(&url) = arguments(first).first() {
                    file.client(n, Some("GET".into()), url)
                }
            }
            ("Faraday", verb) if faraday && is_verb(verb) => {
                file.client(n, Some(verb.into()), first)
            }
            (_, "run_request")
                if faraday
                    && field(n, "receiver").is_some_and(|r| {
                        file.name(r, "receiver") == "Faraday" && file.name(r, "method") == "new"
                    }) =>
            {
                if let Some(&url) = args.get(1) {
                    let verb = if first.kind() == "simple_symbol" {
                        file.raw(first).strip_prefix(':').map(str::to_owned)
                    } else {
                        file.literal(first)
                    };
                    file.client(n, verb, url);
                }
            }
            _ => {}
        }
    }
    file.out
}
