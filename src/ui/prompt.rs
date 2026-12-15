//! Dark HTML prompt overlay (URL, cell name, grid size).

use crate::core::events::{PromptInitial, PromptKind, PromptRequest};
use crate::core::layout::clamp_grid;
use crate::ui::renderer::html;

pub fn build_html(request: &PromptRequest) -> String {
    let (title, body_inputs) = match (&request.kind, &request.initial) {
        (PromptKind::WebAddress, PromptInitial::Text(value)) => (
            "Set web address",
            format!(
                "<label for=\"v0\">Address</label>\
                 <input id=\"v0\" name=\"v0\" type=\"text\" spellcheck=\"false\" \
                 autocomplete=\"off\" value=\"{}\" placeholder=\"https://example.com\">",
                html::escape(value)
            ),
        ),
        (PromptKind::Name, PromptInitial::Text(value)) => (
            "Set cell name",
            format!(
                "<label for=\"v0\">Name (leave empty to remove)</label>\
                 <input id=\"v0\" name=\"v0\" type=\"text\" autocomplete=\"off\" value=\"{}\">",
                html::escape(value)
            ),
        ),
        (PromptKind::GridSize, PromptInitial::GridSize { rows, cols }) => {
            let (rows, cols) = clamp_grid(*rows, *cols);
            (
                "Grid size",
                format!(
                    "<div class=\"row\">\
                       <div><label for=\"v0\">Rows</label>\
                       <input id=\"v0\" name=\"v0\" type=\"number\" min=\"1\" max=\"6\" step=\"1\" value=\"{rows}\"></div>\
                       <div><label for=\"v1\">Columns</label>\
                       <input id=\"v1\" name=\"v1\" type=\"number\" min=\"1\" max=\"6\" step=\"1\" value=\"{cols}\"></div>\
                     </div>\
                     <p class=\"hint\">Rows and columns must be between 1 and 6.</p>"
                ),
            )
        }
        (PromptKind::PresetName, PromptInitial::Text(value)) => (
            "Set preset name",
            format!(
                "<label for=\"v0\">Preset name (leave empty to use default)</label>\
                 <input id=\"v0\" name=\"v0\" type=\"text\" autocomplete=\"off\" value=\"{}\">",
                html::escape(value)
            ),
        ),
        (PromptKind::SwapCell, PromptInitial::Text(value)) => (
            "Swap with cell",
            format!(
                "<label for=\"v0\">Swap current cell with cell number</label>\
                 <input id=\"v0\" name=\"v0\" type=\"number\" min=\"1\" step=\"1\" value=\"{}\" placeholder=\"2\">\
                 <p class=\"hint\">Enter the target cell number (1-based, row by row).</p>",
                html::escape(value)
            ),
        ),
        _ => ("Input", String::new()),
    };

    let style = "\
        .scrim{position:fixed;inset:0;background:rgba(0,0,0,.55);display:flex;align-items:center;justify-content:center;}\
        .dialog{width:min(420px,86vw);background:#282828;color:#fff;border:1px solid #3a3a3a;border-radius:6px;\
        box-shadow:0 12px 44px rgba(0,0,0,.65);padding:16px 18px 14px;font-size:12px;}\
        h1{font-size:13px;font-weight:600;margin:0 0 12px;}\
        label{display:block;color:#b8b8b8;font-size:11px;margin:0 0 4px;}\
        input{width:100%;box-sizing:border-box;background:#1c1c1c;color:#fff;border:1px solid #4a4a4a;\
        border-radius:3px;padding:7px 8px;font:inherit;font-size:12px;outline:none;}\
        input:focus{border-color:#0078d7;}\
        .row{display:flex;gap:12px;}\
        .row>div{flex:1;}\
        .hint{color:#8f8f8f;font-size:10.5px;margin:8px 0 0;}\
        .buttons{display:flex;justify-content:flex-end;gap:8px;margin-top:16px;}\
        button{font:inherit;font-size:11px;padding:6px 16px;border-radius:3px;border:1px solid #4a4a4a;\
        background:#333;color:#fff;cursor:pointer;}\
        button.primary{background:#0078d7;border-color:#0078d7;}\
        button:hover{filter:brightness(1.12);}";

    let body = format!(
        "<div class=\"scrim\"><div class=\"dialog\" role=\"dialog\" aria-modal=\"true\">\
         <h1>{title}</h1><form id=\"form\">{body_inputs}\
         <div class=\"buttons\"><button type=\"button\" id=\"cancel\">Cancel</button>\
         <button type=\"submit\" class=\"primary\" id=\"ok\">OK</button></div>\
         </form></div></div>"
    );

    let script = r#"
(function(){
  const form = document.getElementById('form');
  const first = document.getElementById('v0');
  const send = (obj) => window.ipc.postMessage(JSON.stringify(obj));
  const collect = () => Array.from(form.querySelectorAll('input')).map(i => i.value);
  form.addEventListener('submit', (ev) => {
    ev.preventDefault();
    send({type:'prompt', values: collect()});
  });
  document.getElementById('cancel').addEventListener('click', () => send({type:'cancel'}));
  document.addEventListener('keydown', (ev) => {
    if(ev.key === 'Escape'){ ev.preventDefault(); send({type:'cancel'}); }
  });
  if(first){
    first.focus();
    if(first.select) first.select();
  }
})();
"#;

    html::document("Grid Display", style, &body, script)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_escapes_initial_value() {
        let html = build_html(&PromptRequest {
            cell: 0,
            kind: PromptKind::Name,
            initial: PromptInitial::Text("\"<b>\"".into()),
        });
        assert!(html.contains("&quot;&lt;b&gt;&quot;"));
        assert!(html.contains("Cancel"));
        assert!(html.contains("OK"));
    }

    #[test]
    fn grid_prompt_has_two_bounded_numbers() {
        let html = build_html(&PromptRequest {
            cell: 0,
            kind: PromptKind::GridSize,
            initial: PromptInitial::GridSize { rows: 2, cols: 5 },
        });
        assert!(html.contains("min=\"1\" max=\"6\""));
        assert!(html.contains("value=\"2\""));
        assert!(html.contains("value=\"5\""));
    }
}
