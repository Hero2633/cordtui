use cordtui_domain::*;

fn unix_utc(year: i64, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> u64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    (days as u64) * 86_400 + u64::from(hour) * 3600 + u64::from(min) * 60 + u64::from(sec)
}

#[allow(clippy::too_many_arguments)]
fn make_conn(
    id: &str,
    host: &str,
    dest_ip: &str,
    rule: &str,
    chains: &[&str],
    upload_bytes: u64,
    download_bytes: u64,
    start_rfc3339: &str,
    process: Option<&str>,
) -> ConnectionItem {
    ConnectionItem {
        id: id.into(),
        host: host.into(),
        destination_ip: dest_ip.into(),
        rule: rule.into(),
        chains: chains.iter().map(|s| (*s).to_owned()).collect(),
        upload_bytes,
        download_bytes,
        start_rfc3339: start_rfc3339.into(),
        process: process.map(str::to_owned),
        ..ConnectionItem::default()
    }
}

#[test]
fn split_summary_classifies_proxy_direct_and_reject_rules_and_chains() {
    let snapshot = ConnectionSnapshot {
        connections: vec![
            make_conn(
                "c1",
                "api.example.com",
                "",
                "DOMAIN-SUFFIX",
                &["HK-01", "PROXY"],
                100,
                200,
                "2025-05-01T10:00:00Z",
                Some("curl"),
            ),
            make_conn(
                "c2",
                "cdn.example.net",
                "",
                "GEOIP",
                &["DIRECT"],
                50,
                50,
                "2025-05-01T10:00:01Z",
                Some("browser"),
            ),
            make_conn(
                "c3",
                "local.example.org",
                "",
                "DIRECT",
                &[],
                10,
                20,
                "2025-05-01T10:00:02Z",
                None,
            ),
            make_conn(
                "c4",
                "ads.example.com",
                "",
                "DOMAIN-KEYWORD",
                &["REJECT"],
                0,
                0,
                "2025-05-01T10:00:03Z",
                Some("browser"),
            ),
            make_conn(
                "c5",
                "tracker.example.com",
                "",
                "RULE-SET",
                &["REJECT-DROP"],
                0,
                0,
                "2025-05-01T10:00:04Z",
                Some("app"),
            ),
            make_conn(
                "c6",
                "bypass.example.com",
                "",
                "PASS",
                &["DIRECT"],
                0,
                0,
                "2025-05-01T10:00:05Z",
                Some("app"),
            ),
        ],
        ..ConnectionSnapshot::default()
    };

    let summary = snapshot.split_summary();
    assert_eq!(summary.total_count, 6);
    assert_eq!(summary.proxy_count, 1);
    assert_eq!(summary.direct_count, 2);
    assert_eq!(summary.reject_count, 3);
}

