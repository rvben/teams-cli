//! One browser child, controlled exclusively through inherited descriptors.
use crate::error::AppError;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn failed() -> AppError {
    AppError::Desktop(
        "The dedicated Teams browser stopped responding. Reconnect to browser chats.".into(),
    )
}

fn landing_url(work_school: bool) -> &'static str {
    if work_school {
        "https://teams.microsoft.com/v2/"
    } else {
        "https://teams.live.com/v2/"
    }
}

fn command(executable: &Path, profile: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--window-size=1100,820",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub(super) enum Session {
    SignIn(Child),
    Hidden(Browser),
}

impl Session {
    pub fn launch(
        executable: &Path,
        profile: &Path,
        visible: bool,
        work_school: bool,
    ) -> Result<Self, AppError> {
        if visible {
            let child = command(executable, profile)
                .args(["--new-window", landing_url(work_school)])
                .spawn()?;
            return Ok(Self::SignIn(child));
        }
        Ok(Self::Hidden(Browser::launch(
            executable,
            profile,
            work_school,
        )?))
    }

    pub fn view(&mut self, action: &Value) -> Result<Value, AppError> {
        match self {
            Self::Hidden(browser) => browser.view(action),
            Self::SignIn(_) => Ok(json!({"error":"sign_in"})),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Self::SignIn(child) = self
            && matches!(child.try_wait(), Ok(None))
        {
            // SAFETY: this unreaped child is the browser we started for sign-in.
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
            finish_child(child);
        }
    }
}

pub(super) struct Browser {
    child: Child,
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    next: u64,
    session: String,
    work_school: bool,
}

impl Browser {
    pub fn launch(executable: &Path, profile: &Path, work_school: bool) -> Result<Self, AppError> {
        let (writer, child_in) = UnixStream::pair()?;
        let (reader, child_out) = UnixStream::pair()?;
        writer.set_write_timeout(Some(Duration::from_secs(5)))?;
        reader.set_read_timeout(Some(Duration::from_secs(18)))?;
        // Reserve source descriptors outside the two destination slots before forking.
        fn reserve(stream: &UnixStream) -> std::io::Result<File> {
            // SAFETY: fcntl duplicates a live descriptor. File owns the duplicate.
            let fd = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 5) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(unsafe { File::from_raw_fd(fd) })
        }
        let input = reserve(&child_in)?;
        let output = reserve(&child_out)?;
        let mut command = command(executable, profile);
        command.args([
            "--remote-debugging-pipe",
            "--headless=new",
            "--no-startup-window",
        ]);
        // SAFETY: only async-signal-safe dup2 runs between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(input.as_raw_fd(), 3) < 0 || libc::dup2(output.as_raw_fd(), 4) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut browser = Self {
            child: command.spawn()?,
            writer,
            reader: BufReader::new(reader),
            next: 0,
            session: String::new(),
            work_school,
        };
        let created =
            browser.request("Target.createTarget", json!({"url":"about:blank"}), false)?;
        let target = created["targetId"].as_str().ok_or_else(failed)?;
        let result = browser.request(
            "Target.attachToTarget",
            json!({"targetId":target,"flatten":true}),
            false,
        )?;
        browser.session = result["sessionId"].as_str().ok_or_else(failed)?.into();
        browser.request("Page.enable", json!({}), true)?;
        browser.request(
            "Page.setLifecycleEventsEnabled",
            json!({"enabled":true}),
            true,
        )?;
        let mut loaded = Vec::new();
        let navigation = browser.request_observing(
            "Page.navigate",
            json!({"url": landing_url(work_school)}),
            true,
            |event| {
                if let Some(document) = loaded_document(event) {
                    loaded.push(document);
                }
            },
        )?;
        let frame = navigation["frameId"].as_str().ok_or_else(failed)?;
        let loader = navigation["loaderId"].as_str().ok_or_else(failed)?;
        let expected = (browser.session.clone(), frame.to_owned(), loader.to_owned());
        let deadline = Instant::now() + Duration::from_secs(45);
        while !loaded.contains(&expected) {
            let event = browser.read_frame(deadline)?;
            if loaded_document(&event).as_ref() == Some(&expected) {
                break;
            }
        }
        Ok(browser)
    }

    pub fn view(&mut self, action: &Value) -> Result<Value, AppError> {
        // The caller supplies typed data. The executable page code is fixed at build time.
        let mut action = action.clone();
        action["workSchool"] = json!(self.work_school);
        let expression = format!("({})({})", include_str!("view.js"), action);
        let reply = self.request(
            "Runtime.evaluate",
            json!({"expression":expression,"returnByValue":true,"awaitPromise":true}),
            true,
        )?;
        if reply.get("exceptionDetails").is_none()
            && let Some(value) = reply["result"]
                .get("value")
                .filter(|value| value.is_object())
        {
            return Ok(value.clone());
        }
        let error = if action["op"] == "send" {
            "unconfirmed"
        } else {
            "page_busy"
        };
        Ok(json!({"error":error}))
    }

    fn request(&mut self, method: &str, params: Value, page: bool) -> Result<Value, AppError> {
        self.request_observing(method, params, page, |_| {})
    }

    fn request_observing(
        &mut self,
        method: &str,
        params: Value,
        page: bool,
        mut observe: impl FnMut(&Value),
    ) -> Result<Value, AppError> {
        self.next += 1;
        let mut req = json!({"id":self.next,"method":method,"params":params});
        if page {
            req["sessionId"] = json!(self.session);
        }
        serde_json::to_writer(&mut self.writer, &req).map_err(|_| failed())?;
        self.writer.write_all(&[0])?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let message = self.read_frame(deadline)?;
            observe(&message);
            if message["id"].as_u64() == Some(self.next) {
                if message.get("error").is_some() && method == "Runtime.evaluate" {
                    return Ok(json!({}));
                }
                return message.get("result").cloned().ok_or_else(failed);
            }
        }
    }

    fn read_frame(&mut self, deadline: Instant) -> Result<Value, AppError> {
        let mut frame = Vec::new();
        loop {
            let timeout = deadline
                .checked_duration_since(Instant::now())
                .filter(|t| !t.is_zero())
                .ok_or_else(failed)?;
            self.reader.get_ref().set_read_timeout(Some(timeout))?;
            let chunk = self.reader.fill_buf()?;
            if chunk.is_empty() {
                return Err(failed());
            }
            let end = chunk.iter().position(|byte| *byte == 0);
            let len = end.unwrap_or(chunk.len());
            if frame.len() + len >= 4 * 1024 * 1024 {
                return Err(failed());
            }
            frame.extend_from_slice(&chunk[..len]);
            self.reader.consume(len + usize::from(end.is_some()));
            if end.is_some() {
                break;
            }
        }
        serde_json::from_slice(&frame).map_err(|_| failed())
    }
}

fn loaded_document(event: &Value) -> Option<(String, String, String)> {
    let params = &event["params"];
    if event["method"] != "Page.lifecycleEvent" || params["name"] != "DOMContentLoaded" {
        return None;
    }
    Some((
        event["sessionId"].as_str()?.into(),
        params["frameId"].as_str()?.into(),
        params["loaderId"].as_str()?.into(),
    ))
}

impl Drop for Browser {
    fn drop(&mut self) {
        // Closing the pipe requests orderly shutdown so Chrome can flush the profile.
        let _ = self
            .writer
            .write_all(b"{\"id\":0,\"method\":\"Browser.close\"}\0");
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
        finish_child(&mut self.child);
    }
}

fn finish_child(child: &mut Child) {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let _ = child.kill();
    let _ = child.wait();
}
