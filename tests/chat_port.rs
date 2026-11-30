#![cfg(any(target_os = "linux", target_os = "macos"))]
use assert_cmd::cargo::CommandCargoExt;
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tempfile::tempdir;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn authenticated_local_port_serves_only_its_on_demand_profile() {
    let tmp = tempdir().unwrap();
    let browser = tmp.path().join("chrome");
    fs::write(&browser, include_bytes!("js/personal-browser.cjs")).unwrap();
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let command = |profile: &str| {
        let mut cmd = Command::cargo_bin("teams").unwrap();
        cmd.env("XDG_CONFIG_HOME", tmp.path().join("config"))
            .env("TEAMS_DESKTOP_BROWSER_DATA_DIR", tmp.path().join("browser"))
            .env("TEAMS_DESKTOP_BROWSER", &browser)
            .env("TEST_WORK_SESSION", "1")
            .args(["--json", "--profile", profile]);
        cmd
    };
    for name in ["work-test", "other-test"] {
        let status = command(name)
            .args([
                "init",
                "--backend",
                "desktop",
                "--desktop-client",
                "on-demand",
                "--desktop-account",
                "work-school",
                "--desktop-port",
                &port.to_string(),
                "--allow-send",
                "--no-login",
            ])
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
    }
    let call = |name: &str, args: &[&str]| {
        command(name)
            .args(["--yes", "--via-chat-port"])
            .args(args)
            .output()
            .unwrap()
    };
    assert!(!call("work-test", &["chats", "list"]).status.success());
    let start = |allow_replies: bool| {
        let mut process = command("work-test");
        process.args(["--yes", "desktop", "chat-port"]);
        if allow_replies {
            process.arg("--allow-replies");
        }
        let mut server = Server(
            process
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut ready = String::new();
        BufReader::new(server.0.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        (server, serde_json::from_str::<Value>(&ready).unwrap())
    };
    let (mut server, ready) = start(false);
    assert_eq!(ready["port"], port);
    assert_eq!(ready["allow_replies"], false);
    let mut stranger = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stranger
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stranger
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    drop(stranger);
    assert!(!call("other-test", &["chats", "list"]).status.success());
    for (args, id) in [
        (vec!["chats", "list", "--limit", "1"], "48:notes"),
        (
            vec!["messages", "list", "--chat", "48:notes", "--limit", "1"],
            "111",
        ),
    ] {
        let out = call("work-test", &args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let page: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(page["source"], "rendered_ui");
        assert_eq!(page["items"][0]["id"], id);
    }
    let send = call(
        "work-test",
        &[
            "messages", "send", "--chat", "48:notes", "--body", "fixture",
        ],
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&send.stderr).unwrap()["error"]["kind"],
        "read_only"
    );
    let dir = tmp.path().join("browser").join(port.to_string());
    let record = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("chat-port-"))
        .unwrap()
        .path();
    let bytes = fs::read(&record).unwrap();
    let mut tampered: Value = serde_json::from_slice(&bytes).unwrap();
    tampered["token"][0] = ((tampered["token"][0].as_u64().unwrap() + 1) % 256).into();
    fs::write(&record, serde_json::to_vec(&tampered).unwrap()).unwrap();
    assert!(!call("work-test", &["chats", "list"]).status.success());
    fs::write(&record, bytes).unwrap();
    drop(server.0.stdin.take());
    assert!(server.0.wait().unwrap().success());
    assert!(!record.exists());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    let (mut writable, ready) = start(true);
    assert_eq!(ready["allow_replies"], true);
    let sent = call(
        "work-test",
        &[
            "messages",
            "send",
            "--chat",
            "48:notes",
            "--body",
            "synthetic reply",
        ],
    );
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&sent.stdout).unwrap()["delivery_state"],
        "submitted"
    );
    drop(writable.0.stdin.take());
    assert!(writable.0.wait().unwrap().success());
}
