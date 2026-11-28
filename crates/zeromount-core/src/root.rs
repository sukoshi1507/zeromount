// SPDX-License-Identifier: MIT
//! Runs the root helper through `sudo -S`, with the password typed in the application. No shell is involved and
//! the password never appears in an argument, an environment variable or a log. Each run is its own thread: the
//! screen polls the job. The helper prints one JSON line: {"ok":true,...} or {"ok":false,"error":"..."}.

use crate::paths::HELPER;
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use zeroize::Zeroize;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Ok(Value),
    PasswordRefused,
    /// sudo refused to run because the app is in a sandbox that sets "no new privileges".
    Sandboxed,
    Failed(String),
}

/// True when this process may not gain privileges (`NoNewPrivs: 1`), as in the OS's per-app sandbox: sudo cannot
/// give root there.
pub fn no_new_privs() -> bool {
    std::fs::read_to_string("/proc/self/status").map(|t| parse_no_new_privs(&t)).unwrap_or(false)
}

fn parse_no_new_privs(status: &str) -> bool {
    status.lines().find_map(|l| l.strip_prefix("NoNewPrivs:")).is_some_and(|v| v.trim() == "1")
}

/// The command used to get root: "sudo", or the path given with `--sudo` when it is a sudo. The launcher passes
/// `--sudo sudo` so that the OS knows from the `Exec` line that this app asks for root.
pub fn sudo_command(requested: Option<&str>) -> String {
    match requested {
        Some(c) if std::path::Path::new(c).file_name().is_some_and(|n| n == "sudo") => c.to_owned(),
        _ => "sudo".to_owned(),
    }
}

pub struct RootJob {
    rx: Receiver<Outcome>,
    pub result: Option<Outcome>,
}

impl RootJob {
    /// True when the job has just finished.
    pub fn poll(&mut self) -> bool {
        if self.result.is_none() {
            if let Ok(r) = self.rx.try_recv() {
                self.result = Some(r);
                return true;
            }
        }
        false
    }
}

/// Reads sudo's and the helper's answers.
pub fn interpret(status_ok: bool, stdout: &str, stderr: &str) -> Outcome {
    if let Some(v) = stdout.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()) {
        return if v["ok"].as_bool() == Some(true) {
            Outcome::Ok(v)
        } else {
            Outcome::Failed(v["error"].as_str().unwrap_or("failed").to_owned())
        };
    }
    let e = stderr.to_lowercase();
    if e.contains("no new privileges") {
        return Outcome::Sandboxed;
    }
    if e.contains("try again") || e.contains("incorrect password") || e.contains("no password was provided") || e.contains("authentication failure") {
        return Outcome::PasswordRefused;
    }
    if e.contains("not in the sudoers") || e.contains("not allowed") {
        return Outcome::Failed("this user may not use sudo".into());
    }
    let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    if status_ok {
        Outcome::Failed("the helper gave no answer".into())
    } else if last.is_empty() {
        Outcome::Failed("could not run the helper".into())
    } else {
        Outcome::Failed(last.chars().take(80).collect())
    }
}

/// Runs `sudo -S -k -p "" HELPER args...` on its own thread. `password` is wiped before this returns.
pub fn spawn(sudo: &str, password: &mut String, args: &[&str], timeout: Duration) -> RootJob {
    spawn_command(Command::new(sudo), &["-S", "-k", "-p", "", HELPER], password, args, timeout)
}