#[test]
fn hot_hosts_normalizes_case_picks_latest_exit_and_sorts_stably() {
    let snapshot = ConnectionSnapshot {
        connections: vec![
            make_conn(
                "a1",
                "Example.COM",
                "",
                "DOMAIN",
                &["HK-01", "PROXY"],
                100,
                200,
                "2025-05-01T08:00:00Z",
                Some("curl"),
            ),
            make_conn(
                "a2",
                "example.com",
                "",
                "DOMAIN",
                &["JP-02", "PROXY"],
                50,
                50,
                "2025-05-01T16:30:00+08:00", // 08:30Z，晚于 a1
                Some("curl"),
            ),
            make_conn(
                "b1",
                "beta.example.org",
                "",
                "DOMAIN",
                &["SG-01"],
                500,
                500,
                "2025-05-01T09:00:00Z",
                Some("browser"),
            ),
            make_conn(
                "b2",
                "alpha.example.org",
                "",
                "DOMAIN",
                &["US-01"],
                500,
                500,
                "2025-05-01T09:01:00Z",
                Some("browser"),
            ),
            make_conn(
                "ip1",
                "",
                "198.51.100.7",
                "IP-CIDR",
                &[],
                10,
                20,
                "2025-05-01T07:00:00Z",
                None,
            ),
        ],
        ..ConnectionSnapshot::default()
    };

    // 按连接数降序 + host 升序：example.com(2) -> 198.51.100.7(1) -> alpha(1) -> beta(1)
    let by_count = snapshot.hot_hosts(false);
    assert_eq!(by_count.len(), 4);
    assert_eq!(by_count[0].host, "example.com");
    assert_eq!(by_count[0].connection_count, 2);
    assert_eq!(by_count[0].total_bytes, 400);
    assert_eq!(by_count[0].exit, "JP-02");
    assert_eq!(
        by_count[0].latest_start_rfc3339,
        "2025-05-01T16:30:00+08:00"
    );
    let tied_hosts: Vec<&str> = by_count[1..].iter().map(|h| h.host.as_str()).collect();
    assert_eq!(
        tied_hosts,
        ["198.51.100.7", "alpha.example.org", "beta.example.org"]
    );
    assert_eq!(by_count[1].exit, "DIRECT");

    // 按流量降序 + host 升序：alpha(1000) -> beta(1000) -> example.com(400) -> 198.51.100.7(30)
    let by_traffic = snapshot.hot_hosts(true);
    let ordered: Vec<(&str, u64)> = by_traffic
        .iter()
        .map(|h| (h.host.as_str(), h.total_bytes))
        .collect();
    assert_eq!(
        ordered,
        [
            ("alpha.example.org", 1000),
            ("beta.example.org", 1000),
            ("example.com", 400),
            ("198.51.100.7", 30),
        ]
    );
}

