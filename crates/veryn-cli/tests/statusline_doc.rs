const DOC: &str = include_str!("../../../docs/statusline.md");
const STATUSLINE_TEST: &str = include_str!("statusline.rs");

const OBSOLETE_REASON: &str = "shared route not counted";

fn strip_comments_preserving_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            out.push('"');
            i += 1;
            while i < bytes.len() {
                let ch = src[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if ch == '\\' && i < bytes.len() {
                    let esc = src[i..].chars().next().unwrap();
                    out.push(esc);
                    i += esc.len_utf8();
                } else if ch == '"' {
                    break;
                }
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn extract_fn_body(src: &str, fn_sig: &str) -> Result<String, String> {
    let clean = strip_comments_preserving_strings(src);
    let fn_start = clean
        .find(fn_sig)
        .ok_or_else(|| format!("missing {fn_sig} in statusline.rs"))?;
    let after_sig = &clean[fn_start + fn_sig.len()..];
    let brace_offset = after_sig
        .find('{')
        .ok_or_else(|| format!("missing opening brace for {fn_sig}"))?;
    let body_src = &after_sig[brace_offset..];
    let bytes = body_src.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if bytes[i] == b'{' {
            depth += 1;
            i += 1;
        } else if bytes[i] == b'}' {
            depth -= 1;
            i += 1;
            if depth == 0 {
                return Ok(body_src[..i].to_owned());
            }
        } else {
            i += 1;
        }
    }
    Err(format!("unclosed body for {fn_sig}"))
}

fn parse_string_literal(s: &str) -> Option<(String, &str)> {
    let rest = s.strip_prefix('"')?;
    let mut lit = String::new();
    let mut chars = rest.chars();
    let mut escaped = false;
    let mut consumed = 0;
    while let Some(ch) = chars.next() {
        consumed += ch.len_utf8();
        if escaped {
            match ch {
                '\\' => lit.push('\\'),
                '"' => lit.push('"'),
                'n' => lit.push('\n'),
                'u' => {
                    if chars.next() == Some('{') {
                        consumed += 1;
                        let mut hex = String::new();
                        for h in chars.by_ref() {
                            consumed += h.len_utf8();
                            if h == '}' {
                                break;
                            }
                            hex.push(h);
                        }
                        if let Ok(code) = u32::from_str_radix(&hex, 16)
                            && let Some(c) = char::from_u32(code)
                        {
                            lit.push(c);
                        }
                    }
                }
                other => lit.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some((lit, &rest[consumed..]));
        } else {
            lit.push(ch);
        }
    }
    None
}

fn extract_test_mixed_example(test_src: &str) -> Result<String, String> {
    let body = extract_fn_body(test_src, "fn statusline_counts_shared_route()")?;
    let mut matches = Vec::new();
    let mut rest = body.as_str();
    while let Some(pos) = rest.find("assert_eq!") {
        rest = &rest[pos + "assert_eq!".len()..];
        let after_open = match rest.trim_start().strip_prefix('(') {
            Some(s) => s.trim_start(),
            None => continue,
        };
        let after_call = match after_open.strip_prefix("render(&doc)") {
            Some(s) => s.trim_start(),
            None => continue,
        };
        let after_comma = match after_call.strip_prefix(',') {
            Some(s) => s.trim_start(),
            None => continue,
        };
        if let Some((lit, tail)) = parse_string_literal(after_comma)
            && tail.trim_start().starts_with(')')
            && lit.starts_with("veryn. \u{00b7} ")
            && lit.contains(" obligations \u{00b7} ")
            && lit.ends_with(" \u{00b7} coverage incomplete")
        {
            matches.push(lit);
        }
    }
    match matches.len() {
        1 => Ok(matches.remove(0)),
        n => Err(format!(
            "expected exactly 1 mixed assertion in statusline_counts_shared_route, found {n}"
        )),
    }
}

fn extract_doc_mixed_example(doc: &str) -> Result<String, String> {
    let mut blocks = Vec::new();
    let mut in_fence = false;
    let mut current: Vec<&str> = Vec::new();
    for line in doc.lines() {
        if line.starts_with("```") {
            if in_fence {
                if current.len() == 1
                    && current[0].starts_with("veryn. \u{00b7} ")
                    && current[0].contains(" obligations \u{00b7} ")
                    && !current[0].contains("{O}")
                {
                    blocks.push(current[0].to_owned());
                }
                current.clear();
                in_fence = false;
            } else {
                in_fence = true;
            }
        } else if in_fence {
            current.push(line);
        }
    }
    match blocks.len() {
        1 => Ok(blocks.remove(0)),
        n => Err(format!(
            "expected exactly 1 fenced mixed example in docs/statusline.md, found {n}"
        )),
    }
}

fn markdown_section<'a>(doc: &'a str, heading: &str) -> Result<&'a str, String> {
    let start = doc
        .find(heading)
        .ok_or_else(|| format!("missing section {heading:?}"))?;
    let rest = &doc[start..];
    let after_heading = &rest[heading.len()..];
    let end = after_heading
        .find("\n## ")
        .map_or(rest.len(), |offset| heading.len() + offset);
    Ok(&rest[..end])
}