pub fn spawn_command(mut cmd: Command, prefix: &[&str], password: &mut String, args: &[&str], timeout: Duration) -> RootJob {
    let (tx, rx) = mpsc::channel();
    cmd.args(prefix).args(args).env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut input = std::mem::take(password);
    input.push('\n');
    password.zeroize();
    std::thread::spawn(move || {
        let outcome = (|| {
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Outcome::Failed("sudo is not installed".into()),
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(input.as_bytes());
            }
            input.zeroize();
            let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
            let t_out = std::thread::spawn(move || {
                let mut s = String::new();
                let _ = out.read_to_string(&mut s);
                s
            });
            let t_err = std::thread::spawn(move || {
                let mut s = String::new();
                let _ = err.read_to_string(&mut s);
                s
            });
            let start = Instant::now();
            let status = loop {
                match child.try_wait() {
                    Ok(Some(s)) => break s,
                    Ok(None) if start.elapsed() > timeout => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Outcome::Failed("timed out".into());
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => return Outcome::Failed(e.to_string()),
                }
            };
            interpret(status.success(), &t_out.join().unwrap_or_default(), &t_err.join().unwrap_or_default())
        })();
        let _ = tx.send(outcome);
    });
    RootJob { rx, result: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_understood() {
        assert_eq!(interpret(true, "noise\n{\"ok\":true,\"x\":1}\n", ""), Outcome::Ok(serde_json::json!({"ok": true, "x": 1})));
        assert_eq!(interpret(true, "{\"ok\":false,\"error\":\"nothing to mount\"}\n", ""), Outcome::Failed("nothing to mount".into()));
        assert_eq!(interpret(false, "", "Sorry, try again.\nsudo: no password was provided\n"), Outcome::PasswordRefused);
        assert_eq!(interpret(false, "", "sukoshi is not in the sudoers file."), Outcome::Failed("this user may not use sudo".into()));
        assert_eq!(interpret(false, "", ""), Outcome::Failed("could not run the helper".into()));
        let boxed = "sudo: The \"no new privileges\" flag is set, which prevents sudo from running as root.\nsudo: If sudo is running in a container, you may need to adjust the container configuration to disable the flag.\n";
        assert_eq!(interpret(false, "", boxed), Outcome::Sandboxed);
        assert_eq!(interpret(true, "", ""), Outcome::Failed("the helper gave no answer".into()));
    }

    fn run(script: &str, password: &str) -> (Outcome, String) {
        let mut pw = password.to_string();
        let mut cmd = Command::new("sh");
        cmd.arg("-c");
        let mut job = spawn_command(cmd, &[script], &mut pw, &[], Duration::from_secs(10));
        while !job.poll() {
            std::thread::sleep(Duration::from_millis(10));
        }
        (job.result.unwrap(), pw)
    }

    #[test]
    fn password_goes_to_stdin_and_is_wiped() {
        let (o, left) = run(r#"read p; if [ "$p" = secret ]; then echo '{"ok":true}'; else echo 'Sorry, try again.' >&2; exit 1; fi"#, "secret");
        assert_eq!(o, Outcome::Ok(serde_json::json!({"ok": true})));
        assert!(left.is_empty());
        let (o, _) = run(r#"read p; if [ "$p" = secret ]; then echo '{"ok":true}'; else echo 'Sorry, try again.' >&2; exit 1; fi"#, "nope");
        assert_eq!(o, Outcome::PasswordRefused);
    }

    #[test]
    fn a_hung_helper_times_out() {
        let mut pw = String::new();
        let mut cmd = Command::new("sh");
        cmd.arg("-c");
        let mut job = spawn_command(cmd, &["sleep 5"], &mut pw, &[], Duration::from_millis(200));
        while !job.poll() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(job.result, Some(Outcome::Failed("timed out".into())));
    }

    #[test]
    fn the_sandbox_flag_is_read_from_proc_status() {
        assert!(parse_no_new_privs("Name:\tx\nNoNewPrivs:\t1\nSeccomp:\t0\n"));
        assert!(!parse_no_new_privs("Name:\tx\nNoNewPrivs:\t0\n"));
        assert!(!parse_no_new_privs("Name:\tx\n"));
    }

    #[test]
    fn only_a_sudo_is_accepted_as_the_elevation_command() {
        assert_eq!(sudo_command(None), "sudo");
        assert_eq!(sudo_command(Some("sudo")), "sudo");
        assert_eq!(sudo_command(Some("/usr/bin/sudo")), "/usr/bin/sudo");
        assert_eq!(sudo_command(Some("rm")), "sudo", "anything else is ignored");
        assert_eq!(sudo_command(Some("/tmp/evil")), "sudo");
    }
}