#[test]
fn ledger_deduplicates_increments_tracks_closed_and_ranks_dimensions() {
    let mut ledger = TrafficLedger::new();
    let t0 = unix_utc(2025, 5, 10, 14, 10, 0);
    let t1 = unix_utc(2025, 5, 10, 14, 10, 2);
    let t2 = unix_utc(2025, 5, 10, 15, 5, 0);

    // 首次快照：c1（代理）与 c2（直连）
    let s1 = ConnectionSnapshot {
        connections: vec![
            make_conn(
                "c1",
                "api.example.com",
                "203.0.113.10",
                "DOMAIN-SUFFIX",
                &["HK-01", "PROXY"],
                100,
                300,
                "2025-05-10T14:10:00Z",
                Some("curl"),
            ),
            make_conn(
                "c2",
                "",
                "192.0.2.20",
                "GEOIP",
                &["DIRECT"],
                50,
                150,
                "2025-05-10T14:10:00Z",
                None,
            ),
        ],
        ..ConnectionSnapshot::default()
    };
    ledger.record_snapshot(&s1, t0);
    assert_eq!(ledger.total_seen_connections(), 2);
    assert_eq!(ledger.closed_connections(), 0);

    // 第二次快照：c1 增长 (+50 up, +150 down)，c2 保持不变，验证不重复计入 c1/c2 旧量。
    let s2 = ConnectionSnapshot {
        connections: vec![
            make_conn(
                "c1",
                "api.example.com",
                "203.0.113.10",
                "DOMAIN-SUFFIX",
                &["HK-01", "PROXY"],
                150,
                450,
                "2025-05-10T14:10:00Z",
                Some("curl"),
            ),
            make_conn(
                "c2",
                "",
                "192.0.2.20",
                "GEOIP",
                &["DIRECT"],
                50,
                150,
                "2025-05-10T14:10:00Z",
                None,
            ),
        ],
        ..ConnectionSnapshot::default()
    };
    ledger.record_snapshot(&s2, t1);
    assert_eq!(ledger.total_seen_connections(), 2);
    assert_eq!(ledger.closed_connections(), 0);

    // 同一抑制窗口内收到的 /traffic 样本必须被忽略，避免双重计数。
    ledger.record_traffic_sample(
        TrafficSample {
            up_bytes_per_sec: 9999,
            down_bytes_per_sec: 9999,
        },
        t1 + 1,
    );

    // 第三次快照（下一小时）：c2 关闭，新连接 c3 出现（代理节点 JP-01）。
    let s3 = ConnectionSnapshot {
        connections: vec![
            make_conn(
                "c1",
                "api.example.com",
                "203.0.113.10",
                "DOMAIN-SUFFIX",
                &["HK-01", "PROXY"],
                150,
                450,
                "2025-05-10T14:10:00Z",
                Some("curl"),
            ),
            make_conn(
                "c3",
                "docs.example.org",
                "203.0.113.11",
                "DOMAIN-SUFFIX",
                &["JP-01", "PROXY"],
                200,
                0,
                "2025-05-10T15:05:00Z",
                Some("browser"),
            ),
        ],
        ..ConnectionSnapshot::default()
    };
    ledger.record_snapshot(&s3, t2);
    assert_eq!(ledger.total_seen_connections(), 3);
    assert_eq!(ledger.closed_connections(), 1);
    assert_eq!(ledger.active_tracked_connections(), 2);

    let report = ledger.report(TrafficRange::Day, 0, t2);
    assert_eq!(report.range, TrafficRange::Day);
    assert_eq!(report.period_label, "2025-05-10");
    assert_eq!(report.buckets.len(), 24);

    // 14 点桶：c1(150+450=600 proxy) + c2(50+150=200 direct)
    assert_eq!(report.buckets[14].label, "14");
    assert_eq!(report.buckets[14].proxy_bytes, 600);
    assert_eq!(report.buckets[14].direct_bytes, 200);
    // 15 点桶：c3(200 proxy)
    assert_eq!(report.buckets[15].label, "15");
    assert_eq!(report.buckets[15].proxy_bytes, 200);
    assert_eq!(report.buckets[15].direct_bytes, 0);

    // 总量：up = 150 + 50 + 200 = 400, down = 450 + 150 + 0 = 600, total = 1000
    assert_eq!(report.upload_bytes, 400);
    assert_eq!(report.download_bytes, 600);
    assert_eq!(report.total_bytes, 1000);
    assert_eq!(report.proxy_bytes, 800);
    assert_eq!(report.direct_bytes, 200);
    assert_eq!(report.proxy_ratio_percent, 80);

    let bucket = ledger.report_for_bucket(TrafficRange::Day, 0, Some(14), t2);
    assert_eq!(bucket.buckets, report.buckets);
    assert_eq!(bucket.total_bytes, 800);
    assert_eq!(bucket.all_apps.len(), 2);
    let detail = ledger.detail_report(
        TrafficDimension::Apps,
        "curl",
        TrafficRange::Day,
        0,
        Some(14),
        t2,
    );
    assert_eq!(detail.total_bytes, 600);
    assert_eq!(detail.related_primary[0].name, "api.example.com");
    assert_eq!(detail.related_secondary[0].name, "HK-01");
    let other = ledger.detail_report(
        TrafficDimension::Apps,
        "curl",
        TrafficRange::Day,
        0,
        Some(15),
        t2,
    );
    assert_eq!(other.total_bytes, 0);
    assert!(other.related_primary.is_empty());

    // 三榜校验
    assert_eq!(report.total_app_count, 3);
    assert_eq!(
        report.top_apps,
        vec![
            TrafficRankItem {
                name: "curl".into(),
                total_bytes: 600,
            },
            TrafficRankItem {
                name: "Unknown".into(),
                total_bytes: 200,
            },
            TrafficRankItem {
                name: "browser".into(),
                total_bytes: 200,
            },
        ]
    );
    assert_eq!(report.total_domain_count, 3);
    assert_eq!(
        report.top_domains,
        vec![
            TrafficRankItem {
                name: "api.example.com".into(),
                total_bytes: 600,
            },
            TrafficRankItem {
                name: "192.0.2.20".into(),
                total_bytes: 200,
            },
            TrafficRankItem {
                name: "docs.example.org".into(),
                total_bytes: 200,
            },
        ]
    );
    assert_eq!(report.total_node_count, 3);
    assert_eq!(
        report.top_nodes,
        vec![
            TrafficRankItem {
                name: "HK-01".into(),
                total_bytes: 600,
            },
            TrafficRankItem {
                name: "DIRECT".into(),
                total_bytes: 200,
            },
            TrafficRankItem {
                name: "JP-01".into(),
                total_bytes: 200,
            },
        ]
    );
}