fn check_example_matches(doc: &str, test_src: &str) -> Result<(), String> {
    let expected = extract_test_mixed_example(test_src)?;
    let documented = extract_doc_mixed_example(doc)?;
    if documented != expected {
        return Err(format!(
            "documented mixed example drifted:\n  doc:  {documented:?}\n  test: {expected:?}"
        ));
    }
    Ok(())
}

fn check_partial_counts(doc: &str) -> Result<(), String> {
    if doc.contains(OBSOLETE_REASON) {
        return Err(format!(
            "obsolete reason still present: {OBSOLETE_REASON:?}"
        ));
    }

    let freshness = markdown_section(doc, "## Freshness verification")?;
    let numbered: Vec<&str> = freshness
        .lines()
        .map(str::trim_start)
        .filter(|line| {
            line.bytes().next().is_some_and(|b| b.is_ascii_digit()) && line.contains(". ")
        })
        .collect();
    let idx7 = numbered
        .iter()
        .position(|line| line.starts_with("7. `report stale`"))
        .ok_or_else(|| "missing item 7 (`report stale`) in Freshness verification".to_owned())?;
    let item8 = numbered.get(idx7 + 1).ok_or_else(|| {
        "missing item 8 immediately after item 7 in Freshness verification".to_owned()
    })?;
    if !item8.starts_with("8. `report invalid`") || !item8.contains("`shared`") {
        return Err(format!(
            "item 8 after item 7 must be `report invalid` covering `shared`, got: {item8:?}"
        ));
    }

    let output = markdown_section(doc, "## Output format")?;
    let required_output = [
        "obligations unknown",
        "unmatched",
        "report obligations",
        "Compile",
        "Panic",
        "coverage incomplete",
        "statusline_counts_shared_route",
        "never",
    ];
    for label in required_output {
        if !output.contains(label) {
            return Err(format!("missing required label {label:?} in Output format"));
        }
    }
    Ok(())
}

fn validate_statusline_doc(doc: &str, test_src: &str) -> Result<(), String> {
    check_example_matches(doc, test_src)?;
    check_partial_counts(doc)?;
    Ok(())
}

#[test]
fn statusline_doc_example_matches_test() {
    check_example_matches(DOC, STATUSLINE_TEST).unwrap();
}

#[test]
fn statusline_doc_distinguishes_partial_counts() {
    check_partial_counts(DOC).unwrap();
}

