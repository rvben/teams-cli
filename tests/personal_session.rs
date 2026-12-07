#![cfg(any(target_os = "macos", target_os = "linux"))]
use assert_cmd::Command;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use tempfile::tempdir;

#[test]
fn personal_session_requires_consent_and_only_reads_the_selected_chat() {
    let tmp = tempdir().unwrap();
    let browser = tmp.path().join("chrome");
    fs::write(&browser, include_bytes!("js/personal-browser.cjs")).unwrap();
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).unwrap();
    let data = tmp.path().join("browser");
    let command = || {
        let mut cmd = Command::cargo_bin("teams").unwrap();
        cmd.env("XDG_CONFIG_HOME", tmp.path().join("config"))
            .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", &data)
            .env("TEAMS_DESKTOP_BROWSER", &browser)
            .env_remove("TEAMS_DESKTOP_HEADLESS_BROWSER")
            .args(["--json", "--profile", "personal-fixture"]);
        cmd
    };
    command()
        .args([
            "init",
            "--backend",
            "desktop",
            "--desktop-client",
            "dedicated",
            "--desktop-account",
            "personal",
            "--no-login",
        ])
        .assert()
        .success();
    command()
        .args(["desktop", "personal-session"])
        .assert()
        .failure();
    assert!(!data.exists());
    let listed = command()
        .args(["--yes", "chats", "list", "--limit", "1"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    let page: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(page["source"], "rendered_ui");
    let requests = [
        json!({"op":"history","chat":"48:notes"}),
        json!({"op":"chats"}),
        json!({"op":"open","chat":"48:notes"}),
        json!({"op":"history","chat":"48:notes"}),
        json!({"op":"history","chat":"19:other@thread.v2"}),
        json!({"op":"send","chat":"48:notes","body":"Offline test"}),
        json!({"op":"close"}),
    ];
    let input = requests
        .iter()
        .map(|value| format!("{value}\n"))
        .collect::<String>();
    let result = command()
        .args(["--yes", "desktop", "personal-session"])
        .write_stdin(input)
        .assert()
        .success();
    let replies: Vec<Value> = std::str::from_utf8(&result.get_output().stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        replies,
        vec![
            json!({"protocol":1}),
            json!({"error":"chat_not_selected"}),
            json!({"items":[{"id":"48:notes","topic":"Synthetic self-chat"}]}),
            json!({"opened":true}),
            json!({"items":[{"id":"111","body":{"contentType":"text","content":"Synthetic personal history"}}]}),
            json!({"error":"chat_not_selected"}),
            json!({"error":"read_only"})
        ]
    );
}

#[test]
fn work_session_uses_the_work_site_and_rejects_the_personal_command() {
    let tmp = tempdir().unwrap();
    let browser = tmp.path().join("chrome");
    fs::write(&browser, include_bytes!("js/personal-browser.cjs")).unwrap();
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).unwrap();
    let command = || {
        let mut cmd = Command::cargo_bin("teams").unwrap();
        cmd.env("XDG_CONFIG_HOME", tmp.path().join("config"))
            .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", tmp.path().join("browser"))
            .env("TEAMS_DESKTOP_BROWSER", &browser)
            .env("TEST_WORK_SESSION", "1")
            .env("TEST_VIEW_EXCEPTION", "1")
            .args(["--json", "--profile", "work-qa"]);
        cmd
    };
    command()
        .args([
            "init",
            "--backend",
            "desktop",
            "--desktop-client",
            "dedicated",
            "--desktop-account",
            "work-school",
            "--allow-send",
            "--no-login",
        ])
        .assert()
        .success();
    command()
        .args(["--yes", "desktop", "personal-session"])
        .assert()
        .failure();
    assert!(!tmp.path().join("browser").exists());
    let refused = command()
        .args(["chats", "list", "--limit", "1"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&refused.stderr).unwrap()["error"]["kind"],
        "confirmation_required"
    );
    assert!(!tmp.path().join("browser").exists());
    for (args, id) in [
        (vec!["--yes", "chats", "list", "--limit", "1"], "48:notes"),
        (
            vec![
                "--yes", "messages", "list", "--chat", "48:notes", "--limit", "1",
            ],
            "111",
        ),
    ] {
        let result = command().args(args).output().unwrap();
        assert!(result.status.success());
        let page: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(page["source"], "rendered_ui");
        assert_eq!(page["items"][0]["id"], id);
    }
    let unknown = command()
        .args([
            "--yes",
            "messages",
            "send",
            "--chat",
            "48:notes",
            "--body",
            "Synthetic",
        ])
        .output()
        .unwrap();
    assert!(!unknown.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&unknown.stderr).unwrap()["error"]["kind"],
        "unconfirmed"
    );
    let send = [
        "--yes",
        "messages",
        "send",
        "--chat",
        "48:notes",
        "--body",
        "Synthetic",
    ];
    let confirmed = command()
        .env_remove("TEST_VIEW_EXCEPTION")
        .args(send)
        .output()
        .unwrap();
    assert!(confirmed.status.success());
    let receipt: Value = serde_json::from_slice(&confirmed.stdout).unwrap();
    assert_eq!(receipt["chatId"], "48:notes");
    assert_eq!(receipt["id"], "112");
    let wrong = command()
        .env_remove("TEST_VIEW_EXCEPTION")
        .env("TEST_OTHER_CHAT", "1")
        .args(send)
        .output()
        .unwrap();
    assert!(!wrong.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&wrong.stderr).unwrap()["error"]["kind"],
        "unconfirmed"
    );
    let marker = tmp.path().join("visible");
    let mut login_cmd = std::process::Command::new(assert_cmd::cargo::cargo_bin("teams"));
    login_cmd
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", tmp.path().join("browser"))
        .env("TEAMS_DESKTOP_BROWSER", &browser)
        .env("TEST_LOGIN_MARKER", &marker)
        .args([
            "--json",
            "--profile",
            "work-qa",
            "--yes",
            "desktop",
            "work-session",
            "--visible",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut login = login_cmd.spawn().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !marker.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let busy = command()
        .args(["--yes", "desktop", "work-session", "--visible"])
        .output()
        .unwrap();
    assert!(!busy.status.success());
    let diagnostic: Value =
        serde_json::from_slice(&busy.stderr).expect("one structured sign-in diagnostic");
    assert!(
        diagnostic["error"]["message"]
            .as_str()
            .unwrap()
            .contains("already open")
    );
    use std::io::Write;
    login
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"op\":\"chats\"}\n")
        .unwrap();
    let result = login.wait_with_output().unwrap();
    assert!(result.status.success());
    assert_eq!(fs::read_to_string(&marker).unwrap(), "visible");
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .contains(r#"{"error":"sign_in"}"#)
    );
    let closed = marker.with_extension("closed");
    assert!(closed.exists());
    fs::remove_file(&marker).unwrap();
    fs::remove_file(&closed).unwrap();
    let mut interrupted = login_cmd.spawn().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !marker.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(marker.exists());
    interrupted.kill().unwrap();
    interrupted.wait().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !closed.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        closed.exists(),
        "the sign-in worker must close its browser when the CLI is killed"
    );
    let output = command()
        .args(["--yes", "desktop", "work-session"])
        .write_stdin("{\"op\":\"chats\"}\n{\"op\":\"open\",\"chat\":\"48:notes\"}\n{\"op\":\"send\",\"chat\":\"48:notes\",\"body\":\"Synthetic\"}\n{\"op\":\"close\"}\n")
        .output()
        .unwrap();
    assert!(output.status.success());
    let replies: Vec<Value> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(replies[0], json!({"protocol":1}));
    assert_eq!(replies[1]["items"][0]["id"], "48:notes");
    assert_eq!(replies[3], json!({"error":"unconfirmed"}));
}