#[test]
fn ledger_records_traffic_sample_when_connections_stream_idle() {
    let mut ledger = TrafficLedger::new();
    let t0 = unix_utc(2025, 6, 1, 9, 0, 0);

    ledger.record_traffic_sample(
        TrafficSample {
            up_bytes_per_sec: 120,
            down_bytes_per_sec: 380,
        },
        t0,
    );
    // 随后进入连接页收到一次快照，在 3 秒抑制窗口内不重复计入流量样本。
    ledger.record_snapshot(&ConnectionSnapshot::default(), t0 + 10);
    ledger.record_traffic_sample(
        TrafficSample {
            up_bytes_per_sec: 1000,
            down_bytes_per_sec: 2000,
        },
        t0 + 12,
    );
    // 离开连接页超过抑制窗口后恢复补录。
    ledger.record_traffic_sample(
        TrafficSample {
            up_bytes_per_sec: 80,
            down_bytes_per_sec: 220,
        },
        t0 + 20,
    );

    let report = ledger.report(TrafficRange::Day, 0, t0 + 20);
    assert_eq!(report.upload_bytes, 200);
    assert_eq!(report.download_bytes, 600);
    assert_eq!(report.total_bytes, 800);
    assert_eq!(report.proxy_bytes, 800);
    assert_eq!(report.direct_bytes, 0);
    assert_eq!(report.proxy_ratio_percent, 100);
    assert_eq!(report.buckets[9].total_bytes(), 800);
}

#[test]
fn day_week_month_reports_period_offset_and_leap_year_february() {
    let mut ledger = TrafficLedger::new();

    // 2024 年为闰年：2 月有 29 天；2024-02-29 为周四。
    let feb28 = unix_utc(2024, 2, 28, 10, 0, 0);
    let feb29 = unix_utc(2024, 2, 29, 22, 0, 0);
    let mar02 = unix_utc(2024, 3, 2, 8, 0, 0);

    let snap = |id: &str, up: u64, down: u64, direct: bool| ConnectionSnapshot {
        connections: vec![make_conn(
            id,
            "example.com",
            "",
            "MATCH",
            if direct { &["DIRECT"] } else { &["HK-01"] },
            up,
            down,
            "2024-02-29T00:00:00Z",
            Some("agent"),
        )],
        ..ConnectionSnapshot::default()
    };

    ledger.record_snapshot(&snap("d1", 10, 90, false), feb28);
    ledger.record_snapshot(&snap("d2", 20, 180, true), feb29);
    ledger.record_snapshot(&snap("d3", 30, 270, false), mar02);

    // Day：2024-03-02 与 offset = -2（2024-02-29）
    let day_now = ledger.report(TrafficRange::Day, 0, mar02);
    assert_eq!(day_now.period_label, "2024-03-02");
    assert_eq!(day_now.total_bytes, 300);
    assert_eq!(day_now.buckets[8].proxy_bytes, 300);

    let day_feb29 = ledger.report(TrafficRange::Day, -2, mar02);
    assert_eq!(day_feb29.period_label, "2024-02-29");
    assert_eq!(day_feb29.total_bytes, 200);
    assert_eq!(day_feb29.direct_bytes, 200);
    assert_eq!(day_feb29.buckets[22].direct_bytes, 200);

    // Week：2024-02-26 (Mon) ~ 2024-03-03 (Sun)，跨闰年 2 月底到 3 月初！
    let week = ledger.report(TrafficRange::Week, 0, mar02);
    assert_eq!(week.period_label, "2024-02-26 ~ 2024-03-03");
    assert_eq!(week.buckets.len(), 7);
    let labels: Vec<&str> = week.buckets.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "02-26", "02-27", "02-28", "02-29", "03-01", "03-02", "03-03"
        ]
    );
    assert_eq!(week.buckets[2].proxy_bytes, 100);
    assert_eq!(week.buckets[3].direct_bytes, 200);
    assert_eq!(week.buckets[5].proxy_bytes, 300);
    assert_eq!(week.total_bytes, 600);
    assert_eq!(week.proxy_ratio_percent, 67);

    // Week 翻页到上一周（2024-02-19 ~ 2024-02-25）
    let prev_week = ledger.report(TrafficRange::Week, -1, mar02);
    assert_eq!(prev_week.period_label, "2024-02-19 ~ 2024-02-25");
    assert_eq!(prev_week.total_bytes, 0);

    // Month：2024-03（31 天）翻页 -1 到闰年 2024-02（29 天），翻页 -13 到平年 2023-02（28 天）
    let mar_report = ledger.report(TrafficRange::Month, 0, mar02);
    assert_eq!(mar_report.period_label, "2024-03");
    assert_eq!(mar_report.buckets.len(), 31);
    assert_eq!(mar_report.buckets[1].label, "02");
    assert_eq!(mar_report.buckets[1].proxy_bytes, 300);

    let leap_feb = ledger.report(TrafficRange::Month, -1, mar02);
    assert_eq!(leap_feb.period_label, "2024-02");
    assert_eq!(leap_feb.buckets.len(), 29);
    assert_eq!(leap_feb.buckets[27].proxy_bytes, 100);
    assert_eq!(leap_feb.buckets[28].label, "29");
    assert_eq!(leap_feb.buckets[28].direct_bytes, 200);
    assert_eq!(leap_feb.total_bytes, 300);

    let common_feb = ledger.report(TrafficRange::Month, -13, mar02);
    assert_eq!(common_feb.period_label, "2023-02");
    assert_eq!(common_feb.buckets.len(), 28);
    assert_eq!(common_feb.buckets[27].label, "28");
}

