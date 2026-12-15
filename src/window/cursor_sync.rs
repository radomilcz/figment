//! Keeps the native cursor in sync with the cursor Figma sets on its canvas.
//!
//! WebKitGTK only re-evaluates the CSS cursor while handling a mouse event.
//! Figma changes the canvas cursor asynchronously (in its render loop after the
//! pointer moved, or on modifier keys), so without help the visible cursor lags
//! one step behind and stays wrong until the mouse moves again. The page script
//! below reports cursor changes and we apply them to the view right away.

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use webkit6::prelude::WebViewExt;
use webkit6::{
    UserContentInjectedFrames, UserContentManager, UserScript, UserScriptInjectionTime, WebView,
};

const CURSOR_SYNC_JS: &str = r##"(function(){
  if (window.__figmentCursorSync) return;
  window.__figmentCursorSync = true;
  let x = -1, y = -1, inside = false, last = "", pending = false, under = null;
  function send(){
    pending = false;
    // While the pointer is locked (e.g. scrubbing a number field) WebKit hides the cursor.
    if (!inside || x < 0 || document.pointerLockElement) return;
    const el = document.elementFromPoint(x, y);
    under = el;
    if (!el) return;
    const c = getComputedStyle(el).cursor;
    if (c === last) return;
    last = c;
    try { window.webkit.messageHandlers.figmentCursor.postMessage(location.pathname + "\n" + c); } catch (_) {}
  }
  function schedule(){ if (!pending) { pending = true; queueMicrotask(send); } }
  // Figma updates the cursor in its render loop, so also look again over the next two frames.
  let frames = 0;
  function tick(){ schedule(); if (--frames > 0) requestAnimationFrame(tick); }
  function soon(){ schedule(); if (frames === 0) { frames = 2; requestAnimationFrame(tick); } else frames = 2; }
  addEventListener("pointermove", e => { x = e.clientX; y = e.clientY; inside = true; soon(); }, true);
  addEventListener("pointerdown", soon, true);
  addEventListener("pointerup", soon, true);
  document.documentElement.addEventListener("pointerleave", () => { inside = false; last = ""; });
  addEventListener("keydown", soon, true);
  addEventListener("keyup", soon, true);
  // Figma switches the canvas cursor via the canvas itself or a class/style on one of
  // its ancestors, so react to changes on anything that contains the hovered element.
  new MutationObserver(muts => {
    if (under && muts.some(m => m.target === under || m.target.contains(under))) schedule();
  }).observe(document, {attributes: true, subtree: true, attributeFilter: ["style", "class"]});
})();"##;

/// A CSS cursor value reduced to what we can show natively.
#[derive(Debug, PartialEq)]
enum CssCursor {
    /// A CSS cursor keyword; GDK understands the same names.
    Named(String),
    /// A base64 data-URL image with its device-pixel ratio and hotspot in CSS px.
    Image {
        base64: String,
        scale: f64,
        hotspot: (f64, f64),
    },
}

/// Parses values such as `image-set(url("data:image/png;base64,…") 2dppx) 4 4, auto`,
/// `url("data:…") 8 8, auto` or `ew-resize`. Returns `None` for `auto` and for
/// anything we cannot reproduce exactly (WebKit keeps handling those).
fn parse_css_cursor(value: &str) -> Option<CssCursor> {
    let value = value.trim();
    if !value.contains("url(") {
        let name = value.split(',').next()?.trim();
        if name.is_empty() || name == "auto" || name.contains(['(', ' ']) {
            return None;
        }
        return Some(CssCursor::Named(name.to_string()));
    }

    // Only the first (preferred) image entry matters; the rest are fallbacks.
    let mut best: Option<(String, f64)> = None;
    let mut rest = value;
    let mut end_of_images = 0;
    while let Some(start) = rest.find("url(") {
        let after = &rest[start + 4..];
        let close = after.find(')')?;
        let inner = after[..close].trim().trim_matches(['"', '\'']);
        let tail = &after[close + 1..];
        // Resolution descriptor right after the url, e.g. "2dppx" or "2x".
        let descriptor = tail
            .trim_start()
            .split([',', ')', ' '])
            .next()
            .unwrap_or("");
        let scale = descriptor
            .strip_suffix("dppx")
            .or_else(|| descriptor.strip_suffix('x'))
            .and_then(|n| n.parse::<f64>().ok())
            .filter(|s| *s > 0.0)
            .unwrap_or(1.0);
        if let Some(b64) = inner.strip_prefix("data:image/png;base64,")
            && best.as_ref().is_none_or(|(_, s)| scale > *s)
        {
            best = Some((b64.to_string(), scale));
        }
        let consumed = value.len() - tail.len();
        end_of_images = consumed;
        // Stop after the first top-level image (a comma outside image-set ends it).
        let in_image_set = value[..value.len() - rest.len() + start].contains("image-set(");
        rest = tail;
        if !in_image_set {
            break;
        }
    }
    let (base64, scale) = best?;

    // Skip the closing parenthesis of image-set(...) and its descriptor, then read the hotspot.
    let after_images = &value[end_of_images..];
    let after_images = match after_images.find(')') {
        Some(p) if value.contains("image-set(") => &after_images[p + 1..],
        _ => after_images,
    };
    let first_item = after_images.split(',').next().unwrap_or("");
    let nums: Vec<f64> = first_item
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    let hotspot = match nums.as_slice() {
        [x, y, ..] => (*x, *y),
        _ => (0.0, 0.0),
    };
    Some(CssCursor::Image {
        base64,
        scale,
        hotspot,
    })
}