#[test]
fn a_changed_profile_closes_the_session_before_reading_more_chat_data() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command as Process, Stdio};
    let tmp = tempdir().unwrap();
    let config = tmp.path().join("config/teams");
    fs::create_dir_all(&config).unwrap();
    let path = config.join("config.toml");
    let settings = "[profiles.qa]\nbackend='desktop'\ndesktop_client='dedicated'\ndesktop_account='personal'\n";
    fs::write(&path, settings).unwrap();
    let browser = tmp.path().join("chrome");
    fs::write(&browser, include_bytes!("js/personal-browser.cjs")).unwrap();
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Process::new(assert_cmd::cargo::cargo_bin!("teams"))
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", tmp.path().join("browser"))
        .env("TEAMS_DESKTOP_BROWSER", browser)
        .args([
            "--json",
            "--profile",
            "qa",
            "--yes",
            "desktop",
            "personal-session",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["protocol"], 1);
    fs::write(path, settings.replace("'personal'", "'work_school'")).unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{{\"op\":\"chats\"}}").unwrap();
    drop(input);
    line.clear();
    out.read_line(&mut line).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        json!({"error":"profile_changed"})
    );
}

#[test]
fn cold_navigation_waits_for_the_requested_document_before_reading() {
    let tmp = tempdir().unwrap();
    let browser = tmp.path().join("chrome");
    fs::write(&browser, include_bytes!("js/personal-browser.cjs")).unwrap();
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).unwrap();
    let command = || {
        let mut cmd = Command::cargo_bin("teams").unwrap();
        cmd.env("XDG_CONFIG_HOME", tmp.path())
            .env("TEST_COLD_NAVIGATION", "1")
            .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", tmp.path().join("data"))
            .env("TEAMS_DESKTOP_BROWSER", &browser)
            .args(["--json", "--profile", "cold"]);
        cmd
    };
    command()
        .args([
            "init",
            "--backend",
            "desktop",
            "--desktop-client",
            "on-demand",
            "--no-login",
        ])
        .assert()
        .success();
    command()
        .args(["--yes", "desktop", "personal-session"])
        .assert()
        .failure();
    command()
        .args([
            "--yes",
            "desktop",
            "personal-session",
            "--on-demand",
            "--expected-port",
            "19299",
        ])
        .assert()
        .failure();
    assert!(!tmp.path().join("data").exists());
    let result = command()
        .args(["--yes", "desktop", "personal-session", "--on-demand"])
        .write_stdin("{\"op\":\"chats\"}\n{\"op\":\"chats\"}\n")
        .assert()
        .success();
    let lines: Vec<Value> = std::str::from_utf8(&result.get_output().stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[1]["items"][0]["id"], "48:notes",
        "read waited for the requested navigation"
    );
}

#[test]
fn recordings_are_refused_on_a_dedicated_profile_before_the_browser_starts() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("browser");
    let command = || {
        let mut cmd = Command::cargo_bin("teams").unwrap();
        cmd.env("XDG_CONFIG_HOME", tmp.path().join("config"))
            .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", &data)
            .env("TEAMS_DESKTOP_BROWSER", tmp.path().join("missing-browser"))
            .args(["--json", "--profile", "work-fixture"]);
        cmd
    };
    command()
        .args([
            "init",
            "--backend",
            "desktop",
            "--desktop-client",
            "dedicated",
            "--desktop-account",
            "work-school",
            "--no-login",
        ])
        .assert()
        .success();
    let output = command()
        .args([
            "--yes",
            "messages",
            "recordings",
            "--chat",
            "19:meeting_fixture@thread.v2",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "unsupported");
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("rendered rows")
    );
    assert!(!data.exists(), "the refusal must not prepare a browser");
}