#[test]
fn traffic_range_cycle_and_serde_roundtrip() -> serde_json::Result<()> {
    let range = TrafficRange::default();
    assert_eq!(range, TrafficRange::Day);
    assert_eq!(range.as_str(), "day");
    assert_eq!(range.to_string(), "day");
    assert_eq!(range.next(), TrafficRange::Week);
    assert_eq!(range.next().as_str(), "week");
    assert_eq!(range.next().next(), TrafficRange::Month);
    assert_eq!(range.next().next().as_str(), "month");
    assert_eq!(range.next().next().next(), TrafficRange::Day);

    let dns = DnsQueryRecord {
        id: 7,
        domain: "example.com".into(),
        record_type: "A".into(),
        answers: vec!["93.184.216.34".into()],
        delay_ms: 18,
        cached: false,
        route_tag: "proxy".into(),
        timestamp_rfc3339: "2025-05-10T12:00:00Z".into(),
    };
    let dns_json = serde_json::to_string(&dns)?;
    assert_eq!(serde_json::from_str::<DnsQueryRecord>(&dns_json)?, dns);

    // 验证 TrafficLedger 與 Top 截断（超过 10 个维度时保留 Top 10 且记录总数）+ JSON 往返。
    let mut ledger = TrafficLedger::new();
    let now = unix_utc(2025, 5, 10, 12, 0, 0);
    let mut conns = Vec::new();
    for i in 0..12u64 {
        conns.push(make_conn(
            &format!("id-{i}"),
            &format!("host-{i:02}.example.com"),
            "",
            "DOMAIN",
            &[&format!("NODE-{i:02}")],
            i + 1,
            (i + 1) * 10,
            "2025-05-10T12:00:00Z",
            Some(&format!("app-{i:02}")),
        ));
    }
    ledger.record_snapshot(
        &ConnectionSnapshot {
            connections: conns,
            ..ConnectionSnapshot::default()
        },
        now,
    );

    let encoded = serde_json::to_string(&ledger)?;
    let decoded: TrafficLedger = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, ledger);

    let report = decoded.report(TrafficRange::Day, 0, now);
    assert_eq!(report.total_app_count, 12);
    assert_eq!(report.total_domain_count, 12);
    assert_eq!(report.total_node_count, 12);
    assert_eq!(report.top_apps.len(), DEFAULT_TOP_LIMIT);
    assert_eq!(report.top_domains.len(), DEFAULT_TOP_LIMIT);
    assert_eq!(report.top_nodes.len(), DEFAULT_TOP_LIMIT);
    assert_eq!(report.top_apps[0].name, "app-11");
    assert_eq!(report.top_apps[0].total_bytes, 132);

    let report_json = serde_json::to_string(&report)?;
    assert_eq!(
        serde_json::from_str::<TrafficStatsReport>(&report_json)?,
        report
    );
    Ok(())
}

