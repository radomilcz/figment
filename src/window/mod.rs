use crate::font_server::{FontServerStatus, PRIMARY_PORT};
use crate::fonts::{FontCatalog, SharedFontCatalog};
use crate::i18n::{AVAILABLE_LANGUAGES, original_language_env, tr, tr_f};
use crate::session::{
    AppConfig, DEFAULT_FIGMA_URL, NEW_DESIGN_URL, NEW_FIGJAM_URL, NEW_SLIDES_URL, SessionState,
    app_cache_dir, app_data_dir,
};
use crate::splash::{SplashOverlay, create_about_toucan};
use crate::watcher::FontWatcher;
use gtk4::{gdk, gio, glib, prelude::*};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;
use webkit6::prelude::*;
use webkit6::{
    CookieAcceptPolicy, CookiePersistentStorage, HardwareAccelerationPolicy, NavigationAction,
    NetworkSession, NotificationPermissionRequest, PermissionRequest, Settings, UserContentManager,
    WebView, WebsiteDataTypes,
};

mod actions;
mod cursor_sync;
mod font_bridge;
mod preferences;
mod util;

use preferences::apply_color_scheme;
use util::{
    clean_figma_title, figma_file_key, figma_link_from_text, is_auth_url, is_figma_url,
    sanitize_filename, unique_destination,
};

/// A tab and the Figma notification it raised.
type PendingNotification = (glib::WeakRef<adw::TabPage>, webkit6::Notification);

