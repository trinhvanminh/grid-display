//! WebView support shared definitions.

pub mod manager;

use crate::core::events::Key;

pub const CONTENT_SHORTCUTS_SCRIPT: &str = r#"
(function(){
  function send(key){
    if(window.ipc && typeof window.ipc.postMessage === 'function')
      window.ipc.postMessage(key);
  }
  window.addEventListener('keydown', function(event){
    if(event.isComposing || event.altKey || event.repeat) return;
    let key = null;
    if(event.key === 'F2') key = 'f2';
    else if(event.ctrlKey && (event.key === '+' || event.key === '=' ||
             event.code === 'Equal' || event.code === 'NumpadAdd')) key = 'zoom-in';
    else if(event.ctrlKey && (event.key === '-' || event.code === 'Minus' ||
             event.code === 'NumpadSubtract')) key = 'zoom-out';
    else if(event.ctrlKey && (event.key === '0' || event.code === 'Digit0' ||
             event.code === 'Numpad0')) key = 'zoom-reset';
    if(key && window.ipc && typeof window.ipc.postMessage === 'function'){
      event.preventDefault();
      event.stopImmediatePropagation();
      send(key);
    }
  }, true);
})();
"#;

pub fn parse_content_shortcut(message: &str) -> Option<(Key, bool)> {
    match message {
        "f2" => Some((Key::F2, false)),
        "zoom-in" => Some((Key::ZoomIn, true)),
        "zoom-out" => Some((Key::ZoomOut, true)),
        "zoom-reset" => Some((Key::ZoomReset, true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_supported_content_shortcuts() {
        assert_eq!(parse_content_shortcut("f2"), Some((Key::F2, false)));
        assert_eq!(parse_content_shortcut("zoom-in"), Some((Key::ZoomIn, true)));
        assert_eq!(
            parse_content_shortcut("zoom-out"),
            Some((Key::ZoomOut, true))
        );
        assert_eq!(
            parse_content_shortcut("zoom-reset"),
            Some((Key::ZoomReset, true))
        );
        assert_eq!(parse_content_shortcut("quit"), None);
    }
}
