use crate::font_server::{FontServerStatus, PRIMARY_PORT, handle_bridge_request};
use crate::fonts::{FontCatalog, SharedFontCatalog};
use crate::i18n::{AVAILABLE_LANGUAGES, original_language_env, tr, tr_f};
use crate::session::{AppConfig, DEFAULT_FIGMA_URL, SessionState, app_cache_dir, app_data_dir};
use crate::splash::{SplashOverlay, create_about_toucan};
use crate::watcher::FontWatcher;
use gtk4::{gdk, gio, glib, prelude::*};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use url::Url;
use webkit6::prelude::*;
use webkit6::{
    CookieAcceptPolicy, CookiePersistentStorage, HardwareAccelerationPolicy, NavigationAction,
    NetworkSession, NotificationPermissionRequest, PermissionRequest, Settings,
    UserContentInjectedFrames, UserContentManager, UserScript, UserScriptInjectionTime, WebView,
    WebsiteDataTypes,
};

/// Mimics Windows Chrome so Figma:
/// 1. Queries the local font helper on 127.0.0.1:44950 (skipped on Linux UA/platform)
/// 2. Keeps Ctrl+C / Ctrl+V / Ctrl+Z shortcuts instead of macOS Cmd shortcuts
/// 3. Passes Google OAuth / SSO checks cleanly
const FIGMA_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

