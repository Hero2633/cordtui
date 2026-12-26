//! 每份订阅的扩展在独立运行时中展开，最后仍由全局覆写与内核校验收口。
use crate::error::ProfileStoreError as Error;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

fn invalid(reason: &str) -> Error {
    Error::InvalidInput {
        message: reason.into(),
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Extension {
    prepend_rules: Vec<String>,
    append_rules: Vec<String>,
    include: Option<String>,
    exclude: Option<String>,
    scripts: BTreeMap<String, String>,
    bindings: Vec<String>,
    proxies: Vec<Value>,
    proxy_groups: Vec<Value>,
    links: Vec<String>,
}

fn parse(raw: &str) -> Result<Extension, Error> {
    if raw.len() > 65536 {
        return Err(invalid("extension exceeds 64 KiB"));
    }
    serde_yaml_ng::from_str(raw)
        .map_err(|e| invalid(&format!("invalid extension YAML at {:?}", e.location())))
}

pub fn link_inputs(raw: &str) -> Result<(Vec<String>, Vec<Value>), Error> {
    let ext = parse(raw)?;
    Ok((ext.links, ext.proxies))
}

pub fn expand_links(raw: &str, decoded: Vec<Vec<Value>>) -> Result<String, Error> {
    let mut ext = parse(raw)?;
    if decoded.len() != ext.links.len() || decoded.iter().any(Vec::is_empty) {
        return Err(invalid("invalid or unsupported share link"));
    }
    ext.links.clear();
    ext.proxies.extend(decoded.into_iter().flatten());
    let updated = serde_yaml_ng::to_string(&ext).map_err(|_| invalid("invalid proxy data"))?;
    parse(&updated)?;
    Ok(updated)
}

fn script(code: &str, config: &Value) -> Result<Value, Error> {
    use rquickjs::{Context, Runtime};
    let err = |_| {
        invalid("script failed or exceeded its budget, expected main(config) returning an object")
    };
    let runtime = Runtime::new().map_err(err)?;
    runtime.set_memory_limit(32 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let start = std::time::Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || start.elapsed().as_millis() > 250)));
    let context = Context::full(&runtime).map_err(err)?;
    let output: String = context
        .with(|ctx| {
            ctx.globals().set("inputJson", config.to_string())?;
            ctx.eval(format!(
                "'use strict';\n{code}\n;JSON.stringify(main(JSON.parse(inputJson)))"
            ))
        })
        .map_err(err)?;
    serde_json::from_str(&output).map_err(|_| invalid("script returned invalid JSON"))
}

