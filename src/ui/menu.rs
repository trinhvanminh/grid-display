//! Dark HTML context menu rendered inside the app window. Using a WebView
//! overlay gives identical styling on Windows and Linux, which native Win32 and
//! GTK menus cannot provide consistently.

use crate::core::config::{
    COLOR_MENU_BG, COLOR_MENU_DISABLED, COLOR_MENU_SELECTED, COLOR_MENU_TEXT, MENU_FONT_SIZE,
};
use crate::core::events::MenuRequest;
use crate::ui::renderer::html;

fn css_color(color: crate::core::config::Color, alpha: f64) -> String {
    format!(
        "rgba({},{},{},{})",
        color.r,
        color.g,
        color.b,
        if color.a == 255 {
            alpha
        } else {
            color.a as f64 / 255.0
        }
    )
}

pub fn build_html(request: &MenuRequest) -> String {
    let items = request
        .items
        .iter()
        .map(|item| {
            let separator = if item.command.separator_before() {
                "<div class=\"sep\"></div>"
            } else {
                ""
            };
            let class = if item.enabled {
                "item"
            } else {
                "item disabled"
            };
            let aria = if item.enabled { "false" } else { "true" };
            format!(
                "{separator}<div class=\"{class}\" role=\"menuitem\" tabindex=\"0\" \
                 data-command=\"{}\" aria-disabled=\"{aria}\">{}</div>",
                item.command.id(),
                html::escape(&item.label)
            )
        })
        .collect::<String>();

    let note = request
        .note
        .as_ref()
        .map(|note| format!("<div class=\"note\">{}</div>", html::escape(note)))
        .unwrap_or_default();

    let x = request.x.clamp(0.0, 100_000.0);
    let y = request.y.clamp(0.0, 100_000.0);

    let style = format!(
        ".scrim{{position:fixed;inset:0;background:transparent;}}\
         .menu{{position:absolute;min-width:230px;max-width:360px;max-height:calc(100vh - 16px);\
         overflow-y:auto;background:{bg};color:{text};\
         font-size:{size}px;padding:4px 0;border:1px solid #3a3a3a;border-radius:4px;\
         box-shadow:0 8px 28px rgba(0,0,0,.55);user-select:none;}}\
         .item{{padding:6px 22px 6px 24px;white-space:nowrap;cursor:default;outline:none;}}\
         .item:hover,.item.focused{{background:{selected};}}\
         .item.disabled{{color:{disabled};pointer-events:none;}}\
         .sep{{height:1px;background:#3d3d3d;margin:4px 0;}}\
         .note{{padding:6px 12px 4px 12px;color:#9a9a9a;font-size:10.5px;white-space:normal;max-width:330px;line-height:1.35;}}",
        bg = css_color(COLOR_MENU_BG, 1.0),
        text = css_color(COLOR_MENU_TEXT, 1.0),
        selected = css_color(COLOR_MENU_SELECTED, 1.0),
        disabled = css_color(COLOR_MENU_DISABLED, 1.0),
        size = MENU_FONT_SIZE,
    );

    let body = format!(
        "<div class=\"scrim\"></div><div class=\"menu\" id=\"menu\" style=\"left:{x}px;top:{y}px\">{items}{note}</div>"
    );

    let script = r#"
(function(){
  const menu = document.getElementById('menu');
  const items = Array.from(menu.querySelectorAll('.item:not(.disabled)'));
  const pad = 8;
  const clamp = () => {
    const r = menu.getBoundingClientRect();
    let left = parseFloat(menu.style.left || '0');
    let top = parseFloat(menu.style.top || '0');
    left = Math.max(pad, Math.min(left, window.innerWidth - r.width - pad));
    top = Math.max(pad, Math.min(top, window.innerHeight - r.height - pad));
    menu.style.left = left + 'px';
    menu.style.top = top + 'px';
  };
  clamp();
  let focus = -1;
  function setFocus(i){
    if(!items.length) return;
    focus = (i + items.length) % items.length;
    items.forEach((el, n) => el.classList.toggle('focused', n === focus));
  }
  function send(command){
    window.ipc.postMessage(JSON.stringify({type:'menu', command}));
  }
  function cancel(){
    window.ipc.postMessage(JSON.stringify({type:'cancel'}));
  }
  items.forEach((el) => {
    el.addEventListener('click', (ev) => { ev.stopPropagation(); send(el.dataset.command); });
  });
  document.querySelector('.scrim').addEventListener('click', cancel);
  document.addEventListener('contextmenu', (ev) => { ev.preventDefault(); cancel(); });
  document.addEventListener('keydown', (ev) => {
    if(ev.key === 'Escape'){ ev.preventDefault(); cancel(); }
    else if(ev.key === 'ArrowDown'){ ev.preventDefault(); setFocus(focus + 1); }
    else if(ev.key === 'ArrowUp'){ ev.preventDefault(); setFocus(focus - 1); }
    else if(ev.key === 'Enter'){ ev.preventDefault(); if(items[focus]) send(items[focus].dataset.command); }
  });
  setFocus(0);
})();
"#;

    html::document("Grid Display Menu", &style, &body, script)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::events::{MenuCommand, MenuItem};

    #[test]
    fn menu_contains_all_labels_and_escapes_html() {
        let request = MenuRequest {
            cell: 0,
            x: 10.0,
            y: 20.0,
            items: MenuCommand::ORDER
                .iter()
                .map(|c| MenuItem {
                    command: *c,
                    label: c.label().to_string(),
                    enabled: *c != MenuCommand::PickWindow,
                })
                .collect(),
            note: Some("<unsupported>".into()),
        };
        let html = build_html(&request);
        assert!(html.contains("Set web address..."));
        assert!(html.contains("Grid size (rows, columns)..."));
        assert!(html.contains("&lt;unsupported&gt;"));
        assert!(html.contains("data-command=\"pick\""));
        assert!(html.contains("disabled"));
        assert!(html.contains(".scrim{position:fixed;inset:0;background:transparent;}"));
        assert!(html.contains("left:10px;top:20px"));
    }
}