/// Injected into figma.com frames before page scripts run:
/// - Reports Windows `navigator.platform` so Figma queries the local font agent
/// - Routes `127.0.0.1:44950` / `18412` font requests through WebKitGTK's native IPC handler,
///   bypassing WebKitGTK's Mixed Content and CSP blocks on loopback HTTP while keeping web security intact.
const FONT_BRIDGE_JS: &str = r#"
(function() {
  try {
    Object.defineProperty(Navigator.prototype, 'platform', {
      get: function() { return 'Win32'; },
      configurable: true,
    });
  } catch (e) {}

  const FONT_URL_RE = /^https?:\/\/(?:127\.0\.0\.1|localhost):(?:44950|18412)(\/figma\/.*)$/i;

  function extractUrl(input) {
    if (typeof input === 'string') return input;
    if (input instanceof URL) return input.href;
    if (input && typeof input.url === 'string') return input.url;
    return null;
  }

  function b64ToBytes(b64) {
    const bin = atob(b64);
    const len = bin.length;
    const out = new Uint8Array(len);
    for (let i = 0; i < len; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  function callNative(url) {
    return window.webkit.messageHandlers.figmentFonts.postMessage(url);
  }

  const origFetch = window.fetch.bind(window);
  window.fetch = function(input, init) {
    const url = extractUrl(input);
    if (url && FONT_URL_RE.test(url)) {
      return callNative(url).then(function(res) {
        const body = res.isBase64 ? b64ToBytes(res.body) : res.body;
        return new Response(body, {
          status: res.status || 200,
          headers: { 'Content-Type': res.contentType || 'application/octet-stream' },
        });
      });
    }
    return origFetch(input, init);
  };

  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  const origGetHeader = XMLHttpRequest.prototype.getResponseHeader;

  XMLHttpRequest.prototype.open = function(method, url) {
    const strUrl = extractUrl(url);
    if (strUrl && FONT_URL_RE.test(strUrl)) {
      this.__figmentFontUrl = strUrl;
      this.__figmentContentType = 'application/octet-stream';
      return;
    }
    this.__figmentFontUrl = null;
    return origOpen.apply(this, arguments);
  };

  // The bridged XHR is never really opened, so the native setRequestHeader would throw InvalidStateError.
  const origSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function() {
    if (this.__figmentFontUrl) return;
    return origSetHeader.apply(this, arguments);
  };

  XMLHttpRequest.prototype.getAllResponseHeaders = (function(orig) {
    return function() {
      if (this.__figmentFontUrl) return 'content-type: ' + this.__figmentContentType + '\r\n';
      return orig.apply(this, arguments);
    };
  })(XMLHttpRequest.prototype.getAllResponseHeaders);

  XMLHttpRequest.prototype.getResponseHeader = function(name) {
    if (this.__figmentFontUrl && name && name.toLowerCase() === 'content-type') {
      return this.__figmentContentType;
    }
    return origGetHeader.apply(this, arguments);
  };

  XMLHttpRequest.prototype.send = function() {
    if (!this.__figmentFontUrl) {
      return origSend.apply(this, arguments);
    }
    const xhr = this;
    const url = this.__figmentFontUrl;
    callNative(url).then(function(res) {
      const status = res.status || 200;
      xhr.__figmentContentType = res.contentType || 'application/octet-stream';
      const bytes = res.isBase64 ? b64ToBytes(res.body) : null;
      const text = res.isBase64 ? '' : (res.body || '');
      let responseVal = text;
      if (xhr.responseType === 'arraybuffer') {
        responseVal = bytes ? bytes.buffer : new TextEncoder().encode(text).buffer;
      } else if (xhr.responseType === 'blob') {
        responseVal = new Blob([bytes || text], { type: xhr.__figmentContentType });
      } else if (xhr.responseType === 'json') {
        try { responseVal = JSON.parse(text); } catch (e) { responseVal = null; }
      }
      Object.defineProperty(xhr, 'status', { value: status, configurable: true });
      Object.defineProperty(xhr, 'statusText', { value: status === 200 ? 'OK' : 'Error', configurable: true });
      Object.defineProperty(xhr, 'readyState', { value: 4, configurable: true });
      Object.defineProperty(xhr, 'responseURL', { value: url, configurable: true });
      Object.defineProperty(xhr, 'response', { value: responseVal, configurable: true });
      if (!xhr.responseType || xhr.responseType === 'text') {
        Object.defineProperty(xhr, 'responseText', { value: text, configurable: true });
      }
      xhr.dispatchEvent(new Event('readystatechange'));
      xhr.dispatchEvent(new ProgressEvent('load'));
      xhr.dispatchEvent(new ProgressEvent('loadend'));
    }).catch(function() {
      Object.defineProperty(xhr, 'status', { value: 0, configurable: true });
      Object.defineProperty(xhr, 'readyState', { value: 4, configurable: true });
      xhr.dispatchEvent(new Event('readystatechange'));
      xhr.dispatchEvent(new ProgressEvent('error'));
      xhr.dispatchEvent(new ProgressEvent('loadend'));
    });
  };
})();
"#;

#[derive(Clone)]
pub struct FigmentWindow {
    pub window: adw::ApplicationWindow,
    app: adw::Application,
    tab_view: adw::TabView,
    tab_overview: adw::TabOverview,
    toast_overlay: adw::ToastOverlay,
    network_session: NetworkSession,
    web_settings: Settings,
    user_content_manager: UserContentManager,
    catalog: SharedFontCatalog,
    app_config: Rc<RefCell<AppConfig>>,
    font_watcher: Rc<FontWatcher>,
    font_status: FontServerStatus,
    back_btn: gtk4::Button,
    forward_btn: gtk4::Button,
    reload_btn: gtk4::Button,
    font_scan_revealer: gtk4::Revealer,
    font_scan_bar: gtk4::ProgressBar,
    font_scan_label: gtk4::Label,
    is_scanning_fonts: Rc<Cell<bool>>,
    context_tab_page: Rc<RefCell<Option<adw::TabPage>>>,
    splash: Option<Rc<SplashOverlay>>,
    last_download_dir: Rc<RefCell<Option<PathBuf>>>,
}

impl FigmentWindow {
    pub fn new(
        app: &adw::Application,
        catalog: SharedFontCatalog,
        font_status: FontServerStatus,
        initial_urls: Vec<String>,
    ) -> Self {
        let session = SessionState::load();
        let loaded_config = AppConfig::load();
        apply_color_scheme(&loaded_config.color_scheme);

        // Persistent WebKit NetworkSession (cookies, localStorage, IndexedDB, cache)
        let data_dir = app_data_dir().join("webkit-data");
        let cache_dir = app_cache_dir().join("webkit-cache");
        let _ = std::fs::create_dir_all(&data_dir);
        let _ = std::fs::create_dir_all(&cache_dir);

        let network_session = NetworkSession::new(
            Some(data_dir.to_string_lossy().as_ref()),
            Some(cache_dir.to_string_lossy().as_ref()),
        );

        if let Some(cm) = network_session.cookie_manager() {
            let cookie_path = app_data_dir().join("cookies.sqlite");
            cm.set_persistent_storage(
                cookie_path.to_string_lossy().as_ref(),
                CookiePersistentStorage::Sqlite,
            );
            cm.set_accept_policy(CookieAcceptPolicy::Always);
        }

        let web_settings = Settings::builder()
            .user_agent(FIGMA_USER_AGENT)
            .enable_webgl(true)
            .enable_javascript(true)
            .javascript_can_access_clipboard(true)
            .javascript_can_open_windows_automatically(true)
            .enable_smooth_scrolling(true)
            .enable_developer_extras(true)
            .enable_back_forward_navigation_gestures(true)
            .hardware_acceleration_policy(HardwareAccelerationPolicy::Always)
            .build();
        if std::env::var_os("FIGMENT_DEBUG").is_some() {
            web_settings.set_enable_write_console_messages_to_stdout(true);
        }

        // Native IPC font bridge + Windows platform shim for Figma tabs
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

        // Navigation buttons
        let back_btn = gtk4::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(&tr("Back (Alt+←)"))
            .action_name("win.go-back")
            .build();
        let forward_btn = gtk4::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(&tr("Forward (Alt+→)"))
            .action_name("win.go-forward")
            .build();
        let reload_btn = gtk4::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(&tr("Reload (Ctrl+R)"))
            .action_name("win.reload-tab")
            .build();
        let home_btn = gtk4::Button::builder()
            .icon_name("go-home-symbolic")
            .tooltip_text(&tr("Home – Figma Files (Alt+Home)"))
            .action_name("win.go-home")
            .build();

        let nav_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        nav_box.add_css_class("linked");
        nav_box.append(&back_btn);
        nav_box.append(&forward_btn);

        let new_tab_btn = gtk4::Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text(&tr("New Tab (Ctrl+T)"))
            .action_name("win.new-tab")
            .build();

        // TabView, TabBar, TabOverview, TabButton
        let tab_view = adw::TabView::new();

        // Tab right-click context menu
        let tab_menu = gio::Menu::new();
        let tab_sec_1 = gio::Menu::new();
        tab_sec_1.append(Some(&tr("Pin / Unpin Tab")), Some("win.tab-pin-toggle"));
        tab_sec_1.append(Some(&tr("Duplicate Tab")), Some("win.tab-duplicate"));
        tab_sec_1.append(Some(&tr("Copy Link")), Some("win.tab-copy-link"));
        tab_menu.append_section(None, &tab_sec_1);
        let tab_sec_2 = gio::Menu::new();
        tab_sec_2.append(Some(&tr("Close Other Tabs")), Some("win.tab-close-others"));
        tab_sec_2.append(Some(&tr("Close Tab")), Some("win.tab-close-context"));
        tab_menu.append_section(None, &tab_sec_2);
        tab_view.set_menu_model(Some(&tab_menu));

        let tab_bar = adw::TabBar::builder()
            .view(&tab_view)
            .autohide(false)
            .expand_tabs(false)
            .hexpand(true)
            .build();
        tab_bar.add_css_class("inline");

        let tab_button = adw::TabButton::builder()
            .view(&tab_view)
            .tooltip_text(&tr("Tab Overview (Ctrl+Shift+O)"))
            .action_name("win.tab-overview")
            .build();

        // Primary menu (GNOME HIG layout)
        let menu = gio::Menu::new();
        let sec_tabs = gio::Menu::new();
        sec_tabs.append(Some(&tr("New Tab")), Some("win.new-tab"));
        sec_tabs.append(Some(&tr("Tab Overview")), Some("win.tab-overview"));
        sec_tabs.append(Some(&tr("Fullscreen")), Some("win.toggle-fullscreen"));
        menu.append_section(None, &sec_tabs);

        let sec_tools = gio::Menu::new();
        sec_tools.append(Some(&tr("Zoom In")), Some("win.zoom-in"));
        sec_tools.append(Some(&tr("Zoom Out")), Some("win.zoom-out"));
        sec_tools.append(Some(&tr("Reset Zoom")), Some("win.zoom-reset"));
        sec_tools.append(Some(&tr("Reload Local Fonts")), Some("win.reload-fonts"));
        menu.append_section(None, &sec_tools);

        let sec_about = gio::Menu::new();
        sec_about.append(Some(&tr("Preferences")), Some("win.show-preferences"));
        sec_about.append(Some(&tr("Keyboard Shortcuts")), Some("win.show-shortcuts"));
        sec_about.append(Some(&tr("About Figment")), Some("win.about"));
        menu.append_section(None, &sec_about);

        let menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(&tr("Main Menu"))
            .menu_model(&menu)
            .primary(true)
            .build();

        let unfullscreen_btn = gtk4::Button::builder()
            .icon_name("view-restore-symbolic")
            .tooltip_text(&tr("Exit Fullscreen (F11)"))
            .action_name("win.toggle-fullscreen")
            .visible(false)
            .build();

        // Compact unified header+tabs styling so the top bar stays slim (~38 px)
        install_compact_css();

        // Single compact HeaderBar with tabs integrated directly into the title area
        let header = adw::HeaderBar::builder()
            .title_widget(&tab_bar)
            .centering_policy(adw::CenteringPolicy::Loose)
            .build();
        header.add_css_class("figment-header");
        header.pack_start(&nav_box);
        header.pack_start(&reload_btn);
        header.pack_start(&home_btn);
        header.pack_end(&unfullscreen_btn);
        header.pack_end(&menu_btn);
        header.pack_end(&tab_button);
        header.pack_end(&new_tab_btn);

        // Slim non-blocking progress bar for local font rescans
        let font_scan_label = gtk4::Label::builder()
            .label(&tr("Scanning local fonts…"))
            .halign(gtk4::Align::Start)
            .css_classes(["caption", "dim-label"])
            .build();
        let font_scan_bar = gtk4::ProgressBar::builder()
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build();
        let font_scan_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        font_scan_box.add_css_class("figment-font-scan-bar");
        font_scan_box.append(&font_scan_label);
        font_scan_box.append(&font_scan_bar);

        let font_scan_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(180)
            .reveal_child(false)
            .child(&font_scan_box)
            .build();

        // Animated Bauhaus Toucan splash screen overlaying the content area while Figma initializes
        let content_overlay = gtk4::Overlay::new();
        content_overlay.set_child(Some(&tab_view));
        let splash = if loaded_config.show_splash {
            let sp = Rc::new(SplashOverlay::new());
            content_overlay.add_overlay(&sp.widget);
            Some(sp)
        } else {
            None
        };

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header);
        toolbar_view.add_top_bar(&font_scan_revealer);
        toolbar_view.set_content(Some(&content_overlay));

        let tab_overview = adw::TabOverview::builder()
            .view(&tab_view)
            .child(&toolbar_view)
            .enable_new_tab(true)
            .build();

        // Header-bar "Back" button shown only while TabOverview is open (aligned right next to Search button)
        let overview_back_content = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        overview_back_content.append(&gtk4::Image::from_icon_name("go-previous-symbolic"));
        overview_back_content.append(&gtk4::Label::new(Some(&tr("Back"))));
        let overview_back_btn = gtk4::Button::builder()
            .child(&overview_back_content)
            .tooltip_text(&tr("Close Tab Overview (Esc)"))
            .css_classes(["flat"])
            .height_request(34)
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Start)
            .margin_start(46)
            .margin_top(6)
            .visible(false)
            .build();

        {
            let ov = tab_overview.clone();
            overview_back_btn.connect_clicked(move |_| {
                ov.set_open(false);
            });
        }
        {
            let btn = overview_back_btn.clone();
            tab_overview.connect_open_notify(move |ov| {
                btn.set_visible(ov.is_open());
            });
        }

        let overview_overlay = gtk4::Overlay::new();
        overview_overlay.set_child(Some(&tab_overview));
        overview_overlay.add_overlay(&overview_back_btn);

        let toast_overlay = adw::ToastOverlay::new();
        toast_overlay.set_child(Some(&overview_overlay));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Figment")
            .icon_name("io.github.radomilcz.Figment")
            .default_width(session.width)
            .default_height(session.height)
            .content(&toast_overlay)
            .build();

        if session.maximized {
            window.maximize();
        }

        // Fullscreen UX (GNOME HIG): auto-hide top bar with hover reveal, hide broken window
        // maximize buttons, and show a dedicated Exit Fullscreen button instead.
        {
            let tv_fs = toolbar_view.clone();
            let hdr_fs = header.clone();
            let unfs_btn = unfullscreen_btn.clone();
            window.connect_fullscreened_notify(move |win| {
                let fs = win.is_fullscreen();
                tv_fs.set_extend_content_to_top_edge(fs);
                tv_fs.set_top_bar_style(if fs {
                    adw::ToolbarStyle::Raised
                } else {
                    adw::ToolbarStyle::Flat
                });
                tv_fs.set_reveal_top_bars(!fs);
                hdr_fs.set_show_end_title_buttons(!fs);
                hdr_fs.set_show_start_title_buttons(!fs);
                unfs_btn.set_visible(fs);
            });
        }
        {
            let motion = gtk4::EventControllerMotion::new();
            motion.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let win_m = window.clone();
            let tv_m = toolbar_view.clone();
            let menu_m = menu_btn.clone();
            motion.connect_motion(move |_, _x, y| {
                if !win_m.is_fullscreen() {
                    return;
                }
                if y <= 8.0 {
                    tv_m.set_reveal_top_bars(true);
                } else if y > 64.0 && !menu_m.is_active() {
                    tv_m.set_reveal_top_bars(false);
                }
            });
            window.add_controller(motion);
        }

        let (watcher, watcher_rx) = FontWatcher::start(&loaded_config.custom_font_dirs);

        let this = Self {
            window,
            app: app.clone(),
            tab_view,
            tab_overview,
            toast_overlay,
            network_session,
            web_settings,
            user_content_manager,
            catalog,
            app_config: Rc::new(RefCell::new(loaded_config)),
            font_watcher: Rc::new(watcher),
            font_status,
            back_btn,
            forward_btn,
            reload_btn,
            font_scan_revealer,
            font_scan_bar,
            font_scan_label,
            is_scanning_fonts: Rc::new(Cell::new(false)),
            context_tab_page: Rc::new(RefCell::new(None)),
            splash,
            last_download_dir: Rc::new(RefCell::new(None)),
        };

        this.setup_actions();
        this.setup_signals();
        this.setup_downloads();
        this.setup_font_watcher(watcher_rx);

        // Restore saved tabs (if enabled), then append any CLI/figma:// URLs
        if this.app_config.borrow().restore_tabs {
            let mut pages = Vec::new();
            for (idx, url) in session.tabs.iter().enumerate() {
                let page = this.open_tab(url, false);
                if *session.pinned_tabs.get(idx).unwrap_or(&false) {
                    this.tab_view.set_page_pinned(&page, true);
                }
                pages.push(page);
            }
            if let Some(page) = pages.get(session.active_index) {
                this.tab_view.set_selected_page(page);
            }
        } else if initial_urls.is_empty() {
            this.open_tab(DEFAULT_FIGMA_URL, true);
        }
        for url in initial_urls {
            this.open_tab(&url, true);
        }

        // Notify briefly if font server port was occupied
        if !this.font_status.primary_bound {
            this.show_toast(&tr_f(
                "Port {port} is already in use — using existing font agent",
                &[("port", PRIMARY_PORT.to_string())],
            ));
        }

        this
    }

    pub fn open_tab(&self, url: &str, select: bool) -> adw::TabPage {
        let web_view = WebView::builder()
            .network_session(&self.network_session)
            .settings(&self.web_settings)
            .user_content_manager(&self.user_content_manager)
            .vexpand(true)
            .hexpand(true)
            .build();

        let page = self.tab_view.append(&web_view);
        page.set_title("Figma");
        page.set_loading(true);

        self.attach_webview_handlers(&web_view, &page);
        web_view.load_uri(url);

        if select {
            self.tab_view.set_selected_page(&page);
        }
        page
    }

    fn attach_webview_handlers(&self, web_view: &WebView, page: &adw::TabPage) {
        let this = self.clone();

        // Keep TabPage title synchronized with Figma document title
        let page_title_weak = page.downgrade();
        web_view.connect_title_notify(move |wv| {
            if let Some(page) = page_title_weak.upgrade() {
                let raw = wv.title().map(|s| s.to_string()).unwrap_or_default();
                let clean = clean_figma_title(&raw);
                page.set_title(&clean);
            }
        });

        // Keep TabPage loading spinner and reload button synced, and signal splash once initial load completes
        let page_load_weak = page.downgrade();
        let this_load = self.clone();
        web_view.connect_is_loading_notify(move |wv| {
            let loading = wv.is_loading();
            if let Some(page) = page_load_weak.upgrade() {
                page.set_loading(loading);
            }
            if !loading {
                if let Some(sp) = &this_load.splash {
                    sp.mark_page_ready();
                }
            }
            this_load.update_nav_sensitivity();
        });

        // Forward Figma web notifications (mentions, comments) as native GNOME desktop notifications
        let app_notif = self.app.clone();
        let cfg_notif = self.app_config.clone();
        web_view.connect_show_notification(move |_, notif| {
            if !cfg_notif.borrow().notifications {
                return true;
            }
            let title = notif.title().map(|s| s.to_string()).unwrap_or_else(|| "Figment".into());
            let body = notif.body().map(|s| s.to_string());
            let g_notif = gio::Notification::new(&title);
            if let Some(b) = body {
                g_notif.set_body(Some(&b));
            }
            app_notif.send_notification(Some("figment-web-notification"), &g_notif);
            true
        });

        // Allow native notifications permission requests from Figma
        web_view.connect_permission_request(move |_, req: &PermissionRequest| {
            if req.is::<NotificationPermissionRequest>() {
                req.allow();
                return true;
            }
            false
        });

        // Update nav button state when URI changes
        let this_uri = self.clone();
        web_view.connect_uri_notify(move |_| {
            this_uri.update_nav_sensitivity();
        });

        // Handle target="_blank" and window.open() (OAuth popups, new Figma files, external links)
        web_view.connect_create(move |parent_wv, nav_action: &NavigationAction| {
            let action = nav_action.clone();
            let target_url = action
                .request()
                .and_then(|r| r.uri())
                .map(|u| u.to_string())
                .unwrap_or_default();

            // OAuth / SSO popup windows MUST keep related_view for window.opener communication
            if target_url.is_empty() || is_auth_url(&target_url) {
                let popup_wv = WebView::builder()
                    .related_view(parent_wv)
                    .settings(&this.web_settings)
                    .vexpand(true)
                    .hexpand(true)
                    .build();

                let popup_header = adw::HeaderBar::new();
                let popup_toolbar = adw::ToolbarView::new();
                popup_toolbar.add_top_bar(&popup_header);
                popup_toolbar.set_content(Some(&popup_wv));

                let popup_win = adw::Window::builder()
                    .title(&tr("Sign In – Figment"))
                    .transient_for(&this.window)
                    .default_width(540)
                    .default_height(700)
                    .content(&popup_toolbar)
                    .build();

                let popup_win_show = popup_win.clone();
                popup_wv.connect_ready_to_show(move |_| {
                    popup_win_show.present();
                });

                let popup_win_close = popup_win.clone();
                popup_wv.connect_close(move |_| {
                    popup_win_close.close();
                });

                let popup_win_title = popup_win.clone();
                popup_wv.connect_title_notify(move |wv| {
                    if let Some(t) = wv.title() {
                        if !t.is_empty() {
                            popup_win_title.set_title(Some(&t));
                        }
                    }
                });

                return Some(popup_wv.upcast::<gtk4::Widget>());
            }

            // Internal Figma links open in a new native GNOME tab
            if is_figma_url(&target_url) {
                this.open_tab(&target_url, true);
                return None;
            }

            // External links open in the user's default system browser
            let launcher = gtk4::UriLauncher::new(&target_url);
            launcher.launch(Some(&this.window), gio::Cancellable::NONE, |_| {});
            None
        });
    }

    fn setup_downloads(&self) {
        let this = self.clone();
        self.network_session.connect_download_started(move |_, download| {
            let this_dec = this.clone();
            download.connect_decide_destination(move |dl, suggested_name| {
                let dl_dir = this_dec
                    .app_config
                    .borrow()
                    .download_dir
                    .clone()
                    .filter(|d| d.exists() || std::fs::create_dir_all(d).is_ok())
                    .or_else(dirs::download_dir)
                    .unwrap_or_else(app_data_dir);
                let _ = std::fs::create_dir_all(&dl_dir);
                let safe_name = sanitize_filename(suggested_name);
                let dest = unique_destination(&dl_dir, &safe_name);
                if let Ok(file_uri) = Url::from_file_path(&dest) {
                    dl.set_destination(file_uri.as_str());
                    *this_dec.last_download_dir.borrow_mut() = Some(dl_dir);
                    return true;
                }
                false
            });

            let this_fin = this.clone();
            download.connect_finished(move |dl| {
                let fname = dl
                    .destination()
                    .and_then(|u| Url::parse(&u).ok())
                    .and_then(|u| u.to_file_path().ok())
                    .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| tr("file"));

                let toast = adw::Toast::builder()
                    .title(tr_f("Saved: {filename}", &[("filename", fname)]))
                    .button_label(&tr("Open Folder"))
                    .action_name("win.open-downloads")
                    .timeout(5)
                    .build();
                this_fin.toast_overlay.add_toast(toast);
            });
        });
    }

    fn setup_signals(&self) {
        // Update window title & nav buttons on tab switch
        let this_sel = self.clone();
        self.tab_view.connect_selected_page_notify(move |tv| {
            if let Some(page) = tv.selected_page() {
                let title = page.title();
                if title.is_empty() || title == "Figma" {
                    this_sel.window.set_title(Some("Figment"));
                } else {
                    this_sel.window.set_title(Some(&format!("{title} – Figment")));
                }
            } else {
                this_sel.window.set_title(Some("Figment"));
            }
            this_sel.update_nav_sensitivity();
        });

        // Open overview "+" new tab
        let this_ov = self.clone();
        self.tab_overview.connect_create_tab(move |_| {
            this_ov.open_tab(DEFAULT_FIGMA_URL, true)
        });

        // If user closes the last tab, open a fresh home tab instead of empty void
        let this_close = self.clone();
        self.tab_view.connect_n_pages_notify(move |tv| {
            if tv.n_pages() == 0 {
                this_close.open_tab(DEFAULT_FIGMA_URL, true);
            }
        });

        // Track which tab was right-clicked for the tab context menu
        let ctx_slot = self.context_tab_page.clone();
        self.tab_view.connect_setup_menu(move |_, page| {
            *ctx_slot.borrow_mut() = page.cloned();
        });

        // Persist open tabs & window geometry on close
        let this_save = self.clone();
        self.window.connect_close_request(move |win| {
            this_save.save_session(win);
            glib::Propagation::Proceed
        });
    }

    fn setup_actions(&self) {
        let win = &self.window;

        // Open downloads folder
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("open-downloads", None);
            act.connect_activate(move |_, _| {
                let dir = this
                    .last_download_dir
                    .borrow()
                    .clone()
                    .or_else(|| this.app_config.borrow().download_dir.clone())
                    .or_else(dirs::download_dir)
                    .unwrap_or_else(app_data_dir);
                let file = gio::File::for_path(dir);
                let launcher = gtk4::FileLauncher::new(Some(&file));
                launcher.launch(Some(&this.window), gio::Cancellable::NONE, |_| {});
            });
            win.add_action(&act);
        }

        // New tab
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("new-tab", None);
            act.connect_activate(move |_, _| {
                this.open_tab(DEFAULT_FIGMA_URL, true);
            });
            win.add_action(&act);
        }

        // Close current tab
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("close-tab", None);
            act.connect_activate(move |_, _| {
                if let Some(page) = this.tab_view.selected_page() {
                    this.tab_view.close_page(&page);
                }
            });
            win.add_action(&act);
        }

        // Next / Previous tab
        {
            let tv = self.tab_view.clone();
            let act = gio::SimpleAction::new("next-tab", None);
            act.connect_activate(move |_, _| {
                let n = tv.n_pages();
                if n > 1 {
                    if let Some(cur) = tv.selected_page() {
                        let pos = tv.page_position(&cur);
                        let next = (pos + 1) % n;
                        tv.set_selected_page(&tv.nth_page(next));
                    }
                }
            });
            win.add_action(&act);
        }
        {
            let tv = self.tab_view.clone();
            let act = gio::SimpleAction::new("prev-tab", None);
            act.connect_activate(move |_, _| {
                let n = tv.n_pages();
                if n > 1 {
                    if let Some(cur) = tv.selected_page() {
                        let pos = tv.page_position(&cur);
                        let prev = (pos - 1 + n) % n;
                        tv.set_selected_page(&tv.nth_page(prev));
                    }
                }
            });
            win.add_action(&act);
        }

        // Tab overview toggle
        {
            let ov = self.tab_overview.clone();
            let act = gio::SimpleAction::new("tab-overview", None);
            act.connect_activate(move |_, _| {
                ov.set_open(!ov.is_open());
            });
            win.add_action(&act);
        }

        // Navigation: back, forward, reload, home
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("go-back", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    wv.go_back();
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("go-forward", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    wv.go_forward();
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("reload-tab", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    if wv.is_loading() {
                        wv.stop_loading();
                    } else {
                        wv.reload();
                    }
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("go-home", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    wv.load_uri(DEFAULT_FIGMA_URL);
                }
            });
            win.add_action(&act);
        }

        // Zoom controls
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("zoom-in", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    wv.set_zoom_level((wv.zoom_level() + 0.1).min(3.0));
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("zoom-out", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    wv.set_zoom_level((wv.zoom_level() - 0.1).max(0.5));
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("zoom-reset", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    wv.set_zoom_level(1.0);
                }
            });
            win.add_action(&act);
        }

        // Fullscreen toggle
        {
            let w = self.window.clone();
            let act = gio::SimpleAction::new("toggle-fullscreen", None);
            act.connect_activate(move |_, _| {
                if w.is_fullscreen() {
                    w.unfullscreen();
                } else {
                    w.fullscreen();
                }
            });
            win.add_action(&act);
        }

        // Developer Web Inspector
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("toggle-inspector", None);
            act.connect_activate(move |_, _| {
                if let Some(wv) = this.active_webview() {
                    if let Some(insp) = wv.inspector() {
                        insp.show();
                    }
                }
            });
            win.add_action(&act);
        }

        // Reload local fonts in background thread with live progress bar on main window
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("reload-fonts", None);
            act.connect_activate(move |_, _| {
                this.trigger_main_window_font_rescan();
            });
            win.add_action(&act);
        }

        // Unified Preferences dialog (General + Local Fonts)
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("show-preferences", None);
            act.connect_activate(move |_, _| {
                this.show_preferences_dialog();
            });
            win.add_action(&act);
        }

        // Copy active tab URL (Ctrl+L)
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("copy-url", None);
            act.connect_activate(move |_, _| {
                if let Some(uri) = this.active_webview().and_then(|wv| wv.uri()) {
                    this.copy_text_to_clipboard(uri.as_str());
                    this.show_toast(&tr("Link copied to clipboard"));
                }
            });
            win.add_action(&act);
        }

        // Ctrl+1..9 direct tab switching (Ctrl+9 selects the last tab)
        for idx in 1..=9 {
            let tv = self.tab_view.clone();
            let act = gio::SimpleAction::new(&format!("select-tab-{idx}"), None);
            act.connect_activate(move |_, _| {
                let n = tv.n_pages();
                if n == 0 {
                    return;
                }
                let target = if idx == 9 {
                    n - 1
                } else {
                    (idx - 1).min(n - 1)
                };
                tv.set_selected_page(&tv.nth_page(target));
            });
            win.add_action(&act);
        }

        // Tab context menu actions
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("tab-pin-toggle", None);
            act.connect_activate(move |_, _| {
                if let Some(page) = this.context_or_selected_page() {
                    let pinned = !page.is_pinned();
                    this.tab_view.set_page_pinned(&page, pinned);
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("tab-duplicate", None);
            act.connect_activate(move |_, _| {
                if let Some(page) = this.context_or_selected_page() {
                    let url = page
                        .child()
                        .downcast::<WebView>()
                        .ok()
                        .and_then(|wv| wv.uri())
                        .map(|u| u.to_string())
                        .unwrap_or_else(|| DEFAULT_FIGMA_URL.to_string());
                    this.open_tab(&url, true);
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("tab-copy-link", None);
            act.connect_activate(move |_, _| {
                if let Some(page) = this.context_or_selected_page() {
                    if let Ok(wv) = page.child().downcast::<WebView>() {
                        if let Some(uri) = wv.uri() {
                            this.copy_text_to_clipboard(uri.as_str());
                            this.show_toast(&tr("Link copied to clipboard"));
                        }
                    }
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("tab-close-others", None);
            act.connect_activate(move |_, _| {
                if let Some(keep) = this.context_or_selected_page() {
                    this.tab_view.close_other_pages(&keep);
                }
            });
            win.add_action(&act);
        }
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("tab-close-context", None);
            act.connect_activate(move |_, _| {
                if let Some(page) = this.context_or_selected_page() {
                    if page.is_pinned() {
                        this.tab_view.set_page_pinned(&page, false);
                    }
                    this.tab_view.close_page(&page);
                }
            });
            win.add_action(&act);
        }

        // Keyboard shortcuts dialog (Ctrl+?)
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("show-shortcuts", None);
            act.connect_activate(move |_, _| {
                this.show_shortcuts_dialog();
            });
            win.add_action(&act);
        }

        // About dialog with interactive eye-tracking Bauhaus Toucan
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("about", None);
            act.connect_activate(move |_, _| {
                let about = adw::AboutDialog::builder()
                    .application_name("Figment")
                    .application_icon("io.github.radomilcz.Figment")
                    .version(env!("CARGO_PKG_VERSION"))
                    .developer_name("Radomil Martinec")
                    .website("https://github.com/radomilcz/figment")
                    .issue_url("https://github.com/radomilcz/figment/issues")
                    .comments(&tr("Native GNOME (GTK4 + libadwaita + WebKitGTK) wrapper for Figma with tabs and built-in local font support."))
                    .license_type(gtk4::License::Gpl30)
                    .build();

                // Replace the static 128px app icon with our live eye-tracking Toucan canvas
                if let Some(root) = about.child() {
                    if let Some(img) = find_icon_image(&root, "io.github.radomilcz.Figment") {
                        if let Some(parent_box) =
                            img.parent().and_then(|p| p.downcast::<gtk4::Box>().ok())
                        {
                            let toucan = create_about_toucan(128, &root);
                            img.set_visible(false);
                            parent_box.prepend(&toucan);
                        }
                    }
                }

                about.present(Some(&this.window));
            });
            win.add_action(&act);
        }
    }

    /// Runs a background font scan, reporting progress & completion strictly to the caller's UI.
    fn run_font_rescan<P, D>(&self, on_progress: P, on_done: D) -> bool
    where
        P: Fn(usize, usize) + 'static,
        D: FnOnce(usize, usize) + 'static,
    {
        if self.is_scanning_fonts.replace(true) {
            return false;
        }

        enum ScanEvent {
            Progress(usize, usize),
            Done(usize, usize),
        }

        let custom_dirs = self.app_config.borrow().custom_font_dirs.clone();
        let catalog = self.catalog.clone();
        let flag = self.is_scanning_fonts.clone();
        let (tx, rx) = std::sync::mpsc::channel::<ScanEvent>();

        thread::spawn(move || {
            let mut last_sent = 0usize;
            let fresh = FontCatalog::scan_with_progress(&custom_dirs, |done, total| {
                if done == 0 || done == total || done.saturating_sub(last_sent) >= 5 {
                    last_sent = done;
                    let _ = tx.send(ScanEvent::Progress(done, total));
                }
            });
            let families = fresh.family_count();
            let faces = fresh.total_faces;
            if let Ok(mut guard) = catalog.write() {
                *guard = fresh;
            }
            let _ = tx.send(ScanEvent::Done(families, faces));
        });

        let mut on_done = Some(on_done);
        glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
            let mut finished = None;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    ScanEvent::Progress(done, total) => on_progress(done, total),
                    ScanEvent::Done(families, faces) => finished = Some((families, faces)),
                }
            }

            if let Some((families, faces)) = finished {
                flag.set(false);
                if let Some(cb) = on_done.take() {
                    cb(families, faces);
                }
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        true
    }

    /// Rescans fonts from the main menu / Ctrl+Shift+F, displaying the progress bar under the main header bar.
    fn trigger_main_window_font_rescan(&self) {
        let this_prog = self.clone();
        let this_done = self.clone();
        let started = self.run_font_rescan(
            move |done, total| {
                let frac = if total > 0 {
                    (done as f64 / total as f64).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                this_prog.font_scan_bar.set_fraction(frac);
                this_prog.font_scan_label.set_text(&tr_f(
                    "Scanning local fonts… {done} / {total}",
                    &[
                        ("done", done.to_string()),
                        ("total", total.to_string()),
                    ],
                ));
            },
            move |families, faces| {
                this_done.font_scan_bar.set_fraction(1.0);
                let msg = tr_f(
                    "Loaded {families} font families ({faces} faces)",
                    &[
                        ("families", families.to_string()),
                        ("faces", faces.to_string()),
                    ],
                );
                this_done.font_scan_label.set_text(&msg);
                this_done.show_toast(&msg);

                let rev = this_done.font_scan_revealer.clone();
                glib::timeout_add_local_once(
                    std::time::Duration::from_millis(750),
                    move || {
                        rev.set_reveal_child(false);
                    },
                );
            },
        );
        if started {
            self.font_scan_bar.set_fraction(0.0);
            self.font_scan_label.set_text(&tr("Scanning local fonts…"));
            self.font_scan_revealer.set_reveal_child(true);
        }
    }

    fn show_preferences_dialog(&self) {
        let dialog = adw::PreferencesDialog::builder()
            .title(&tr("Preferences"))
            .build();

        // =========================================================================
        // Page 1: General (Appearance & Language, Behavior, Storage)
        // =========================================================================
        let general_page = adw::PreferencesPage::builder()
            .name("general")
            .title(&tr("General"))
            .icon_name("preferences-system-symbolic")
            .build();

        // --- Group 1: Appearance & Language ---
        let appearance_group = adw::PreferencesGroup::builder()
            .title(&tr("Appearance & Language"))
            .build();

        // Language selector (Follow System + native language names)
        let lang_items: Vec<String> = std::iter::once(tr("Follow System"))
            .chain(AVAILABLE_LANGUAGES.iter().map(|(_, native)| (*native).to_string()))
            .collect();
        let lang_refs: Vec<&str> = lang_items.iter().map(|s| s.as_str()).collect();
        let lang_model = gtk4::StringList::new(&lang_refs);
        let initial_lang_idx = {
            let cur = self.app_config.borrow().language.clone();
            if cur.is_empty() {
                0
            } else {
                AVAILABLE_LANGUAGES
                    .iter()
                    .position(|(code, _)| *code == cur)
                    .map(|i| (i + 1) as u32)
                    .unwrap_or(0)
            }
        };
        let lang_row = adw::ComboRow::builder()
            .title(&tr("Language"))
            .model(&lang_model)
            .selected(initial_lang_idx)
            .build();
        {
            let this = self.clone();
            let dlg = dialog.clone();
            lang_row.connect_selected_notify(move |row| {
                let idx = row.selected() as usize;
                let new_code = if idx == 0 {
                    String::new()
                } else {
                    AVAILABLE_LANGUAGES
                        .get(idx - 1)
                        .map(|(code, _)| (*code).to_string())
                        .unwrap_or_default()
                };
                let changed = {
                    let mut cfg = this.app_config.borrow_mut();
                    if cfg.language != new_code {
                        cfg.language = new_code;
                        cfg.save();
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    let toast = adw::Toast::builder()
                        .title(tr("Restart Figment to apply the language change"))
                        .button_label(&tr("Restart"))
                        .timeout(0)
                        .build();
                    let this_restart = this.clone();
                    toast.connect_button_clicked(move |_| {
                        this_restart.restart_app();
                    });
                    dlg.add_toast(toast);
                }
            });
        }
        appearance_group.add(&lang_row);

        // Appearance (Color scheme: Follow System / Light / Dark)
        let scheme_labels = [tr("Follow System"), tr("Light"), tr("Dark")];
        let scheme_refs: Vec<&str> = scheme_labels.iter().map(|s| s.as_str()).collect();
        let scheme_model = gtk4::StringList::new(&scheme_refs);
        let initial_scheme_idx = match self.app_config.borrow().color_scheme.as_str() {
            "light" => 1,
            "dark" => 2,
            _ => 0,
        };
        let scheme_row = adw::ComboRow::builder()
            .title(&tr("Appearance"))
            .model(&scheme_model)
            .selected(initial_scheme_idx)
            .build();
        {
            let cfg_ref = self.app_config.clone();
            scheme_row.connect_selected_notify(move |row| {
                let code = match row.selected() {
                    1 => "light",
                    2 => "dark",
                    _ => "system",
                };
                {
                    let mut cfg = cfg_ref.borrow_mut();
                    if cfg.color_scheme != code {
                        cfg.color_scheme = code.to_string();
                        cfg.save();
                    }
                }
                apply_color_scheme(code);
            });
        }
        appearance_group.add(&scheme_row);

        // Startup animation switch
        let splash_row = adw::SwitchRow::builder()
            .title(&tr("Startup Animation"))
            .subtitle(&tr("Show the animated logo while Figment starts"))
            .active(self.app_config.borrow().show_splash)
            .build();
        {
            let cfg_ref = self.app_config.clone();
            splash_row.connect_active_notify(move |row| {
                let mut cfg = cfg_ref.borrow_mut();
                cfg.show_splash = row.is_active();
                cfg.save();
            });
        }
        appearance_group.add(&splash_row);

        general_page.add(&appearance_group);

        // --- Group 2: Behavior ---
        let behavior_group = adw::PreferencesGroup::builder()
            .title(&tr("Behavior"))
            .build();

        let restore_tabs_row = adw::SwitchRow::builder()
            .title(&tr("Restore Open Tabs"))
            .subtitle(&tr("Reopen your previous tabs when launching Figment"))
            .active(self.app_config.borrow().restore_tabs)
            .build();
        {
            let cfg_ref = self.app_config.clone();
            restore_tabs_row.connect_active_notify(move |row| {
                let mut cfg = cfg_ref.borrow_mut();
                cfg.restore_tabs = row.is_active();
                cfg.save();
            });
        }
        behavior_group.add(&restore_tabs_row);

        let notifications_row = adw::SwitchRow::builder()
            .title(&tr("Desktop Notifications"))
            .subtitle(&tr("Show Figma mentions and comments as GNOME notifications"))
            .active(self.app_config.borrow().notifications)
            .build();
        {
            let cfg_ref = self.app_config.clone();
            notifications_row.connect_active_notify(move |row| {
                let mut cfg = cfg_ref.borrow_mut();
                cfg.notifications = row.is_active();
                cfg.save();
            });
        }
        behavior_group.add(&notifications_row);

        // Exports folder picker + reset button
        let exports_row = adw::ActionRow::builder()
            .title(&tr("Exports Folder"))
            .subtitle_lines(1)
            .build();
        let reset_exports_btn = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text(&tr("Reset to Default"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat"])
            .build();
        let choose_exports_btn = gtk4::Button::builder()
            .icon_name("folder-open-symbolic")
            .tooltip_text(&tr("Choose Folder…"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat"])
            .build();
        exports_row.add_suffix(&reset_exports_btn);
        exports_row.add_suffix(&choose_exports_btn);

        let refresh_exports_row: Rc<dyn Fn()> = {
            let cfg_ref = self.app_config.clone();
            let row = exports_row.clone();
            let reset_btn = reset_exports_btn.clone();
            Rc::new(move || {
                if let Some(dir) = cfg_ref.borrow().download_dir.as_ref() {
                    row.set_subtitle(&dir.display().to_string());
                    reset_btn.set_visible(true);
                } else {
                    row.set_subtitle(&tr("Default (Downloads)"));
                    reset_btn.set_visible(false);
                }
            })
        };
        refresh_exports_row();

        {
            let this = self.clone();
            let refresh = refresh_exports_row.clone();
            choose_exports_btn.connect_clicked(move |_| {
                let chooser = gtk4::FileDialog::builder()
                    .title(&tr("Choose Exports Folder"))
                    .modal(true)
                    .build();
                if let Some(current) = this
                    .app_config
                    .borrow()
                    .download_dir
                    .clone()
                    .or_else(dirs::download_dir)
                {
                    let f = gio::File::for_path(current);
                    chooser.set_initial_folder(Some(&f));
                }
                let cfg_cb = this.app_config.clone();
                let refresh_cb = refresh.clone();
                chooser.select_folder(Some(&this.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            {
                                let mut cfg = cfg_cb.borrow_mut();
                                cfg.download_dir = Some(path);
                                cfg.save();
                            }
                            refresh_cb();
                        }
                    }
                });
            });
        }
        {
            let cfg_ref = self.app_config.clone();
            let refresh = refresh_exports_row.clone();
            reset_exports_btn.connect_clicked(move |_| {
                {
                    let mut cfg = cfg_ref.borrow_mut();
                    cfg.download_dir = None;
                    cfg.save();
                }
                refresh();
            });
        }
        behavior_group.add(&exports_row);

        general_page.add(&behavior_group);

        // --- Group 3: Storage ---
        let storage_group = adw::PreferencesGroup::builder()
            .title(&tr("Storage"))
            .build();

        let cache_row = adw::ActionRow::builder()
            .title(&tr("Cache"))
            .subtitle(&tr("Clears temporary files without signing you out of Figma"))
            .build();
        let clear_cache_btn = gtk4::Button::builder()
            .label(&tr("Clear"))
            .valign(gtk4::Align::Center)
            .build();
        {
            let net_session = self.network_session.clone();
            let dlg = dialog.clone();
            clear_cache_btn.connect_clicked(move |btn| {
                let Some(wdm) = net_session.website_data_manager() else {
                    return;
                };
                btn.set_sensitive(false);
                let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
                wdm.clear(
                    WebsiteDataTypes::DISK_CACHE | WebsiteDataTypes::MEMORY_CACHE,
                    glib::TimeSpan::from_seconds(0),
                    gio::Cancellable::NONE,
                    move |res| {
                        let _ = tx.send(res.map_err(|e| e.to_string()));
                    },
                );
                let btn_poll = btn.clone();
                let dlg_poll = dlg.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
                    match rx.try_recv() {
                        Ok(_) => {
                            btn_poll.set_sensitive(true);
                            dlg_poll.add_toast(
                                adw::Toast::builder()
                                    .title(tr("Cache cleared"))
                                    .timeout(3)
                                    .build(),
                            );
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            btn_poll.set_sensitive(true);
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    }
                });
            });
        }
        cache_row.add_suffix(&clear_cache_btn);
        storage_group.add(&cache_row);

        general_page.add(&storage_group);
        dialog.add(&general_page);

        // =========================================================================
        // Page 2: Fonts
        // =========================================================================
        let page = adw::PreferencesPage::builder()
            .name("fonts")
            .title(&tr("Fonts"))
            .icon_name("font-x-generic-symbolic")
            .build();

        // === Group 1: Overview & Searchable Font Browser ===
        let overview_group = adw::PreferencesGroup::new();

        // Port conflict notice shown ONLY when something is wrong (GNOME HIG: quiet when healthy)
        if !self.font_status.primary_bound {
            let warn_row = adw::ActionRow::builder()
                .title(&tr("Another Font Service Is Active"))
                .subtitle(&tr_f(
                    "Port {port} is already used by another process. Figment is relying on the existing service.",
                    &[("port", PRIMARY_PORT.to_string())],
                ))
                .build();
            let warn_icon = gtk4::Image::from_icon_name("dialog-warning-symbolic");
            warn_icon.add_css_class("warning");
            warn_row.add_prefix(&warn_icon);
            overview_group.add(&warn_row);
        }

        // Primary clickable row -> slides into searchable Font Browser subpage
        let fonts_row = adw::ActionRow::builder()
            .title(&tr("Available Local Fonts"))
            .activatable(true)
            .build();

        // Prefix stack: switches seamlessly between green checkmark and AdwSpinner while scanning (zero layout jump)
        let prefix_stack = gtk4::Stack::new();
        prefix_stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
        let ok_icon = gtk4::Image::from_icon_name("emblem-ok-symbolic");
        ok_icon.add_css_class("success");
        let scan_spinner = adw::Spinner::new();
        prefix_stack.add_named(&ok_icon, Some("ok"));
        prefix_stack.add_named(&scan_spinner, Some("loading"));
        prefix_stack.set_visible_child_name("ok");
        fonts_row.add_prefix(&prefix_stack);

        let rescan_btn = gtk4::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(&tr("Reload Local Fonts"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat"])
            .build();
        fonts_row.add_suffix(&rescan_btn);
        fonts_row.add_suffix(&gtk4::Image::from_icon_name("go-next-symbolic"));
        overview_group.add(&fonts_row);

        // Native PreferencesRow with ProgressBar inside the same card — shown ONLY while scanning from this dialog
        let dlg_progress_bar = gtk4::ProgressBar::builder()
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .margin_start(14)
            .margin_end(14)
            .margin_top(12)
            .margin_bottom(12)
            .build();
        let dlg_progress_row = adw::PreferencesRow::builder()
            .activatable(false)
            .selectable(false)
            .visible(false)
            .child(&dlg_progress_bar)
            .build();
        overview_group.add(&dlg_progress_row);

        // Push searchable font browser subpage on row click
        {
            let catalog = self.catalog.clone();
            let dlg = dialog.clone();
            fonts_row.connect_activated(move |_| {
                let subpage = build_font_browser_subpage(&catalog);
                dlg.push_subpage(&subpage);
            });
        }

        page.add(&overview_group);

        // === Group 2: Custom Watched Folders (using native libadwaita AdwButtonRow) ===
        let custom_group = adw::PreferencesGroup::builder()
            .title(&tr("Custom Folders"))
            .description(&tr("Additional directories scanned for local fonts. Reload the Figma tab after making changes."))
            .build();

        // Official libadwaita 1.6+ ButtonRow at the bottom of the boxed list
        let add_folder_row = adw::ButtonRow::builder()
            .title(&tr("Add Folder…"))
            .start_icon_name("list-add-symbolic")
            .build();

        page.add(&custom_group);

        // === Group 3: Collapsible System Folders & Technical Details (quiet by default) ===
        let details_group = adw::PreferencesGroup::new();

        let default_dirs = { self.catalog.read().unwrap().default_dirs.clone() };
        let existing_default_count = default_dirs.iter().filter(|d| d.exists()).count();
        let system_expander = adw::ExpanderRow::builder()
            .title(&tr("System Font Folders"))
            .subtitle(&tr_f(
                "{active} of {total} directories available",
                &[
                    ("active", existing_default_count.to_string()),
                    ("total", default_dirs.len().to_string()),
                ],
            ))
            .build();
        system_expander.add_prefix(&gtk4::Image::from_icon_name("folder-symbolic"));

        for dir in default_dirs {
            let exists = dir.exists();
            let row = adw::ActionRow::builder()
                .title(&dir.display().to_string())
                .subtitle_lines(1)
                .build();
            if !exists {
                row.add_css_class("dim-label");
                row.set_subtitle(&tr("Not present on this system"));
            } else {
                let open_btn = gtk4::Button::builder()
                    .icon_name("folder-open-symbolic")
                    .tooltip_text(&tr("Open Folder"))
                    .valign(gtk4::Align::Center)
                    .css_classes(["flat"])
                    .build();
                let open_dir = dir.clone();
                let win_ref = self.window.clone();
                open_btn.connect_clicked(move |_| {
                    let f = gio::File::for_path(&open_dir);
                    gtk4::FileLauncher::new(Some(&f)).launch(
                        Some(&win_ref),
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                });
                row.add_suffix(&open_btn);
            }
            system_expander.add_row(&row);
        }
        details_group.add(&system_expander);

        // Technical details expander (port, indexed files count)
        let tech_expander = adw::ExpanderRow::builder()
            .title(&tr("Technical Details"))
            .build();
        tech_expander.add_prefix(&gtk4::Image::from_icon_name("preferences-system-symbolic"));

        let endpoint_row = adw::ActionRow::builder()
            .title(&tr("Local Endpoint"))
            .subtitle(&format!("http://127.0.0.1:{PRIMARY_PORT}"))
            .css_classes(["property"])
            .build();
        tech_expander.add_row(&endpoint_row);

        let files_count_row = adw::ActionRow::builder()
            .title(&tr("Indexed Font Files"))
            .css_classes(["property"])
            .build();
        tech_expander.add_row(&files_count_row);

        details_group.add(&tech_expander);
        page.add(&details_group);

        // Live helper to refresh stats across both overview row and technical details
        let refresh_stats: Rc<dyn Fn()> = {
            let catalog = self.catalog.clone();
            let fonts_row = fonts_row.clone();
            let files_count_row = files_count_row.clone();
            Rc::new(move || {
                let (families, faces, files) = {
                    let g = catalog.read().unwrap();
                    (g.family_count(), g.total_faces, g.files.len())
                };
                fonts_row.set_subtitle(&tr_f(
                    "{families} families ({faces} faces)",
                    &[
                        ("families", families.to_string()),
                        ("faces", faces.to_string()),
                    ],
                ));
                files_count_row.set_subtitle(&files.to_string());
            })
        };
        refresh_stats();

        // Dialog-local rescan: progress bar & toast stay strictly inside the dialog (main window stays untouched)
        let run_dialog_rescan: Rc<dyn Fn()> = {
            let this = self.clone();
            let dlg = dialog.clone();
            let refresh_stats = refresh_stats.clone();
            let fonts_row = fonts_row.clone();
            let prefix_stack = prefix_stack.clone();
            let rescan_btn_ref = rescan_btn.clone();
            let dlg_bar = dlg_progress_bar.clone();
            let dlg_row = dlg_progress_row.clone();
            Rc::new(move || {
                let f_row_prog = fonts_row.clone();
                let bar_prog = dlg_bar.clone();

                let refresh_done = refresh_stats.clone();
                let stack_done = prefix_stack.clone();
                let btn_done = rescan_btn_ref.clone();
                let dlg_done = dlg.clone();
                let bar_done = dlg_bar.clone();
                let row_done = dlg_row.clone();

                let started = this.run_font_rescan(
                    move |done, total| {
                        let frac = if total > 0 {
                            (done as f64 / total as f64).clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        bar_prog.set_fraction(frac);
                        f_row_prog.set_subtitle(&tr_f(
                            "Scanning local fonts… {done} / {total}",
                            &[
                                ("done", done.to_string()),
                                ("total", total.to_string()),
                            ],
                        ));
                    },
                    move |families, faces| {
                        bar_done.set_fraction(1.0);
                        stack_done.set_visible_child_name("ok");
                        btn_done.set_sensitive(true);
                        refresh_done();
                        dlg_done.add_toast(
                            adw::Toast::builder()
                                .title(tr_f(
                                    "Loaded {families} font families ({faces} faces)",
                                    &[
                                        ("families", families.to_string()),
                                        ("faces", faces.to_string()),
                                    ],
                                ))
                                .timeout(3)
                                .build(),
                        );
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(650),
                            move || {
                                row_done.set_visible(false);
                            },
                        );
                    },
                );

                if started {
                    rescan_btn_ref.set_sensitive(false);
                    prefix_stack.set_visible_child_name("loading");
                    fonts_row.set_subtitle(&tr("Scanning local fonts…"));
                    dlg_bar.set_fraction(0.0);
                    dlg_row.set_visible(true);
                }
            })
        };

        {
            let run = run_dialog_rescan.clone();
            rescan_btn.connect_clicked(move |_| run());
        }

        // Rebuild custom folder rows + keep AdwButtonRow cleanly pinned at the bottom
        let custom_rows: Rc<RefCell<Vec<gtk4::Widget>>> = Rc::new(RefCell::new(Vec::new()));
        let rebuild_custom_rows: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

        let rebuild_fn: Rc<dyn Fn()> = {
            let this = self.clone();
            let custom_group = custom_group.clone();
            let custom_rows = custom_rows.clone();
            let add_row = add_folder_row.clone();
            let rebuild_ref = rebuild_custom_rows.clone();
            let run_rescan = run_dialog_rescan.clone();
            Rc::new(move || {
                for w in custom_rows.borrow_mut().drain(..) {
                    custom_group.remove(&w);
                }

                let dirs = this.app_config.borrow().custom_font_dirs.clone();
                for dir in dirs {
                    let folder_name = dir
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| dir.display().to_string());
                    let exists = dir.exists();
                    let subtitle = if exists {
                        dir.display().to_string()
                    } else {
                        tr_f(
                            "{path} (not found)",
                            &[("path", dir.display().to_string())],
                        )
                    };

                    let row = adw::ActionRow::builder()
                        .title(&folder_name)
                        .subtitle(&subtitle)
                        .subtitle_lines(1)
                        .build();
                    let icon = gtk4::Image::from_icon_name(if exists {
                        "folder-symbolic"
                    } else {
                        "dialog-warning-symbolic"
                    });
                    if !exists {
                        icon.add_css_class("warning");
                    }
                    row.add_prefix(&icon);

                    if exists {
                        let open_btn = gtk4::Button::builder()
                            .icon_name("folder-open-symbolic")
                            .tooltip_text(&tr("Open Folder"))
                            .valign(gtk4::Align::Center)
                            .css_classes(["flat"])
                            .build();
                        let open_dir = dir.clone();
                        let win_ref = this.window.clone();
                        open_btn.connect_clicked(move |_| {
                            let f = gio::File::for_path(&open_dir);
                            gtk4::FileLauncher::new(Some(&f)).launch(
                                Some(&win_ref),
                                gio::Cancellable::NONE,
                                |_| {},
                            );
                        });
                        row.add_suffix(&open_btn);
                    }

                    let remove_btn = gtk4::Button::builder()
                        .icon_name("user-trash-symbolic")
                        .tooltip_text(&tr("Remove Folder"))
                        .valign(gtk4::Align::Center)
                        .css_classes(["flat"])
                        .build();
                    let this_rm = this.clone();
                    let dir_rm = dir.clone();
                    let rebuild_rm = rebuild_ref.clone();
                    let rescan_rm = run_rescan.clone();
                    remove_btn.connect_clicked(move |_| {
                        if this_rm.app_config.borrow_mut().remove_font_dir(&dir_rm) {
                            this_rm
                                .font_watcher
                                .update_dirs(&this_rm.app_config.borrow().custom_font_dirs);
                            if let Some(cb) = rebuild_rm.borrow().as_ref() {
                                cb();
                            }
                            rescan_rm();
                        }
                    });
                    row.add_suffix(&remove_btn);

                    custom_group.add(&row);
                    custom_rows.borrow_mut().push(row.upcast());
                }

                // Always keep "Add Folder…" ButtonRow as the last row of the boxed list
                custom_group.add(&add_row);
                custom_rows.borrow_mut().push(add_row.clone().upcast());
            })
        };

        *rebuild_custom_rows.borrow_mut() = Some(rebuild_fn.clone());
        rebuild_fn();

        {
            let this = self.clone();
            let dlg = dialog.clone();
            let rebuild_add = rebuild_fn.clone();
            let rescan_add = run_dialog_rescan.clone();
            add_folder_row.connect_activated(move |_| {
                let chooser = gtk4::FileDialog::builder()
                    .title(&tr("Choose Font Folder"))
                    .modal(true)
                    .build();
                let this_cb = this.clone();
                let dlg_cb = dlg.clone();
                let rebuild_cb = rebuild_add.clone();
                let rescan_cb = rescan_add.clone();
                chooser.select_folder(Some(&this.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            if this_cb.app_config.borrow_mut().add_font_dir(path) {
                                this_cb
                                    .font_watcher
                                    .update_dirs(&this_cb.app_config.borrow().custom_font_dirs);
                                rebuild_cb();
                                rescan_cb();
                            } else {
                                dlg_cb.add_toast(
                                    adw::Toast::builder()
                                        .title(tr("This folder is already watched"))
                                        .timeout(3)
                                        .build(),
                                );
                            }
                        }
                    }
                });
            });
        }

        dialog.add(&page);
        dialog.present(Some(&self.window));
    }

    fn restart_app(&self) {
        self.save_session(&self.window);
        if let Ok(exe) = std::env::current_exe() {
            let mut cmd = std::process::Command::new("sh");
            cmd.arg("-c")
                .arg("sleep 0.45 && exec \"$1\"")
                .arg("figment-restart")
                .arg(exe)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            if let Some(orig) = original_language_env() {
                cmd.env("LANGUAGE", orig);
            } else {
                cmd.env_remove("LANGUAGE");
            }
            let _ = cmd.spawn();
        }
        self.app.quit();
    }

    fn setup_font_watcher(&self, rx: std::sync::mpsc::Receiver<()>) {
        let this = self.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            let mut changed = false;
            while rx.try_recv().is_ok() {
                changed = true;
            }
            if changed && !this.is_scanning_fonts.get() {
                let this_done = this.clone();
                this.run_font_rescan(
                    |_, _| {},
                    move |families, faces| {
                        let toast = adw::Toast::builder()
                            .title(tr_f(
                                "Font changes detected ({families} families, {faces} faces)",
                                &[
                                    ("families", families.to_string()),
                                    ("faces", faces.to_string()),
                                ],
                            ))
                            .button_label(&tr("Reload Tab"))
                            .action_name("win.reload-tab")
                            .timeout(6)
                            .build();
                        this_done.toast_overlay.add_toast(toast);
                    },
                );
            }
            glib::ControlFlow::Continue
        });
    }

    fn context_or_selected_page(&self) -> Option<adw::TabPage> {
        self.context_tab_page
            .borrow()
            .clone()
            .or_else(|| self.tab_view.selected_page())
    }

    fn copy_text_to_clipboard(&self, text: &str) {
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(text);
        }
    }

    fn show_shortcuts_dialog(&self) {
        let dialog = adw::ShortcutsDialog::new();

        let sec_tabs = adw::ShortcutsSection::new(Some(&tr("Tabs")));
        sec_tabs.add(adw::ShortcutsItem::from_action(&tr("New Tab"), "win.new-tab"));
        sec_tabs.add(adw::ShortcutsItem::from_action(&tr("Close Tab"), "win.close-tab"));
        sec_tabs.add(adw::ShortcutsItem::from_action(&tr("Next Tab"), "win.next-tab"));
        sec_tabs.add(adw::ShortcutsItem::from_action(&tr("Previous Tab"), "win.prev-tab"));
        sec_tabs.add(adw::ShortcutsItem::new(&tr("Switch to Tab 1–9"), "<Primary>1...9"));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("Tab Overview"),
            "win.tab-overview",
        ));
        dialog.add(sec_tabs);

        let sec_nav = adw::ShortcutsSection::new(Some(&tr("Navigation")));
        sec_nav.add(adw::ShortcutsItem::from_action(&tr("Back"), "win.go-back"));
        sec_nav.add(adw::ShortcutsItem::from_action(&tr("Forward"), "win.go-forward"));
        sec_nav.add(adw::ShortcutsItem::from_action(&tr("Reload Tab"), "win.reload-tab"));
        sec_nav.add(adw::ShortcutsItem::from_action(&tr("Figma Home"), "win.go-home"));
        sec_nav.add(adw::ShortcutsItem::from_action(&tr("Copy Link"), "win.copy-url"));
        dialog.add(sec_nav);

        let sec_view = adw::ShortcutsSection::new(Some(&tr("View & Fonts")));
        sec_view.add(adw::ShortcutsItem::from_action(&tr("Zoom In"), "win.zoom-in"));
        sec_view.add(adw::ShortcutsItem::from_action(&tr("Zoom Out"), "win.zoom-out"));
        sec_view.add(adw::ShortcutsItem::from_action(&tr("Reset Zoom"), "win.zoom-reset"));
        sec_view.add(adw::ShortcutsItem::from_action(&tr("Fullscreen"), "win.toggle-fullscreen"));
        sec_view.add(adw::ShortcutsItem::from_action(
            &tr("Preferences"),
            "win.show-preferences",
        ));
        sec_view.add(adw::ShortcutsItem::from_action(
            &tr("Reload Local Fonts"),
            "win.reload-fonts",
        ));
        dialog.add(sec_view);

        dialog.present(Some(&self.window));
    }

    fn active_webview(&self) -> Option<WebView> {
        let page = self.tab_view.selected_page()?;
        page.child().downcast::<WebView>().ok()
    }

    fn update_nav_sensitivity(&self) {
        if let Some(wv) = self.active_webview() {
            self.back_btn.set_sensitive(wv.can_go_back());
            self.forward_btn.set_sensitive(wv.can_go_forward());
            if wv.is_loading() {
                self.reload_btn.set_icon_name("process-stop-symbolic");
                self.reload_btn
                    .set_tooltip_text(Some(&tr("Stop Loading")));
            } else {
                self.reload_btn.set_icon_name("view-refresh-symbolic");
                self.reload_btn
                    .set_tooltip_text(Some(&tr("Reload (Ctrl+R)")));
            }
        } else {
            self.back_btn.set_sensitive(false);
            self.forward_btn.set_sensitive(false);
        }
    }

    fn show_toast(&self, text: &str) {
        let toast = adw::Toast::builder().title(text).timeout(4).build();
        self.toast_overlay.add_toast(toast);
    }

    fn save_session(&self, win: &adw::ApplicationWindow) {
        let mut tabs = Vec::new();
        let mut pinned_tabs = Vec::new();
        let n = self.tab_view.n_pages();
        for i in 0..n {
            let page = self.tab_view.nth_page(i);
            if let Ok(wv) = page.child().downcast::<WebView>() {
                if let Some(uri) = wv.uri() {
                    tabs.push(uri.to_string());
                    pinned_tabs.push(page.is_pinned());
                }
            }
        }
        let active_index = self
            .tab_view
            .selected_page()
            .map(|p| self.tab_view.page_position(&p) as usize)
            .unwrap_or(0);

        let (width, height) = win.default_size();
        let state = SessionState {
            tabs,
            pinned_tabs,
            active_index,
            width,
            height,
            maximized: win.is_maximized(),
        };
        state.save();
    }
}

