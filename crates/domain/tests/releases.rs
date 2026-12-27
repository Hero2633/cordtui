use cordtui_domain::{CoreRuntimeInfo, release::*};

#[test]
fn only_numeric_stable_releases_are_discoverable() {
    for raw in ["v0.1.1+3", "0.1.1%2B3", "v0.1.1%2b3"] {
        assert_eq!(Version::parse(raw), Version::parse("0.1.1+3"));
        assert_eq!(Version::parse(raw).unwrap().build, Some(3));
    }
    for raw in [
        "v1.0.0-beta.1",
        "v1.0.0+rc",
        "v1.0.0-alpha",
        "v1.0.0-RC1",
        "nightly",
        "v1.0.0+nightly",
        "v1.0.0+3+4",
        "v1.0.0%252B3",
        "v1.0",
        "v1.0.0-",
        "v1.0.0+",
        "v1.0.0.4",
        "1.0.0/extra",
        "v1.00.0",
        "main",
    ] {
        assert!(Version::parse(raw).is_none(), "{raw}");
    }
}

#[test]
fn numeric_build_requires_evidence_and_does_not_imply_a_downgrade() {
    use VersionStatus::*;
    let status = |a, b| compare(Component::Concord, a, b);
    assert_eq!(status("0.1.1", "v0.1.1+3"), Unverified);
    assert_eq!(status("0.1.1+3", "v0.1.1%2B3"), Current);
    assert_eq!(status("0.1.1+3", "v0.1.1+10"), UpdateAvailable);
    assert_eq!(status("0.1.1+10", "v0.1.1+3"), Newer);
    assert_eq!(status("0.1.10", "v0.1.1+10"), Newer);
    assert_eq!(status("0.1.1", "v0.2.0+3"), UpdateAvailable);
    assert_eq!(status("unknown", "v0.2.0"), Unverified);
}

#[test]
fn hash_matches_only_the_running_binary_and_base_version() {
    let mut runtime = CoreRuntimeInfo::default();
    let latest = Release {
        tag: "v0.1.1+3".into(),
        digests: vec!["a".repeat(64)],
    };
    assert_eq!(core_tag("0.1.1", &runtime, Some(&latest)), "0.1.1");
    runtime.core_sha256 = Some("a".repeat(64));
    assert_eq!(core_tag("0.1.1", &runtime, Some(&latest)), "v0.1.1+3");
    assert_eq!(core_tag("0.1.2", &runtime, Some(&latest)), "0.1.2");
    runtime.core_sha256 = Some("b".repeat(64));
    assert_eq!(core_tag("0.1.1", &runtime, Some(&latest)), "0.1.1");
    runtime.core_release = Some("v0.1.1+2".into());
    assert_eq!(core_tag("0.1.1", &runtime, Some(&latest)), "v0.1.1+2");
}

#[test]
fn old_daemons_never_imply_a_matching_pair() {
    let old: CoreRuntimeInfo = serde_json::from_str(r#"{"engine_state":"running"}"#).unwrap();
    assert_eq!(
        pair_status("0.1.2", old.daemon_version.as_deref()),
        PairStatus::Unknown
    );
    assert_eq!(pair_status("0.1.2", Some("v0.1.2")), PairStatus::Match);
    assert_eq!(pair_status("0.1.2", Some("0.1.1")), PairStatus::Mismatch);
}

#[test]
fn failed_checks_leave_each_sources_last_good_result_intact() {
    let mut app = Check::default();
    let mut core = Check::default();
    let good = Release {
        tag: "v1.2.3".into(),
        digests: vec![],
    };
    assert_eq!(app.delay(123), 0);
    app.finish(Ok(good.clone()), 123);
    assert_eq!(app.delay(124), 86_399);
    assert_eq!(app.delay(123 + 86_400), 0);
    core.finish(Err(CheckError::Network), 124);
    assert!(core.delay(125) > 0);
    assert_eq!(core.success_at, None);
    assert_eq!(app.error, None);
    app.finish(Err(CheckError::NoStableRelease), 126);
    assert_eq!(app.latest, Some(good));
    assert_eq!(app.success_at, Some(123));
    assert_eq!(app.error, Some(CheckError::NoStableRelease));
    assert_eq!(app.delay(100), 0);
}