fn named(item: &Value) -> Result<&str, Error> {
    item["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid("missing proxy or group name"))
}
fn check_chains(config: &Value) -> Result<(), Error> {
    let mut graph = BTreeMap::<&str, Vec<&str>>::new();
    for key in ["proxies", "proxy-groups"] {
        for item in config[key].as_array().into_iter().flatten() {
            let name = named(item)?;
            let mut edges = Vec::new();
            if let Some(next) = item["dialer-proxy"].as_str() {
                edges.push(next)
            }
            if key == "proxy-groups" {
                edges.extend(
                    item["proxies"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                );
            }
            if graph.insert(name, edges).is_some() {
                return Err(invalid("duplicate proxy or group name"));
            }
        }
    }
    let mut done = HashSet::new();
    let mut active = HashSet::new();
    for &start in graph.keys() {
        let mut stack = vec![(start, false)];
        while let Some((name, exit)) = stack.pop() {
            if exit {
                done.insert(name);
                active.remove(name);
                continue;
            }
            if done.contains(name) {
                continue;
            }
            if !active.insert(name) {
                return Err(invalid("dialer-proxy or proxy group cycle"));
            }
            stack.push((name, true));
            if let Some(edges) = graph.get(name) {
                stack.extend(edges.iter().map(|&n| (n, false)));
            }
        }
    }
    Ok(())
}

pub(crate) fn apply(source: &str, raw: &str) -> Result<String, Error> {
    if raw.trim().is_empty() {
        return Ok(source.into());
    }
    let ext = parse(raw)?;
    if !ext.links.is_empty() {
        return Err(invalid("decode share links before saving"));
    }
    let mut config: Value =
        serde_yaml_ng::from_str(source).map_err(|_| invalid("invalid source YAML"))?;
    if !config.is_object() {
        return Err(invalid("profile must be a mapping"));
    }
    let compile = |s: Option<String>| {
        s.map(|v| Regex::new(&v))
            .transpose()
            .map_err(|_| invalid("invalid filter regex"))
    };
    let include = compile(ext.include)?;
    let exclude = compile(ext.exclude)?;
    let mut removed = HashSet::new();
    if let Some(items) = config["proxies"].as_array_mut() {
        items.retain(|p| {
            let Ok(name) = named(p) else { return true };
            let keep = include.as_ref().is_none_or(|r| r.is_match(name))
                && !exclude.as_ref().is_some_and(|r| r.is_match(name));
            if !keep {
                removed.insert(name.to_owned());
            }
            keep
        });
    }
    for (key, items) in [("proxies", ext.proxies), ("proxy-groups", ext.proxy_groups)] {
        if items.is_empty() {
            continue;
        }
        if config[key].is_null() {
            config[key] = json!([])
        }
        let list = config[key]
            .as_array_mut()
            .ok_or_else(|| invalid("expected proxy or group list"))?;
        let mut seen = HashSet::new();
        for item in items {
            let name = named(&item)?;
            if !seen.insert(name.to_owned()) {
                return Err(invalid("duplicate custom name"));
            }
            removed.remove(name);
            if let Some(old) = list.iter_mut().find(|v| v["name"] == name) {
                *old = item
            } else {
                list.push(item)
            }
        }
    }
    if let Some(groups) = config["proxy-groups"].as_array_mut() {
        for group in groups {
            if let Some(members) = group["proxies"].as_array_mut() {
                members.retain(|m| m.as_str().is_none_or(|n| !removed.contains(n)));
            }
        }
    }
    if !ext.prepend_rules.is_empty() || !ext.append_rules.is_empty() {
        if config["rules"].is_null() {
            config["rules"] = json!([])
        }
        let rules = config["rules"]
            .as_array_mut()
            .ok_or_else(|| invalid("expected rule list"))?;
        let end = rules
            .iter()
            .position(|r| {
                r.as_str()
                    .is_some_and(|s| s.starts_with("MATCH,") || s.starts_with("FINAL,"))
            })
            .unwrap_or(rules.len());
        rules.splice(end..end, ext.append_rules.into_iter().map(Value::String));
        rules.splice(..0, ext.prepend_rules.into_iter().map(Value::String));
    }
    if ext.bindings.len() > 8 {
        return Err(invalid("at most 8 script bindings"));
    }
    for name in ext.bindings {
        config = script(
            ext.scripts
                .get(&name)
                .ok_or_else(|| invalid("unknown script binding"))?,
            &config,
        )?;
        if !config.is_object() {
            return Err(invalid("script must return a config object"));
        }
    }
    check_chains(&config)?;
    serde_yaml_ng::to_string(&config).map_err(|_| invalid("invalid extended profile"))
}

pub(crate) fn check_merged(merged: &str) -> Result<(), Error> {
    let config: Value =
        serde_yaml_ng::from_str(merged).map_err(|_| invalid("invalid merged YAML"))?;
    check_chains(&config)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &str = "proxies: [{name: a}, {name: b}]\nproxy-groups: [{name: group, proxies: [a,b]}]\nrules: [\"MATCH,DIRECT\"]";
    #[test]
    fn ordered_extensions() {
        let result=apply(SOURCE,"include: ^a$\nappend-rules: [\"DOMAIN,example.com,DIRECT\"]\nscripts: {edit: 'function main(c){c.ipv6=true;return c}'}\nbindings: [edit]").unwrap();
        let v: Value = serde_yaml_ng::from_str(&result).unwrap();
        assert_eq!(v["proxy-groups"][0]["proxies"], json!(["a"]));
        assert_eq!(v["ipv6"], true);
        assert_eq!(v["rules"][1], "MATCH,DIRECT");
    }
    #[test]
    fn rejects_cycles_invalid_filters_and_runaway_scripts() {
        for ext in [
            "include: '['",
            "proxies: [{name: a, dialer-proxy: group}]",
            "bindings: [missing]",
            "scripts: {loop: 'function main(c){while(true){}}'}\nbindings: [loop]",
        ] {
            assert!(apply(SOURCE, ext).is_err());
        }
    }
}
