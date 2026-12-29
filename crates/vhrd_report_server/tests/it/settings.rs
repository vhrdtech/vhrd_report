//! What a settings file may say.

use std::time::Duration;

use vhrd_report_inbox::Limits;
use vhrd_report_server::{Listen, Settings};

const KEY: &str = "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p";

fn parse(listen: &str, rest: &str) -> Result<Settings, String> {
    let text = format!("listen = '{listen}'\nfolder = '/reports'\nrecipient = '{KEY}'\n{rest}");
    Settings::parse(&text).map_err(|e| e.to_string())
}

#[test]
fn a_short_file_has_the_defaults() {
    let settings = parse("unix:/run/inbox.sock", "").expect("good settings");
    assert_eq!(settings.listen, Listen::Unix("/run/inbox.sock".into()));
    assert_eq!(settings.limits(), Limits::default());
    assert!(settings.origins.is_empty());
}

#[test]
fn every_limit_can_be_set() {
    let limits = "[limits]\naddress_hour = 1\naddress_day = 2\nnetwork_day = 6\nall_day = 3\nstored_mib = 4\nfree_mib = 7\nkept_days = 5";
    let settings = parse("systemd", limits).expect("good settings");
    assert_eq!(
        settings.limits(),
        Limits {
            address_hour: 1,
            address_day: 2,
            network_day: 6,
            all_day: 3,
            stored_len: 4 << 20,
            free_len: 7 << 20,
            kept: Duration::from_secs(5 * 24 * 60 * 60),
        }
    );
}

#[test]
fn only_the_own_computer_can_be_listened_on() {
    for good in ["127.0.0.1:8470", "[::1]:8470", "systemd"] {
        parse(good, "").expect(good);
    }
    for bad in [
        "0.0.0.0:8470",
        "192.0.2.1:80",
        "[::]:80",
        "unix:here",
        "8470",
        "",
    ] {
        let error = parse(bad, "").expect_err(bad);
        assert!(error.starts_with("settings, line 1: listen: "), "{error}");
    }
}

#[test]
fn an_origin_is_written_as_a_browser_does() {
    parse(
        "systemd",
        "origins = ['https://app.example', 'http://[::1]:8080']",
    )
    .expect("good");
    for bad in [
        "*",
        "app.example",
        "https://",
        "https://app.example/",
        "https://App.example",
    ] {
        parse("systemd", &format!("origins = ['{bad}']")).expect_err(bad);
    }
}

#[test]
fn an_error_names_the_line_and_never_shows_a_key() {
    let secret = "AGE-SECRET-KEY-1QQQQQQQQQ";
    for text in [
        format!("listen = 'systemd'\nfolder = '/reports'\nrecipient = '{secret}'"),
        format!("listen = 'systemd'\nfolder = '/reports'\nrecipient = {secret}"),
        format!("listen = 'systemd'\nfolder = '/reports'\nrecipient = '{secret}"),
    ] {
        let error = Settings::parse(&text).expect_err("bad").to_string();
        assert!(error.starts_with("settings, line 3: "), "{error}");
        assert!(!error.contains("QQQ"), "{error}");
    }
    for bad in [
        "unknown = 1",
        "[limits]\nall_day = 1000000",
        "[limits]\nother = 1",
    ] {
        parse("systemd", bad).expect_err(bad);
    }
    let no_key = "listen = 'systemd'\nfolder = '/reports'";
    assert!(Settings::parse(no_key).is_err());
    let relative = format!("listen = 'systemd'\nfolder = 'reports'\nrecipient = '{KEY}'");
    assert!(Settings::parse(&relative).is_err());
}
