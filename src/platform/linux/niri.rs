//! Honest Niri integration on Wayland.
//!
//! A Wayland client cannot embed another application's surface, and Niri does
//! not expose an absolute window placement protocol. What is possible is
//! picking a window with Niri's IPC and focusing it again later. Program cells
//! created this way are labelled as compositor-managed instead of pretending
//! they are embedded.

use std::io::Read;
use std::process::{Command, Stdio};

use anyhow::{anyhow, Context, Result};
use serde_json::Value;

use super::pick::PickControl;

#[derive(Clone, Debug)]
pub struct PickedWindow {
    pub target: String,
    pub title: String,
}

pub fn pick(control: &PickControl) -> Result<PickedWindow> {
    control.reset();
    let mut child = Command::new("niri")
        .args(["msg", "--json", "pick-window"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("starting niri msg pick-window")?;
    let mut stdout = child.stdout.take();
    control.set_child(child);

    let mut output = String::new();
    if let Some(mut pipe) = stdout.take() {
        pipe.read_to_string(&mut output).ok();
    }

    if let Some(mut child) = control.take_child() {
        let _ = child.wait();
    }
    if control.is_cancelled() {
        return Err(anyhow!("cancelled"));
    }
    let value: Value = serde_json::from_str(&output)
        .with_context(|| format!("parsing niri pick-window output: {output:?}"))?;
    let window = find_window(&value).ok_or_else(|| anyhow!("niri did not return a window"))?;
    Ok(window)
}

/// Focus a previously picked window by matching its stable app id or pid.
pub fn focus_target(target: &str) -> Result<String> {
    let parsed = if let Some(app) = target.strip_prefix("niri:app:") {
        Match::App(app.to_string())
    } else if let Some(pid) = target.strip_prefix("niri:pid:") {
        Match::Pid(pid.parse().unwrap_or(0))
    } else {
        return Err(anyhow!("not a niri target"));
    };

    let output = Command::new("niri")
        .args(["msg", "--json", "windows"])
        .output()
        .context("running niri msg windows")?;
    if !output.status.success() {
        return Err(anyhow!("niri msg windows failed"));
    }
    let value: Value = serde_json::from_slice(&output.stdout).context("parsing niri windows")?;
    let windows = collect_windows(&value);
    let found = windows
        .into_iter()
        .find(|window| match &parsed {
            Match::App(app) => window.app_id.as_deref() == Some(app.as_str()),
            Match::Pid(pid) => window.pid == Some(*pid),
        })
        .ok_or_else(|| anyhow!("window is no longer open"))?;

    let id = found.id.ok_or_else(|| anyhow!("window has no id"))?;
    let status = Command::new("niri")
        .args(["msg", "action", "focus-window", "--id", &id.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("running niri focus-window")?;
    if !status.success() {
        return Err(anyhow!("niri could not focus the window"));
    }
    Ok(found.title)
}

enum Match {
    App(String),
    Pid(u32),
}

#[derive(Clone, Debug, Default)]
struct WindowInfo {
    id: Option<u64>,
    app_id: Option<String>,
    title: String,
    pid: Option<u32>,
}

fn find_window(value: &Value) -> Option<PickedWindow> {
    let windows = collect_windows(value);
    let window = windows.into_iter().next()?;
    let target = match (&window.app_id, window.pid) {
        (Some(app), _) if !app.is_empty() => format!("niri:app:{app}"),
        (_, Some(pid)) => format!("niri:pid:{pid}"),
        _ => return None,
    };
    let title = if window.title.is_empty() {
        window
            .app_id
            .clone()
            .unwrap_or_else(|| "External window".to_string())
    } else {
        window.title
    };
    Some(PickedWindow { target, title })
}

fn collect_windows(value: &Value) -> Vec<WindowInfo> {
    let mut out = Vec::new();
    walk(value, &mut out);
    out
}

fn walk(value: &Value, out: &mut Vec<WindowInfo>) {
    match value {
        Value::Object(map) => {
            let has_identity =
                map.contains_key("app_id") || map.contains_key("pid") || map.contains_key("title");
            if has_identity && (map.contains_key("id") || map.contains_key("app_id")) {
                let info = WindowInfo {
                    id: map.get("id").and_then(Value::as_u64),
                    app_id: map
                        .get("app_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    title: map
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    pid: map
                        .get("pid")
                        .and_then(Value::as_u64)
                        .and_then(|pid| u32::try_from(pid).ok()),
                };
                if info.id.is_some() || info.app_id.is_some() {
                    out.push(info);
                }
            }
            for child in map.values() {
                walk(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(item, out);
            }
        }
        _ => {}
    }
}
