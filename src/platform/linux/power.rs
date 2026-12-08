//! Session-scoped idle/sleep inhibitor for Linux.
//!
//! Uses `systemd-inhibit` in block mode, which talks to logind over D-Bus as
//! the current user. No root privileges and no global daemon state are needed.
//! The inhibitor is held by a child process and released when that process is
//! killed during shutdown.

use std::process::{Child, Command, Stdio};

pub struct PowerInhibitor {
    child: Option<Child>,
}

impl PowerInhibitor {
    pub fn acquire() -> Self {
        if !command_exists("systemd-inhibit") {
            tracing::warn!(
                "systemd-inhibit not found; the system may sleep while displaying the grid"
            );
            return Self { child: None };
        }
        let child = Command::new("systemd-inhibit")
            .args([
                "--what=idle:sleep",
                "--who=Grid Display",
                "--why=Displaying a wall of live content",
                "--mode=block",
                "sleep",
                "infinity",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(child) => Self { child: Some(child) },
            Err(error) => {
                tracing::warn!(%error, "could not acquire a sleep inhibitor");
                Self { child: None }
            }
        }
    }

    /// Explicitly release the inhibitor. Used during shutdown because the
    /// process exits without running destructors.
    pub fn release(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for PowerInhibitor {
    fn drop(&mut self) {
        self.release();
    }
}

fn command_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}
