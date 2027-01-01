use super::*;
use crate::db::tests::Temp;
use std::fs;

#[test]
fn versions_compare_numbers_and_require_three_parts() {
    assert!(Version::parse("v1.0.10").unwrap() > Version::parse("1.0.9").unwrap());
    assert_eq!(Version::parse("v2.1.0").unwrap().to_string(), "2.1.0");
    for text in ["1", "1.0", "1.0.0.1", "+1.0.0", "1..0", "v1.2.3-rc1", "1.2.3beta"] {
        assert_eq!(Version::parse(text), None);
    }
}

#[test]
fn a_page_can_only_announce_even_if_it_sends_github_assets() {
    let source = Source::Page {
        version_url: "https://example.org/version".into(),
        page_url: "https://example.org/pro".into(),
    };
    let prefix = "https://github.com/2tsoftwareapp/disk-timeline/releases/download/v1.2.3";
    let assets = ["Disk-Timeline-macOS.dmg", "Disk-Timeline-Setup.exe", "disk-timeline-linux-amd64.deb", "SHA256SUMS"]
        .map(|name| format!(r#"{{"name":"{name}","size":3,"browser_download_url":"{prefix}/{name}"}}"#)).join(",");
    let json = &format!(r#"{{"version":"1.2.3","notes":"Fixes","page_url":"https://evil.example",
        "tag_name":"v1.2.3","draft":false,"prerelease":false,"assets":[{assets}]}}"#);
    let current = Version::parse("1.0.9").unwrap();
    let Some(Update::GitHub { download, .. }) = Source::GitHub.answer(current, json).unwrap() else { panic!() };
    assert_eq!(download.is_some(), !cfg!(all(target_os = "linux", not(target_arch = "x86_64"))));
    let update = source.answer(current, json).unwrap().unwrap();
    // Exhaustive on purpose. Adding a download to the page must break this test.
    let Update::Page(Release { version, notes, page_url }) = update else { panic!() };
    assert_eq!(version.to_string(), "1.2.3");
    assert_eq!(notes, "Fixes");
    assert_eq!(page_url, "https://example.org/pro");
    assert!(source.answer(version, json).unwrap().is_none());
    assert!(source.answer(current, r#"{"version":"1.2.3-beta","notes":""}"#).unwrap().is_none());
    assert!(source.answer(current, r#"{"version":"oops","notes":""}"#).is_err());
}

#[test]
fn github_checks_stable_newer_releases_only() {
    let current = Version::parse("1.0.9").unwrap();
    let json = r#"{"tag_name":"v1.0.10","draft":false,"prerelease":false,"body":"one\ntwo","assets":[]}"#;
    let Some(Update::GitHub { release, download: None }) = Source::GitHub.answer(current, json).unwrap() else { panic!() };
    assert_eq!(release.notes, "one\ntwo");
    assert_eq!(release.version.to_string(), "1.0.10");
    for answer in [json.replacen("false", "true", 1), json.replace("prerelease\":false", "prerelease\":true"),
                   json.replace("1.0.10", "2.0.0-rc.1"), json.replace("1.0.10", "1.0.8")] {
        assert!(Source::GitHub.answer(current, &answer).unwrap().is_none());
    }
    for broken in ["oops", "{}", "[]", r#"{"tag_name":1}"#] {
        assert!(Source::GitHub.answer(current, broken).is_err());
    }
}

#[test]
fn checks_are_daily_and_skipping_does_not_hide_the_next_version() {
    let mut state = State::default();
    assert!(state.due(100));
    state.checked = Some(100);
    assert!(!state.due(100 + 86399));
    assert!(state.due(100 + 86400));
    assert!(state.due(99));
    state.auto = false;
    assert!(!state.due(99) && !state.due(100000));
    let skipped = Version::parse("1.0.9").unwrap();
    assert!(should_tell(&state, skipped));
    state.skipped = Some(skipped);
    assert!(!should_tell(&state, skipped));
    assert!(!should_tell(&state, Version::parse("1.0.8").unwrap()));
    assert!(should_tell(&state, Version::parse("1.0.10").unwrap()));
}

#[test]
fn state_is_separate_and_damage_resets_the_whole_file() {
    let dir = Temp::new("updates");
    let db = dir.0.join("db.sqlite");
    let file = dir.0.join("update");
    let settings = dir.0.join("settings");
    fs::write(&settings, "untouched").unwrap();
    assert_eq!(State::load(&db).unwrap(), State::default());
    let state = State { auto: false, checked: Some(123), skipped: Version::parse("1.2.3") };
    state.save(&db).unwrap();
    assert_eq!(State::load(&db).unwrap(), state);
    State::default().save(&db).unwrap();
    assert_eq!(State::load(&db).unwrap(), State::default());
    assert_eq!(fs::read_to_string(settings).unwrap(), "untouched");
    fs::write(&file, "future = ok\nunknown\nauto = 0\nchecked = 123\nskipped = v1.2.3").unwrap();
    assert_eq!(State::load(&db).unwrap(), state);
    for broken in ["checked = -1", "checked = abc", "skipped = bad", "auto = 2"] {
        fs::write(&file, format!("auto = 0\n{broken}")).unwrap();
        assert_eq!(State::load(&db).unwrap(), State::default());
    }
    fs::write(file, [0xff]).unwrap();
    assert_eq!(State::load(&db).unwrap(), State::default());
}

#[cfg(target_os = "macos")]
#[test]
fn signature_check_is_separate_from_opening_the_disk_image() {
    let path = std::path::Path::new("/tmp/a b.dmg");
    let command = signature_check(path);
    assert_eq!(command.get_program(), "/usr/sbin/spctl");
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(args, ["-a", "-t", "open", "--context", "context:primary-signature", "/tmp/a b.dmg"]);
}
