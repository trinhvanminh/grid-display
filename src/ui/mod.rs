//! Shared UI models, HTML overlays and the platform-neutral draw list.

pub mod menu;
pub mod prompt;
pub mod renderer;
pub mod toast;

use crate::core::events::{MenuCommand, OverlayMessage};

/// Parse the JSON sent by the overlay webviews through wry's IPC.
pub fn parse_overlay_message(json: &str) -> Option<OverlayMessage> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    match value.get("type")?.as_str()? {
        "menu" => MenuCommand::from_id(value.get("command")?.as_str()?).map(OverlayMessage::Menu),
        "prompt" => {
            let values = value
                .get("values")?
                .as_array()?
                .iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect();
            Some(OverlayMessage::PromptOk(values))
        }
        "cancel" => Some(OverlayMessage::PromptCancel),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_menu_and_prompt_messages() {
        assert!(matches!(
            parse_overlay_message(r#"{"type":"menu","command":"grid"}"#),
            Some(OverlayMessage::Menu(MenuCommand::GridSize))
        ));
        match parse_overlay_message(r#"{"type":"prompt","values":["a","b"]}"#) {
            Some(OverlayMessage::PromptOk(values)) => assert_eq!(values, vec!["a", "b"]),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            parse_overlay_message(r#"{"type":"cancel"}"#),
            Some(OverlayMessage::PromptCancel)
        ));
        assert!(parse_overlay_message("not json").is_none());
    }
}