fn build_cursor(parsed: &CssCursor) -> Option<gdk::Cursor> {
    match parsed {
        CssCursor::Named(name) => Some(gdk::Cursor::from_name(name, None)?),
        CssCursor::Image {
            base64,
            scale,
            hotspot,
        } => {
            let png = glib::base64_decode(base64);
            let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(png)).ok()?;
            let width = ((texture.width() as f64) / scale).round().max(1.0) as i32;
            let height = ((texture.height() as f64) / scale).round().max(1.0) as i32;
            let hx = (hotspot.0.round() as i32).clamp(0, width - 1);
            let hy = (hotspot.1.round() as i32).clamp(0, height - 1);
            let fallback = gdk::Cursor::from_name("default", None);
            gdk::Cursor::from_callback(
                move |_, _size, _scale, w, h, x, y| {
                    *w = width;
                    *h = height;
                    *x = hx;
                    *y = hy;
                    texture.clone()
                },
                fallback.as_ref(),
            )
        }
    }
}

/// Injects the cursor reporter and applies reported cursors to the selected tab.
pub(super) fn install(ucm: &UserContentManager, tab_view: &adw::TabView) {
    ucm.add_script(&UserScript::new(
        CURSOR_SYNC_JS,
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::End,
        &["https://*.figma.com/*", "https://figma.com/*"],
        &[],
    ));
    ucm.register_script_message_handler("figmentCursor", None);

    let cache: Rc<RefCell<HashMap<String, Option<gdk::Cursor>>>> = Rc::default();
    let tab_view = tab_view.downgrade();
    ucm.connect_script_message_received(Some("figmentCursor"), move |_, value| {
        let message = value.to_str();
        let Some((path, css)) = message.split_once('\n') else {
            return;
        };
        let Some(web_view) = tab_view
            .upgrade()
            .and_then(|tv| tv.selected_page())
            .and_then(|page| page.child().downcast::<WebView>().ok())
        else {
            return;
        };
        // Ignore reports from pages other than the visible tab (e.g. popups).
        let uri = web_view.uri().unwrap_or_default();
        let uri_path = uri.split(['?', '#']).next().unwrap_or("");
        if !uri_path.ends_with(path) {
            return;
        }
        let mut cache = cache.borrow_mut();
        if cache.len() > 128 {
            cache.clear();
        }
        let cursor = cache
            .entry(css.to_string())
            .or_insert_with(|| parse_css_cursor(css).as_ref().and_then(build_cursor));
        if let Some(cursor) = cursor {
            web_view.set_cursor(Some(cursor));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(base64: &str, scale: f64, x: f64, y: f64) -> Option<CssCursor> {
        Some(CssCursor::Image {
            base64: base64.into(),
            scale,
            hotspot: (x, y),
        })
    }

    #[test]
    fn parses_figma_image_set_cursor() {
        assert_eq!(
            parse_css_cursor(r#"image-set(url("data:image/png;base64,QUJD") 2dppx) 4 4, auto"#),
            image("QUJD", 2.0, 4.0, 4.0)
        );
        assert_eq!(
            parse_css_cursor(r#"image-set(url("data:image/png;base64,QUJD") 2dppx) 16 16, auto"#),
            image("QUJD", 2.0, 16.0, 16.0)
        );
    }

    #[test]
    fn picks_highest_resolution_in_image_set() {
        assert_eq!(
            parse_css_cursor(
                r#"-webkit-image-set(url("data:image/png;base64,MQ==") 1x, url("data:image/png;base64,Mg==") 2x) 8 9, auto"#
            ),
            image("Mg==", 2.0, 8.0, 9.0)
        );
    }

    #[test]
    fn parses_plain_url_cursor() {
        assert_eq!(
            parse_css_cursor(r#"url("data:image/png;base64,QUJD") 3 5, auto"#),
            image("QUJD", 1.0, 3.0, 5.0)
        );
        assert_eq!(
            parse_css_cursor(r#"url("data:image/png;base64,QUJD"), auto"#),
            image("QUJD", 1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn parses_keywords_and_skips_auto() {
        assert_eq!(
            parse_css_cursor("ew-resize"),
            Some(CssCursor::Named("ew-resize".into()))
        );
        assert_eq!(
            parse_css_cursor("default"),
            Some(CssCursor::Named("default".into()))
        );
        assert_eq!(parse_css_cursor("auto"), None);
    }

    #[test]
    fn skips_non_png_data_and_remote_urls() {
        assert_eq!(
            parse_css_cursor(r#"url("https://example.com/c.png") 1 1, auto"#),
            None
        );
        assert_eq!(
            parse_css_cursor(r#"url("data:image/svg+xml;utf8,<svg/>") 1 1, auto"#),
            None
        );
    }
}