#[test]
fn statusline_doc_rejects_drift() {
    validate_statusline_doc(DOC, STATUSLINE_TEST).unwrap();

    let expected = extract_test_mixed_example(STATUSLINE_TEST).unwrap();

    // 1. Changing the total obligation count must be rejected.
    let bad_total = DOC.replacen(
        &expected,
        &expected.replacen("3 obligations", "2 obligations", 1),
        1,
    );
    assert_ne!(bad_total, DOC);
    assert!(
        validate_statusline_doc(&bad_total, STATUSLINE_TEST).is_err(),
        "changed total count must be rejected"
    );

    // 2. Changing the unknown count must be rejected.
    let bad_unknown = DOC.replacen(
        &expected,
        &expected.replacen("2 unknown", "1 unknown", 1),
        1,
    );
    assert_ne!(bad_unknown, DOC);
    assert!(
        validate_statusline_doc(&bad_unknown, STATUSLINE_TEST).is_err(),
        "changed unknown count must be rejected"
    );

    // 3. Changing the trailing suffix must be rejected.
    let bad_suffix = DOC.replacen(
        &expected,
        expected.trim_end_matches(" \u{00b7} coverage incomplete"),
        1,
    );
    assert_ne!(bad_suffix, DOC);
    assert!(
        validate_statusline_doc(&bad_suffix, STATUSLINE_TEST).is_err(),
        "changed suffix must be rejected"
    );

    // 4. Reintroducing the obsolete reason must be rejected.
    let with_obsolete = format!("{DOC}\n8. `{OBSOLETE_REASON}` — obsolete.\n");
    assert!(
        validate_statusline_doc(&with_obsolete, STATUSLINE_TEST).is_err(),
        "reintroduced obsolete reason must be rejected"
    );

    // 5. Replacing the assertion in statusline_counts_shared_route with unrelated text
    //    while keeping the old literal in a later unrelated function must be rejected.
    let replaced_in_later_fn = format!(
        "{}\n#[allow(dead_code)]\nfn unrelated_later_fn() {{ let _ = \"{expected}\"; }}\n",
        STATUSLINE_TEST.replacen(&expected, "unrelated text", 1)
    );
    assert!(
        validate_statusline_doc(DOC, &replaced_in_later_fn).is_err(),
        "old literal moved to a later unrelated function must be rejected"
    );

    // 6. Replacing the assertion with unrelated text plus a commented copy must be rejected.
    let commented_copy = STATUSLINE_TEST.replacen(
        &format!("\"{expected}\""),
        &format!("\"unrelated text\" /* assert_eq!(render(&doc), \"{expected}\") */"),
        1,
    );
    assert!(
        validate_statusline_doc(DOC, &commented_copy).is_err(),
        "commented copy of old literal must be rejected"
    );

    // 7. Replacing item 8 with unrelated text while placing "report invalid" in unrelated
    //    prose must be rejected.
    let item8_line = DOC
        .lines()
        .find(|line| line.starts_with("8. `report invalid`"))
        .expect("item 8 line");
    let bad_item8 = format!(
        "{}\nNote: unrelated prose mentioning `report invalid`.\n",
        DOC.replacen(item8_line, "8. Count all reports.", 1)
    );
    assert!(
        validate_statusline_doc(&bad_item8, STATUSLINE_TEST).is_err(),
        "replacing freshness item 8 must be rejected even if report invalid appears elsewhere"
    );

    // 8. Removing partial-count terms from Output format while placing them in unrelated
    //    prose outside Output format must be rejected.
    let output_sec = markdown_section(DOC, "## Output format").unwrap();
    let stripped_output = output_sec
        .replace("Compile", "Other")
        .replace("Panic", "Other");
    let moved_partial = format!(
        "{}\nNote: Compile and Panic appear only in unrelated trailing prose.\n",
        DOC.replacen(output_sec, &stripped_output, 1)
    );
    assert!(
        validate_statusline_doc(&moved_partial, STATUSLINE_TEST).is_err(),
        "partial rules missing from Output format must be rejected"
    );

    // 9. An unrelated prose edit must be tolerated.
    let reworded =
        format!("{DOC}\nNote: status bars may truncate long lines on narrow terminals.\n");
    validate_statusline_doc(&reworded, STATUSLINE_TEST).unwrap();
}
