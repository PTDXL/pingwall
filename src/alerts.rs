//! Side effects of status changes: desktop popups, sounds, email and log files.

use crate::config::Config;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn popup(title: &str, body: &str, close_after: Option<u32>) {
    let mut cmd = Command::new("notify-send");
    cmd.arg("--app-name=PingWall").arg("--icon=network-workgroup");
    if let Some(s) = close_after {
        cmd.arg(format!("--expire-time={}", s * 1000));
    }
    let _ = cmd
        .arg(title)
        .arg(body)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(reap);
}

fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Play a sound file. Falls back to the freedesktop theme sound when `file` is empty.
pub fn play_sound(file: &str, up: bool) {
    let path = if file.trim().is_empty() {
        let name = if up { "complete.oga" } else { "dialog-warning.oga" };
        PathBuf::from("/usr/share/sounds/freedesktop/stereo").join(name)
    } else {
        PathBuf::from(file.trim())
    };
    if !path.exists() {
        return;
    }
    std::thread::spawn(move || {
        for player in ["pw-play", "paplay", "aplay"] {
            if let Ok(st) = Command::new(player)
                .arg(&path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                if st.success() {
                    return;
                }
            }
        }
    });
}

pub fn send_email(cfg: &Config, subject: String, body: String) -> std::sync::mpsc::Receiver<Result<(), String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let cfg = cfg.clone();
    std::thread::spawn(move || {
        let _ = tx.send(send_email_blocking(&cfg, &subject, &body));
    });
    rx
}

fn send_email_blocking(cfg: &Config, subject: &str, body: &str) -> Result<(), String> {
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::{Message, SmtpTransport, Transport};

    if cfg.smtp_server.trim().is_empty() {
        return Err("No SMTP server configured".into());
    }
    let msg = Message::builder()
        .from(cfg.email_from.parse().map_err(|e| format!("From address: {e}"))?)
        .to(cfg.email_to.parse().map_err(|e| format!("Recipient address: {e}"))?)
        .subject(subject)
        .body(body.to_string())
        .map_err(|e| e.to_string())?;
    let server = cfg.smtp_server.trim();
    let builder = if cfg.smtp_starttls {
        SmtpTransport::starttls_relay(server).map_err(|e| e.to_string())?
    } else if cfg.smtp_port == 465 {
        SmtpTransport::relay(server).map_err(|e| e.to_string())?
    } else {
        SmtpTransport::builder_dangerous(server)
    };
    let mut builder = builder
        .port(cfg.smtp_port)
        .timeout(Some(std::time::Duration::from_secs(20)));
    if !cfg.smtp_user.trim().is_empty() {
        builder = builder.credentials(Credentials::new(
            cfg.smtp_user.trim().to_string(),
            cfg.smtp_password.clone(),
        ));
    }
    builder.build().send(&msg).map(|_| ()).map_err(|e| e.to_string())
}

fn safe_name(host: &str) -> String {
    host.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

fn append(dir: &Path, file: &str, line: &str) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(file))
    {
        let _ = writeln!(f, "{line}");
    }
}

pub fn log_output(cfg: &Config, host: &str, line: &str) {
    if cfg.log_output && !cfg.log_folder.is_empty() {
        let date = jiff::ZonedDateTime::now().strftime("%Y-%m-%d");
        append(Path::new(&cfg.log_folder), &format!("{}.txt", safe_name(host)), &format!("{date} {line}"));
    }
}

pub fn log_status(cfg: &Config, host: &str, alias: &str, status: &str) {
    if cfg.log_status && !cfg.log_folder.is_empty() {
        let ts = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S");
        append(
            Path::new(&cfg.log_folder),
            "pingwall-status.txt",
            &format!("{ts}\t{host}\t{alias}\t{status}"),
        );
    }
}

pub fn check_folder_writable(folder: &str) -> Result<(), String> {
    let p = Path::new(folder);
    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    let t = p.join(".pingwall-write-test");
    std::fs::write(&t, b"x").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(t);
    Ok(())
}
