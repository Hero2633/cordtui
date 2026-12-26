//! 以 YAML 事件定位静态节点。写入时只拼接目标范围，保留源文件其余字节。
use std::collections::BTreeMap;
use std::ops::Range;

use saphyr_parser::{Event, Parser, ScalarStyle, Span};
use serde_yaml_ng::Value;

use super::{ProfileStoreError, invalid, nodes, parse_managed};

fn ambiguous() -> ProfileStoreError {
    invalid(
        "Unsafe node layout. Expand YAML aliases, anchors, merge keys or block scalars in static proxies before syncing",
    )
}

fn supported(value: &Value) -> bool {
    match value {
        Value::Mapping(m) => m
            .iter()
            .all(|(k, v)| k.as_str().is_some_and(|name| name != "<<") && supported(v)),
        Value::Sequence(items) => items.iter().all(supported),
        Value::Tagged(_) => false,
        _ => true,
    }
}

// 解析器按 Unicode 标量计数；部分闭合符号和引号的 end 会跨过行尾注释。
#[derive(Default)]
struct Region {
    start: usize,
    end: usize,
    quote: Option<(usize, char)>,
}

impl Region {
    fn token(&mut self, event: &Event<'_>, span: Span) -> Result<(), ProfileStoreError> {
        match event {
            Event::Scalar(_, style, 0, None) => {
                let quote = match style {
                    ScalarStyle::Plain => None,
                    ScalarStyle::SingleQuoted => Some('\''),
                    ScalarStyle::DoubleQuoted => Some('"'),
                    _ => return Err(ambiguous()),
                };
                self.end = span.end.index();
                self.quote = quote.map(|c| (span.start.index(), c));
            }
            Event::SequenceEnd | Event::MappingEnd => {
                if span.start.index() < span.end.index() {
                    self.end = span.start.index() + 1;
                    self.quote = None;
                }
            }
            Event::SequenceStart(0, None) | Event::MappingStart(0, None) => (),
            _ => return Err(ambiguous()),
        }
        Ok(())
    }
}

fn positions(yaml: &str) -> Result<Vec<Region>, ProfileStoreError> {
    let mut regions = vec![];
    let mut depth = 0usize;
    let mut root_key = true;
    let mut proxies_key = false;
    let mut in_list = false;
    let mut current = None;
    for event in Parser::new_from_str(yaml) {
        let (event, span) = event.map_err(|_| ambiguous())?;
        let opens = matches!(event, Event::SequenceStart(..) | Event::MappingStart(..));
        let closes = matches!(event, Event::SequenceEnd | Event::MappingEnd);
        if depth == 1 && !closes {
            if root_key {
                let Event::Scalar(name, ..) = &event else {
                    return Err(ambiguous());
                };
                proxies_key = name == "proxies";
            } else if proxies_key {
                if !matches!(event, Event::SequenceStart(0, None)) {
                    return Err(ambiguous());
                }
                in_list = true;
            }
            root_key = !root_key;
        } else if in_list {
            if depth == 2 {
                if closes {
                    break;
                }
                if !matches!(event, Event::MappingStart(0, None)) {
                    return Err(ambiguous());
                }
                current = Some(Region {
                    start: span.start.index(),
                    ..Default::default()
                });
            }
            let region = current.as_mut().ok_or_else(ambiguous)?;
            region.token(&event, span)?;
            if depth == 3 && closes {
                regions.push(current.take().ok_or_else(ambiguous)?);
            }
        }
        if opens {
            depth += 1;
        } else if closes {
            depth = depth.checked_sub(1).ok_or_else(ambiguous)?;
        }
    }
    Ok(regions)
}

fn quoted_length(text: &str, quote: char) -> Result<usize, ProfileStoreError> {
    let mut chars = text.char_indices().peekable();
    if chars.next().map(|(_, c)| c) != Some(quote) {
        return Err(ambiguous());
    }
    while let Some((i, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
        } else if c == quote {
            if quote == '\'' && chars.peek().is_some_and(|(_, n)| *n == quote) {
                chars.next();
            } else {
                return Ok(i + 1);
            }
        }
    }
    Err(ambiguous())
}