fn find_icon_image(widget: &gtk4::Widget, target_icon: &str) -> Option<gtk4::Image> {
    if let Ok(img) = widget.clone().downcast::<gtk4::Image>() {
        if img.icon_name().as_deref() == Some(target_icon) {
            return Some(img);
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find_icon_image(&c, target_icon) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn apply_color_scheme(scheme: &str) {
    let manager = adw::StyleManager::default();
    let adw_scheme = match scheme {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    };
    manager.set_color_scheme(adw_scheme);
}

fn build_font_browser_subpage(catalog: &SharedFontCatalog) -> adw::NavigationPage {
    let families = { catalog.read().unwrap().families_summary() };

    let header = adw::HeaderBar::new();

    let search_entry = gtk4::SearchEntry::builder()
        .placeholder_text(&tr("Search fonts…"))
        .hexpand(true)
        .build();
    let search_clamp = adw::Clamp::builder()
        .maximum_size(520)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .child(&search_entry)
        .build();

    let list_box = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();

    let mut rows: Vec<(String, adw::ActionRow)> = Vec::with_capacity(families.len());
    for (family, styles) in &families {
        let styles_text = styles.join(", ");
        let row = adw::ActionRow::builder()
            .title(family)
            .subtitle(&styles_text)
            .subtitle_lines(1)
            .build();
        let count_lbl = gtk4::Label::builder()
            .label(&styles.len().to_string())
            .valign(gtk4::Align::Center)
            .css_classes(["caption", "dim-label"])
            .build();
        row.add_suffix(&count_lbl);
        list_box.append(&row);
        rows.push((family.to_lowercase(), row));
    }

    let list_clamp = adw::Clamp::builder()
        .maximum_size(520)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(18)
        .child(&list_box)
        .build();

    let scrolled = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&list_clamp)
        .build();

    let empty_page = adw::StatusPage::builder()
        .icon_name("system-search-symbolic")
        .title(&tr("No Matching Fonts"))
        .description(&tr("Try a different search query."))
        .build();

    let content_stack = gtk4::Stack::new();
    content_stack.add_named(&scrolled, Some("list"));
    content_stack.add_named(&empty_page, Some("empty"));
    content_stack.set_visible_child_name(if rows.is_empty() { "empty" } else { "list" });

    let stack_ref = content_stack.clone();
    search_entry.connect_search_changed(move |entry| {
        let query = entry.text().trim().to_lowercase();
        let mut visible = 0usize;
        for (lower_name, row) in &rows {
            let show = query.is_empty() || lower_name.contains(&query);
            row.set_visible(show);
            if show {
                visible += 1;
            }
        }
        stack_ref.set_visible_child_name(if visible == 0 { "empty" } else { "list" });
    });

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.add_top_bar(&search_clamp);
    toolbar.set_content(Some(&content_stack));

    adw::NavigationPage::builder()
        .title(&tr("Available Local Fonts"))
        .child(&toolbar)
        .build()
}

fn install_compact_css() {
    let provider = gtk4::CssProvider::new();
    // Remove only AdwTabBar's extra vertical padding when embedded inside AdwHeaderBar,
    // so the HeaderBar keeps the exact standard GNOME/Nautilus height (46 px) and button sizes.
    provider.load_from_string(
        r#"
        headerbar.figment-header tabbar .box {
            padding: 0;
        }
        headerbar.figment-header tabbar tabbox {
            padding-top: 0;
            padding-bottom: 0;
            min-height: 34px;
        }
        headerbar.figment-header tabbar .start-action,
        headerbar.figment-header tabbar .end-action {
            padding-top: 0;
            padding-bottom: 0;
        }
        .figment-splash {
            background-color: var(--window-bg-color);
        }
        .figment-splash-title {
            font-size: 36px;
            font-weight: 800;
            letter-spacing: -0.025em;
            margin-right: 8px;
        }
        "#,
    );
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn clean_figma_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Figma".to_string();
    }
    for suffix in [" – Figma", " - Figma", " | Figma"] {
        if let Some(stripped) = trimmed.strip_suffix(suffix) {
            let s = stripped.trim();
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    trimmed.to_string()
}

fn is_figma_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host == "figma.com" || host.ends_with(".figma.com")
}

fn is_auth_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let auth_hosts = [
        "accounts.google.com",
        "appleid.apple.com",
        "login.microsoftonline.com",
        "login.live.com",
        "okta.com",
        "auth0.com",
        "onelogin.com",
        "sso.figma.com",
    ];
    if auth_hosts
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    {
        return true;
    }
    is_figma_url(raw)
        && (parsed.path().contains("oauth")
            || parsed.path().contains("login")
            || parsed.path().contains("google_sso")
            || parsed.path().contains("saml"))
}

fn sanitize_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_string());
    if base.is_empty() {
        "export".to_string()
    } else {
        base
    }
}

fn unique_destination(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| filename.to_string());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..10_000 {
        let next = dir.join(format!("{stem} ({i}){ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-export{ext}"))
}