#[test]
fn ledger_prunes_hours_beyond_31_days_and_handles_counter_reset() {
    let mut ledger = TrafficLedger::new();
    let old_time = unix_utc(2025, 1, 1, 0, 0, 0);
    let recent_time = unix_utc(2025, 2, 10, 0, 0, 0);

    let snap_old = ConnectionSnapshot {
        connections: vec![make_conn(
            "c1",
            "old.example.com",
            "",
            "DOMAIN",
            &["HK-01"],
            100,
            200,
            "2025-01-01T00:00:00Z",
            Some("app"),
        )],
        ..ConnectionSnapshot::default()
    };
    ledger.record_snapshot(&snap_old, old_time);
    assert_eq!(
        ledger.report(TrafficRange::Day, 0, old_time).total_bytes,
        300
    );

    // 同一连接计数器意外回退时，不应触发负数溢出或重复累加。
    let snap_reset = ConnectionSnapshot {
        connections: vec![make_conn(
            "c1",
            "old.example.com",
            "",
            "DOMAIN",
            &["HK-01"],
            10,
            20,
            "2025-01-01T00:00:00Z",
            Some("app"),
        )],
        ..ConnectionSnapshot::default()
    };
    ledger.record_snapshot(&snap_reset, old_time + 5);
    assert_eq!(
        ledger.report(TrafficRange::Day, 0, old_time).total_bytes,
        300
    );

    // 超过 31 天写入新快照后，旧小时桶应被自动裁剪。
    let snap_new = ConnectionSnapshot {
        connections: vec![make_conn(
            "c2",
            "new.example.com",
            "",
            "DOMAIN",
            &["JP-01"],
            40,
            60,
            "2025-02-10T00:00:00Z",
            Some("app"),
        )],
        ..ConnectionSnapshot::default()
    };
    ledger.record_snapshot(&snap_new, recent_time);
    assert_eq!(ledger.report(TrafficRange::Day, 0, old_time).total_bytes, 0);
    assert_eq!(
        ledger.report(TrafficRange::Day, 0, recent_time).total_bytes,
        100
    );
}

#[test]
fn traffic_preferences_skip_paused_bytes_and_direct_connections() {
    let mut ledger = TrafficLedger::new();
    let now = unix_utc(2025, 1, 1, 1, 0, 0);
    let snapshot = |bytes| ConnectionSnapshot {
        connections: vec![
            make_conn(
                "a",
                "example.com",
                "",
                "MATCH",
                &["DIRECT"],
                bytes,
                0,
                "",
                None,
            ),
            make_conn(
                "b",
                "example.com",
                "",
                "MATCH",
                &["node"],
                bytes,
                0,
                "",
                None,
            ),
        ],
        ..Default::default()
    };
    ledger.record_filtered_snapshot(&snapshot(10), now, false, false);
    ledger.record_filtered_snapshot(&snapshot(20), now + 1, true, true);
    assert_eq!(ledger.report(TrafficRange::Day, 0, now + 1).total_bytes, 10);
    ledger.record_snapshot(&snapshot(25), now + 2);
    assert_eq!(ledger.report(TrafficRange::Day, 0, now + 2).total_bytes, 20);
}
