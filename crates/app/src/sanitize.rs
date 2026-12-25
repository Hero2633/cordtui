//! 输出与日志脱敏工具：隐藏控制器 secret 明文，并剥离 URL 中的凭据与查询参数（如订阅 token）。

/// 对单个 URL 进行脱敏展示：
/// - 移除 `userinfo@`（用户名/密码）；
/// - 将 `?query` 替换为 `?<redacted>`；
/// - 移除 `#fragment`。
pub fn sanitize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(scheme_end) = trimmed.find("://") else {
        // 非完整 URL 时仍避免暴露查询参数与片段。
        return strip_query_and_fragment(trimmed);
    };

    let scheme = &trimmed[..scheme_end];
    let after_scheme = &trimmed[scheme_end + 3..];

    let (without_fragment, _) = match after_scheme.find('#') {
        Some(idx) => (&after_scheme[..idx], true),
        None => (after_scheme, false),
    };
    let (before_query, has_query) = match without_fragment.find('?') {
        Some(idx) => (&without_fragment[..idx], true),
        None => (without_fragment, false),
    };

    let (authority, path) = match before_query.find('/') {
        Some(idx) => (&before_query[..idx], &before_query[idx..]),
        None => (before_query, ""),
    };

    let host_port = match authority.rfind('@') {
        Some(idx) => &authority[idx + 1..],
        None => authority,
    };

    let mut out = format!("{scheme}://{host_port}{path}");
    if has_query {
        out.push_str("?<redacted>");
    }
    out
}

/// 脱敏任意报错或日志字符串：
/// 1. 替换所有非空 `secrets` 明文为 `<redacted>`；
/// 2. 扫描文本中的 `http://` / `https://` URL，脱敏其中的 userinfo 与 query 参数（防止 HTTP 客户端错误泄露 token）。
pub fn redact_text(text: &str, secrets: &[&str]) -> String {
    let mut sanitized = sanitize_embedded_urls(text);
    for secret in secrets {
        if !secret.is_empty() {
            sanitized = sanitized.replace(secret, "<redacted>");
        }
    }
    sanitized
}

fn strip_query_and_fragment(input: &str) -> String {
    let without_fragment = input.split('#').next().unwrap_or(input);
    match without_fragment.find('?') {
        Some(idx) => format!("{}?<redacted>", &without_fragment[..idx]),
        None => without_fragment.to_owned(),
    }
}

fn sanitize_embedded_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;

    while cursor < text.len() {
        let rest = &text[cursor..];
        let next_pos = find_next_http_scheme(rest);
        let Some(rel_start) = next_pos else {
            out.push_str(rest);
            break;
        };

        out.push_str(&rest[..rel_start]);
        let url_start = cursor + rel_start;
        let url_rest = &text[url_start..];
        let url_len = url_rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']')
            })
            .unwrap_or(url_rest.len());

        let raw_token = &url_rest[..url_len];
        // 保留尾部常见标点，避免破坏句子格式。
        let trimmed_token = raw_token.trim_end_matches(['.', ',', ';', ':']);
        let trailing = &raw_token[trimmed_token.len()..];

        out.push_str(&sanitize_url(trimmed_token));
        out.push_str(trailing);
        cursor = url_start + url_len;
    }

    out
}

fn find_next_http_scheme(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    let http = lower.find("http://");
    let https = lower.find("https://");
    match (http, https) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_url_strips_userinfo_query_and_fragment() {
        assert_eq!(
            sanitize_url(
                "https://alice:pw@sub.example.com:8443/api/v1?token=secret123&flag=clash#top"
            ),
            "https://sub.example.com:8443/api/v1?<redacted>"
        );
        assert_eq!(
            sanitize_url("http://127.0.0.1:9090/proxies"),
            "http://127.0.0.1:9090/proxies"
        );
    }

    #[test]
    fn redact_text_masks_secret_and_embedded_url_tokens() {
        let msg = "request failed for url (https://sub.example.com/sub?token=topsecret999) with Bearer my-ctrl-secret";
        let redacted = redact_text(msg, &["my-ctrl-secret"]);
        assert!(!redacted.contains("topsecret999"));
        assert!(!redacted.contains("my-ctrl-secret"));
        assert!(redacted.contains("https://sub.example.com/sub?<redacted>"));
        assert!(redacted.contains("Bearer <redacted>"));
    }
}
