//! Cell model shared by every platform.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    Empty,
    Web,
    Program,
    /// A kind written by a future version; preserved but not rendered.
    Unknown,
}

impl CellKind {
    pub fn is_empty(self) -> bool {
        matches!(self, CellKind::Empty)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CellKind::Empty => "",
            CellKind::Web => "web",
            CellKind::Program => "app",
            CellKind::Unknown => "",
        }
    }
}

/// One cell of a layout.
///
/// Unknown JSON fields are kept in `extra` so a state file written by a newer
/// version survives a round-trip through this version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, flatten)]
    pub extra: Map<String, Value>,
}

impl Cell {
    pub fn kind(&self) -> CellKind {
        match self.kind.as_str() {
            "" => CellKind::Empty,
            "web" => CellKind::Web,
            "app" => CellKind::Program,
            _ => CellKind::Unknown,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.kind().is_empty() && self.target.trim().is_empty()
    }

    pub fn web(url: impl Into<String>) -> Self {
        Self {
            kind: "web".into(),
            target: url.into(),
            ..Self::default()
        }
    }

    pub fn program(path: impl Into<String>) -> Self {
        Self {
            kind: "app".into(),
            target: path.into(),
            ..Self::default()
        }
    }

    /// Clear content and the optional name.
    pub fn clear(&mut self) {
        self.kind.clear();
        self.target.clear();
        self.title.clear();
        self.extra.clear();
    }

    /// Name used in the caption; `None` when the caption must be hidden.
    pub fn caption(&self) -> Option<&str> {
        let title = self.title.trim();
        if title.is_empty() {
            None
        } else {
            Some(title)
        }
    }

    /// Best-effort display label used for external program cells.
    pub fn display_label(&self) -> String {
        if let Some(title) = self.caption() {
            return title.to_string();
        }
        match self.kind() {
            CellKind::Web => host_label(&self.target),
            CellKind::Program => program_label(&self.target),
            _ => String::new(),
        }
    }
}

/// Add `https://` when the user typed a bare host. Existing schemes are kept.
pub fn normalize_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("The address is empty.".to_string());
    }
    if has_scheme(trimmed) {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("https://{trimmed}"))
    }
}

/// Recognise the schemes a web cell can usefully open. Everything else is
/// treated as a host name so `example.com` and `localhost:8080` both become
/// HTTPS URLs instead of bogus schemes.
fn has_scheme(input: &str) -> bool {
    let Some((scheme, rest)) = input.split_once(':') else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "file" | "data" | "about" | "blob" | "view-source"
    )
}

fn host_label(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .trim_start_matches("www.");
    if host.is_empty() {
        url.to_string()
    } else {
        host.to_string()
    }
}

fn program_label(target: &str) -> String {
    let trimmed = target.trim_end_matches(['/', '\\']);
    let name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    name.strip_suffix(".exe").unwrap_or(name).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_normalization() {
        assert_eq!(normalize_url("example.com").unwrap(), "https://example.com");
        assert_eq!(
            normalize_url("http://example.com/a").unwrap(),
            "http://example.com/a"
        );
        assert_eq!(
            normalize_url("data:text/html,hi").unwrap(),
            "data:text/html,hi"
        );
        assert_eq!(
            normalize_url("localhost:8080").unwrap(),
            "https://localhost:8080"
        );
        assert_eq!(
            normalize_url("example.com:443/a").unwrap(),
            "https://example.com:443/a"
        );
        assert_eq!(
            normalize_url("  https://example.com  ").unwrap(),
            "https://example.com"
        );
        assert!(normalize_url("   ").is_err());
    }

    #[test]
    fn cell_roundtrip_preserves_unknown_fields() {
        let raw = r#"{"kind":"web","target":"https://a.test","title":"A","future":42}"#;
        let cell: Cell = serde_json::from_str(raw).unwrap();
        assert_eq!(cell.kind(), CellKind::Web);
        assert_eq!(cell.extra.get("future"), Some(&Value::from(42)));
        let json = serde_json::to_string(&cell).unwrap();
        assert!(json.contains("\"future\":42"));
    }

    #[test]
    fn unknown_kind_is_preserved() {
        let cell: Cell = serde_json::from_str(r#"{"kind":"hologram","target":"x"}"#).unwrap();
        assert_eq!(cell.kind(), CellKind::Unknown);
        assert_eq!(cell.kind, "hologram");
        let json = serde_json::to_string(&cell).unwrap();
        assert!(json.contains("hologram"));
    }

    #[test]
    fn clear_removes_name() {
        let mut cell = Cell::web("https://example.com");
        cell.title = "Example".into();
        assert_eq!(cell.caption(), Some("Example"));
        cell.clear();
        assert!(cell.is_empty());
        assert_eq!(cell.caption(), None);
    }

    #[test]
    fn labels_are_derived_when_no_name() {
        let web = Cell::web("https://www.example.com/path");
        assert_eq!(web.display_label(), "example.com");
        let app = Cell::program(r"C:\Program Files\Example\example.exe");
        assert_eq!(app.display_label(), "example");
        let app2 = Cell::program("/usr/bin/firefox");
        assert_eq!(app2.display_label(), "firefox");
    }
}