/// Mimics Chrome on Linux so Figma:
/// 1. Queries the local font helper on http://127.0.0.1:44950 (Figma only uses that origin
///    for Chromium/Firefox; other browsers get https://figmadaemon.com:44960)
/// 2. Shows Linux/Windows-style Ctrl shortcuts instead of macOS Cmd shortcuts
/// 3. Passes Google OAuth / SSO checks cleanly
const FIGMA_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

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
    /// Last clipboard link offered in a toast, so the same link is not offered twice.
    offered_link: Rc<RefCell<Option<String>>>,
    zoom_reset_btn: gtk4::Button,
    /// Tab and WebKit notification behind the latest desktop notification,
    /// so clicking it can switch to that tab and tell Figma it was clicked.
    last_web_notification: Rc<RefCell<Option<PendingNotification>>>,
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

        let user_content_manager = font_bridge::user_content_manager(&catalog);

        // Navigation buttons
        let back_btn = gtk4::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(tr("Back (Alt+←)"))
            .action_name("win.go-back")
            .build();
        let forward_btn = gtk4::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(tr("Forward (Alt+→)"))
            .action_name("win.go-forward")
            .build();
        let reload_btn = gtk4::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(tr("Reload (Ctrl+R)"))
            .action_name("win.reload-tab")
            .build();
        let home_btn = gtk4::Button::builder()
            .icon_name("go-home-symbolic")
            .tooltip_text(tr("Home – Figma Files (Alt+Home)"))
            .action_name("win.go-home")
            .build();

        let nav_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        nav_box.add_css_class("linked");
        nav_box.append(&back_btn);
        nav_box.append(&forward_btn);

        let new_design_btn = gtk4::Button::builder()
            .icon_name("document-new-symbolic")
            .tooltip_text(tr("New Design File (Ctrl+N)"))
            .action_name("win.new-design")
            .build();

        let new_tab_btn = gtk4::Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text(tr("New Tab (Ctrl+T)"))
            .action_name("win.new-tab")
            .build();

        // TabView, TabBar, TabOverview, TabButton
        let tab_view = adw::TabView::new();
        cursor_sync::install(&user_content_manager, &tab_view);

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
            .tooltip_text(tr("Tab Overview (Ctrl+Shift+O)"))
            .action_name("win.tab-overview")
            .build();

        // Primary menu (GNOME HIG layout)
        let menu = gio::Menu::new();
        let sec_new = gio::Menu::new();
        sec_new.append(Some(&tr("New Design File")), Some("win.new-design"));
        sec_new.append(Some(&tr("New FigJam Board")), Some("win.new-figjam"));
        sec_new.append(Some(&tr("New Slide Deck")), Some("win.new-slides"));
        menu.append_section(None, &sec_new);

        let sec_open = gio::Menu::new();
        sec_open.append(Some(&tr("Open Copied Link")), Some("win.open-copied-link"));
        menu.append_section(None, &sec_open);

        // Zoom as one compact row, like GNOME Text Editor
        let sec_zoom = gio::Menu::new();
        let zoom_item = gio::MenuItem::new(None, None);
        zoom_item.set_attribute_value("custom", Some(&"zoom".to_variant()));
        sec_zoom.append_item(&zoom_item);
        menu.append_section(None, &sec_zoom);

        let sec_about = gio::Menu::new();
        sec_about.append(Some(&tr("Preferences")), Some("win.show-preferences"));
        sec_about.append(Some(&tr("Keyboard Shortcuts")), Some("win.show-shortcuts"));
        sec_about.append(Some(&tr("About Figment")), Some("win.about"));
        menu.append_section(None, &sec_about);

        let menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(tr("Main Menu"))
            .menu_model(&menu)
            .primary(true)
            .build();

        let zoom_reset_btn = gtk4::Button::builder()
            .label("100%")
            .tooltip_text(tr("Reset Zoom (Ctrl+0)"))
            .action_name("win.zoom-reset")
            .hexpand(true)
            .css_classes(["flat", "numeric"])
            .build();
        let zoom_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        zoom_box.append(
            &gtk4::Button::builder()
                .icon_name("zoom-out-symbolic")
                .tooltip_text(tr("Zoom Out (Ctrl+-)"))
                .action_name("win.zoom-out")
                .css_classes(["flat", "circular"])
                .build(),
        );
        zoom_box.append(&zoom_reset_btn);
        zoom_box.append(
            &gtk4::Button::builder()
                .icon_name("zoom-in-symbolic")
                .tooltip_text(tr("Zoom In (Ctrl++)"))
                .action_name("win.zoom-in")
                .css_classes(["flat", "circular"])
                .build(),
        );
        if let Some(popover) = menu_btn.popover().and_downcast::<gtk4::PopoverMenu>() {
            popover.add_child(&zoom_box, "zoom");
        }

        let unfullscreen_btn = gtk4::Button::builder()
            .icon_name("view-restore-symbolic")
            .tooltip_text(tr("Exit Fullscreen (F11)"))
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
        header.pack_end(&new_design_btn);

        // Slim non-blocking progress bar for local font rescans
        let font_scan_label = gtk4::Label::builder()
            .label(tr("Scanning local fonts…"))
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
            .tooltip_text(tr("Close Tab Overview (Esc)"))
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
            offered_link: Rc::new(RefCell::new(None)),
            zoom_reset_btn,
            last_web_notification: Rc::new(RefCell::new(None)),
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
            if !loading && let Some(sp) = &this_load.splash {
                sp.mark_page_ready();
            }
            this_load.update_nav_sensitivity();
        });

        // Forward Figma web notifications (mentions, comments) as native GNOME desktop
        // notifications, and mark the tab they came from unless the user is looking at it
        let app_notif = self.app.clone();
        let cfg_notif = self.app_config.clone();
        let page_notif_weak = page.downgrade();
        let this_notif = self.clone();
        web_view.connect_show_notification(move |_, notif| {
            let Some(page) = page_notif_weak.upgrade() else {
                return true;
            };
            if !this_notif.is_page_in_view(&page) {
                page.set_needs_attention(true);
            }
            if !cfg_notif.borrow().notifications {
                return true;
            }
            let title = notif
                .title()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "Figment".into());
            let body = notif.body().map(|s| s.to_string());
            let g_notif = gio::Notification::new(&title);
            if let Some(b) = body {
                g_notif.set_body(Some(&b));
            }
            g_notif.set_default_action("app.show-web-notification");
            *this_notif.last_web_notification.borrow_mut() =
                Some((page.downgrade(), notif.clone()));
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

        let this_zoom = self.clone();
        web_view.connect_zoom_level_notify(move |_| this_zoom.update_zoom_label());

        // Handle target="_blank" and window.open() (OAuth popups, new Figma files, external links)
        web_view.connect_create(move |parent_wv, nav_action: &NavigationAction| {
            let action = nav_action.clone();
            let target_url = action
                .request()
                .and_then(|r| r.uri())
                .map(|u| u.to_string())
                .unwrap_or_default();
            eprintln!(
                "Figment: new window requested for {}",
                target_url.chars().take(120).collect::<String>()
            );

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
                    .title(tr("Sign In – Figment"))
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
                    if let Some(t) = wv.title()
                        && !t.is_empty()
                    {
                        popup_win_title.set_title(Some(&t));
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
        self.network_session
            .connect_download_started(move |_, download| {
                let source = download
                    .request()
                    .and_then(|r| r.uri())
                    .map(|u| u.chars().take(120).collect::<String>())
                    .unwrap_or_default();
                eprintln!("Figment download: started {source}");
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

                    if this_dec.app_config.borrow().ask_download_location {
                        // WebKit waits until a destination is set, so the dialog can be async.
                        let dialog = gtk4::FileDialog::builder()
                            .title(tr("Save Export"))
                            .modal(true)
                            .initial_folder(&gio::File::for_path(&dl_dir))
                            .initial_name(safe_name.as_str())
                            .build();
                        let dl = dl.clone();
                        let this_dlg = this_dec.clone();
                        dialog.save(
                            Some(&this_dlg.window.clone()),
                            gio::Cancellable::NONE,
                            move |res| match res.ok().and_then(|f| f.path()) {
                                // WebKitGTK 6 wants a plain absolute path, not a file:// URI.
                                Some(path) if path.is_absolute() && path.to_str().is_some() => {
                                    dl.set_allow_overwrite(true);
                                    dl.set_destination(path.to_str().unwrap_or_default());
                                    *this_dlg.last_download_dir.borrow_mut() =
                                        path.parent().map(PathBuf::from);
                                }
                                Some(_) => dl.cancel(),
                                None => dl.cancel(),
                            },
                        );
                        return true;
                    }

                    let dest = unique_destination(&dl_dir, &safe_name);
                    match dest.to_str() {
                        Some(dest) if dest.starts_with('/') => {
                            dl.set_destination(dest);
                            *this_dec.last_download_dir.borrow_mut() = Some(dl_dir);
                            true
                        }
                        _ => false,
                    }
                });

                // "finished" also fires after a failure or a cancelled save dialog.
                let failed = Rc::new(Cell::new(false));
                let failed_flag = failed.clone();
                download.connect_failed(move |_, err| {
                    eprintln!("Figment download: failed: {err}");
                    failed_flag.set(true);
                });

                let this_fin = this.clone();
                download.connect_finished(move |dl| {
                    if failed.get() {
                        return;
                    }
                    eprintln!(
                        "Figment download: saved {}",
                        dl.destination().map(|d| d.to_string()).unwrap_or_default()
                    );
                    let fname = dl
                        .destination()
                        .and_then(|d| {
                            PathBuf::from(d.as_str())
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                        })
                        .unwrap_or_else(|| tr("file"));

                    let toast = adw::Toast::builder()
                        .title(tr_f("Saved: {filename}", &[("filename", fname)]))
                        .button_label(tr("Open Folder"))
                        .action_name("win.open-downloads")
                        .timeout(5)
                        .build();
                    this_fin.toast_overlay.add_toast(toast);
                });
            });
    }

    fn setup_signals(&self) {
        // Coming back to Figment with a Figma link in the clipboard: offer to open it
        let this_focus = self.clone();
        self.window.connect_is_active_notify(move |win| {
            if win.is_active() {
                if let Some(page) = this_focus.tab_view.selected_page() {
                    page.set_needs_attention(false);
                }
                this_focus.offer_clipboard_link();
            }
        });

        // Update window title & nav buttons on tab switch
        let this_sel = self.clone();
        self.tab_view.connect_selected_page_notify(move |tv| {
            if let Some(page) = tv.selected_page() {
                if this_sel.window.is_active() {
                    page.set_needs_attention(false);
                }
                let title = page.title();
                if title.is_empty() || title == "Figma" {
                    this_sel.window.set_title(Some("Figment"));
                } else {
                    this_sel
                        .window
                        .set_title(Some(&format!("{title} – Figment")));
                }
            } else {
                this_sel.window.set_title(Some("Figment"));
            }
            this_sel.update_nav_sensitivity();
            this_sel.update_zoom_label();
        });

        // Open overview "+" new tab
        let this_ov = self.clone();
        self.tab_overview
            .connect_create_tab(move |_| this_ov.open_tab(DEFAULT_FIGMA_URL, true));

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
            Done(usize, usize, bool),
        }

        let custom_dirs = self.app_config.borrow().custom_font_dirs.clone();
        let catalog = self.catalog.clone();
        let flag = self.is_scanning_fonts.clone();
        let this = self.clone();
        let (tx, rx) = std::sync::mpsc::channel::<ScanEvent>();

        thread::spawn(move || {
            let mut last_sent = 0usize;
            let fresh = FontCatalog::scan_with_progress(&custom_dirs, |done, total| {
                if done == 0 || done == total || done.saturating_sub(last_sent) >= 5 {
                    last_sent = done;
                    let _ = tx.send(ScanEvent::Progress(done, total));
                }
            });
            let mut fresh = fresh;
            let families = fresh.family_count();
            let faces = fresh.total_faces;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let mut changed = false;
            if let Ok(mut guard) = catalog.write() {
                changed = fresh.track_changes_from(&guard, now);
                *guard = fresh;
            }
            let _ = tx.send(ScanEvent::Done(families, faces, changed));
        });

        let mut on_done = Some(on_done);
        glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
            let mut finished = None;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    ScanEvent::Progress(done, total) => on_progress(done, total),
                    ScanEvent::Done(families, faces, changed) => {
                        finished = Some((families, faces, changed))
                    }
                }
            }

            if let Some((families, faces, changed)) = finished {
                flag.set(false);
                if changed {
                    this.announce_font_changes(families, faces);
                }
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
                    &[("done", done.to_string()), ("total", total.to_string())],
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
                glib::timeout_add_local_once(std::time::Duration::from_millis(750), move || {
                    rev.set_reveal_child(false);
                });
            },
        );
        if started {
            self.font_scan_bar.set_fraction(0.0);
            self.font_scan_label.set_text(&tr("Scanning local fonts…"));
            self.font_scan_revealer.set_reveal_child(true);
        }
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
                this.run_font_rescan(|_, _| {}, |_, _| {});
            }
            glib::ControlFlow::Continue
        });
    }

    /// Open Figma tabs keep the font list they loaded with, so offer a reload after any change.
    fn announce_font_changes(&self, families: usize, faces: usize) {
        eprintln!("Figment: local fonts changed, now {families} families ({faces} faces)");
        let toast = adw::Toast::builder()
            .title(tr_f(
                "Font changes detected ({families} families, {faces} faces)",
                &[
                    ("families", families.to_string()),
                    ("faces", faces.to_string()),
                ],
            ))
            .button_label(tr("Reload Tab"))
            .action_name("win.reload-tab")
            .timeout(10)
            .build();
        self.toast_overlay.add_toast(toast);
    }

    /// True when the page is the selected tab of the focused window, i.e. the user sees it.
    fn is_page_in_view(&self, page: &adw::TabPage) -> bool {
        self.window.is_active() && self.tab_view.selected_page().as_ref() == Some(page)
    }

    /// Clicking a desktop notification: bring up its tab and let Figma react to the click.
    fn show_last_web_notification(&self) {
        let last = self.last_web_notification.borrow_mut().take();
        if let Some((page, notif)) = last {
            if let Some(page) = page.upgrade() {
                self.tab_view.set_selected_page(&page);
            }
            notif.clicked();
        }
        self.window.present();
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
                self.reload_btn.set_tooltip_text(Some(&tr("Stop Loading")));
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

    /// Reads the clipboard and hands a single Figma file link to `then`, if there is one.
    fn with_clipboard_link(&self, then: impl FnOnce(Option<String>) + 'static) {
        let Some(display) = gdk::Display::default() else {
            then(None);
            return;
        };
        display
            .clipboard()
            .read_text_async(None::<&gio::Cancellable>, move |res| {
                let link = res
                    .ok()
                    .flatten()
                    .and_then(|text| figma_link_from_text(&text));
                then(link);
            });
    }

    fn is_file_open(&self, key: &str) -> bool {
        (0..self.tab_view.n_pages()).any(|i| {
            self.tab_view
                .nth_page(i)
                .child()
                .downcast::<WebView>()
                .ok()
                .and_then(|wv| wv.uri())
                .and_then(|uri| figma_file_key(&uri))
                .is_some_and(|k| k == key)
        })
    }

    fn offer_clipboard_link(&self) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        // Links copied inside Figment (Copy Link, Figma's own copy) are not worth offering.
        if display.clipboard().is_local() {
            return;
        }
        let this = self.clone();
        self.with_clipboard_link(move |link| {
            let Some(link) = link else {
                return;
            };
            if this.offered_link.borrow().as_deref() == Some(link.as_str()) {
                return;
            }
            this.offered_link.replace(Some(link.clone()));
            if figma_file_key(&link).is_some_and(|key| this.is_file_open(&key)) {
                return;
            }
            let toast = adw::Toast::builder()
                .title(tr("Open copied Figma link?"))
                .button_label(tr("Open"))
                .action_name("win.open-link")
                .action_target(&link.to_variant())
                .timeout(8)
                .build();
            this.toast_overlay.add_toast(toast);
        });
    }

    fn open_copied_link(&self) {
        let this = self.clone();
        self.with_clipboard_link(move |link| match link {
            Some(link) => {
                this.offered_link.replace(Some(link.clone()));
                this.open_tab(&link, true);
            }
            None => this.show_toast(&tr("No Figma link in the clipboard")),
        });
    }

    fn update_zoom_label(&self) {
        let level = self.active_webview().map_or(1.0, |wv| wv.zoom_level());
        self.zoom_reset_btn
            .set_label(&format!("{:.0}%", level * 100.0));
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
            if let Ok(wv) = page.child().downcast::<WebView>()
                && let Some(uri) = wv.uri()
            {
                tabs.push(uri.to_string());
                pinned_tabs.push(page.is_pinned());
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