fn byte_ranges(yaml: &str) -> Result<Vec<Range<usize>>, ProfileStoreError> {
    let (text, prefix) = match yaml.strip_prefix('\u{feff}') {
        Some(text) => (text, 3),
        None => (yaml, 0),
    };
    let mut chars = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .enumerate()
        .peekable();
    let mut offset = |idx: usize| -> Result<usize, ProfileStoreError> {
        while chars.peek().is_some_and(|(n, _)| *n < idx) {
            chars.next();
        }
        chars
            .peek()
            .filter(|(n, _)| *n == idx)
            .map(|(_, byte)| *byte + prefix)
            .ok_or_else(ambiguous)
    };
    positions(text)?
        .into_iter()
        .map(|region| {
            let start = offset(region.start)?;
            let end = if let Some((pos, quote)) = region.quote {
                let q = offset(pos)?;
                q + quoted_length(&yaml[q..], quote)?
            } else {
                offset(region.end)?
            };
            if end <= start {
                return Err(ambiguous());
            }
            Ok(start..end)
        })
        .collect()
}

/// 用 JSON 流式映射表示一个 YAML 节点。二次解析防止类型漂移或误定位影响其他字段。
pub(super) fn replace_nodes(
    yaml: &str,
    mut expected: Value,
    replacements: BTreeMap<usize, Value>,
) -> Result<String, ProfileStoreError> {
    let ranges = byte_ranges(yaml)?;
    if ranges.len() != nodes(&expected)?.len() {
        return Err(ambiguous());
    }
    let mut out = String::with_capacity(yaml.len());
    let mut prev = 0;
    for (i, item) in replacements {
        let range = ranges.get(i).ok_or_else(ambiguous)?;
        if !supported(&item) || !supported(&expected["proxies"][i]) {
            return Err(ambiguous());
        }
        let encoded = serde_json::to_string(&item).map_err(|_| ambiguous())?;
        out.push_str(yaml.get(prev..range.start).ok_or_else(ambiguous)?);
        out.push_str(&encoded);
        prev = range.end;
        expected["proxies"][i] = item;
    }
    out.push_str(&yaml[prev..]);
    if parse_managed(&out).map_err(|_| ambiguous())? != expected {
        return Err(ambiguous());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace(yaml: &str) -> Result<String, ProfileStoreError> {
        let doc = parse_managed(yaml)?;
        let node: Value =
            serde_yaml_ng::from_str("name: 港 🚀\ntype: direct\n").expect("replacement");
        replace_nodes(yaml, doc, BTreeMap::from([(0, node)]))
    }

    #[test]
    fn spans_preserve_bom_indent_comments_unicode_and_line_endings() {
        for (before, old, after) in [
            (
                "# 🏔\nproxies:\n  - ",
                "name: 港 🚀\n    type: other",
                "   # keep\n  # between\n  - {name: local}\n",
            ),
            (
                "proxies: [",
                "{name: 港 🚀, type: ss}",
                ", {name: untouched}] # keep\n",
            ),
            (
                "\u{feff}proxies:\r\n- ",
                "{name: 港 🚀, type: ss}",
                " # tail\r\nrules: [MATCH]\r\n",
            ),
            (
                "proxies:\n- ",
                "name: 港 🚀\n  options: [a, 'b']",
                " # keep\n# alone\ndns: {enable: false}\n",
            ),
            (
                "defaults: &props {enable: true}\nproxies:\n- ",
                "name: 港 🚀\n  nested:\n    key: 'a''b'",
                " # keep 'more'\ndns: *props\n",
            ),
            (
                "proxies:\n- ",
                "name: 港 🚀\n  type: \"a\\\"b\"",
                " # tail \"\n",
            ),
            ("proxies:\n- ", "name: 港 🚀", ""),
        ] {
            let yaml = format!("{before}{old}{after}");
            let out = replace(&yaml).unwrap_or_else(|err| panic!("{yaml:?}: {err}"));
            assert!(out.starts_with(before));
            assert!(out.ends_with(after), "{out:?} missing {after:?}");
            assert_eq!(
                parse_managed(&out).expect("replacement")["proxies"][0]["type"],
                "direct"
            );
        }
    }

    #[test]
    fn refuses_shared_nodes_merge_keys_and_unreliable_ranges() {
        for input in [
            "proxies:\n  - &p {name: a, type: direct}\nextra: *p\n",
            "default: &p {type: direct}\nproxies: [{name: a, <<: *p}]\n",
            "proxies: [{name: a, <<: {type: direct}}]\n",
            "proxies: &all [{name: a}]\nextra: *all\n",
            "proxies:\n- name: a\n  data: |\n    value\n",
        ] {
            assert!(replace(input).is_err(), "{input}");
        }
    }
}
