use cordtui_domain::SubscriptionUserInfo;

/// 解析 Clash/Concord 订阅响应头 `Subscription-Userinfo`。
///
/// 典型格式：`upload=1234; download=5678; total=10737418240; expire=1735689600`
/// 键名大小写不敏感，容忍额外空白与未知字段；`expire=0` 或省略视为无到期时间（`None`）。
pub fn parse_subscription_userinfo(header: &str) -> Option<SubscriptionUserInfo> {
    let mut info = SubscriptionUserInfo::default();
    let mut matched = false;

    for segment in header.split(';') {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let Some((raw_key, raw_value)) = segment.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let value = raw_value.trim();

        match key.as_str() {
            "upload" => {
                if let Some(parsed) = parse_u64_field(value) {
                    info.upload_bytes = parsed;
                    matched = true;
                }
            }
            "download" => {
                if let Some(parsed) = parse_u64_field(value) {
                    info.download_bytes = parsed;
                    matched = true;
                }
            }
            "total" => {
                if let Some(parsed) = parse_u64_field(value) {
                    info.total_bytes = parsed;
                    matched = true;
                }
            }
            "expire" => {
                if value.is_empty() {
                    continue;
                }
                if let Some(parsed) = parse_u64_field(value) {
                    // 订阅服务端通常以 expire=0 表示长期有效、无固定到期日。
                    info.expire_unix = (parsed > 0).then_some(parsed);
                    matched = true;
                }
            }
            _ => {}
        }
    }

    matched.then_some(info)
}

fn parse_u64_field(value: &str) -> Option<u64> {
    if let Ok(v) = value.parse::<u64>() {
        return Some(v);
    }
    // 兼容部分机场面板输出带 ".0" 小数后缀的非负整数字段（如 expire=1735689600.0）。
    let (int_part, frac_part) = value.split_once('.')?;
    if !frac_part.is_empty() && frac_part.bytes().all(|b| b == b'0') {
        return int_part.parse::<u64>().ok();
    }
    None
}
