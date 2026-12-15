//! WebKitGTK IPC bridge that answers Figma's local font-agent requests in-process.

use crate::font_server::handle_bridge_request;
use crate::fonts::SharedFontCatalog;
use webkit6::{UserContentInjectedFrames, UserContentManager, UserScript, UserScriptInjectionTime};

/// Injected into figma.com frames before page scripts run:
/// routes `127.0.0.1:44950` / `18412` font requests through WebKitGTK's native IPC handler,
/// bypassing WebKitGTK's Mixed Content and CSP blocks on loopback HTTP while keeping web security intact.
const FONT_BRIDGE_JS: &str = include_str!("font_bridge.js");

/// Builds the content manager shared by all Figma tabs: injects the bridge script
/// and routes its `figmentFonts` messages to [`handle_bridge_request`].
pub(super) fn user_content_manager(catalog: &SharedFontCatalog) -> UserContentManager {
    let user_content_manager = UserContentManager::new();
    let font_bridge_script = UserScript::new(
        FONT_BRIDGE_JS,
        UserContentInjectedFrames::AllFrames,
        UserScriptInjectionTime::Start,
        &["https://*.figma.com/*", "https://figma.com/*"],
        &[],
    );
    user_content_manager.add_script(&font_bridge_script);
    user_content_manager.register_script_message_handler_with_reply("figmentFonts", None);
    {
        let catalog_ipc = catalog.clone();
        user_content_manager.connect_script_message_with_reply_received(
            Some("figmentFonts"),
            move |_, value, reply| {
                let url_str = value.to_str();
                let resp = handle_bridge_request(url_str.as_str(), &catalog_ipc);
                let json = serde_json::to_string(&resp).unwrap_or_else(|_| {
                    r#"{"status":500,"contentType":"application/json","body":"{}","isBase64":false}"#.into()
                });
                if let Some(ctx) = value.context() {
                    let jsc_val = webkit6::javascriptcore::Value::from_json(&ctx, &json);
                    reply.return_value(&jsc_val);
                } else {
                    reply.return_error_message("missing JSC context");
                }
                true
            },
        );
    }
    user_content_manager
}
