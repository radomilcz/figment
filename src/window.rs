use crate::font_server::{FontServerStatus, PRIMARY_PORT};
use crate::fonts::{FontCatalog, SharedFontCatalog};
use crate::i18n::{tr, tr_f};
use crate::session::{DEFAULT_FIGMA_URL, SessionState, app_cache_dir, app_data_dir};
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
    NetworkSession, Settings, WebView,
};

/// Mimics Windows WebKit so Figma:
/// 1. Queries the local font helper on 127.0.0.1:44950 (skipped on Linux UA)
/// 2. Keeps Ctrl+C / Ctrl+V / Ctrl+Z shortcuts instead of macOS Cmd shortcuts
/// 3. Uses WebKit-compatible code paths matching WebKitGTK 6.0
const FIGMA_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15";

#[derive(Clone)]
pub struct FigmentWindow {
    pub window: adw::ApplicationWindow,
    tab_view: adw::TabView,
    tab_overview: adw::TabOverview,
    toast_overlay: adw::ToastOverlay,
    network_session: NetworkSession,
    web_settings: Settings,
    catalog: SharedFontCatalog,
    font_status: FontServerStatus,
    back_btn: gtk4::Button,
    forward_btn: gtk4::Button,
    reload_btn: gtk4::Button,
    font_scan_revealer: gtk4::Revealer,
    font_scan_bar: gtk4::ProgressBar,
    font_scan_label: gtk4::Label,
    is_scanning_fonts: Rc<Cell<bool>>,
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

        // Primary menu
        let menu = gio::Menu::new();
        let sec_tabs = gio::Menu::new();
        sec_tabs.append(Some(&tr("New Tab")), Some("win.new-tab"));
        sec_tabs.append(Some(&tr("Tab Overview")), Some("win.tab-overview"));
        sec_tabs.append(Some(&tr("Fullscreen")), Some("win.toggle-fullscreen"));
        menu.append_section(None, &sec_tabs);

        let sec_fonts = gio::Menu::new();
        sec_fonts.append(Some(&tr("Reload Local Fonts")), Some("win.reload-fonts"));
        sec_fonts.append(Some(&tr("Local Fonts Status…")), Some("win.show-fonts-info"));
        menu.append_section(None, &sec_fonts);

        let sec_tools = gio::Menu::new();
        sec_tools.append(Some(&tr("Zoom In")), Some("win.zoom-in"));
        sec_tools.append(Some(&tr("Zoom Out")), Some("win.zoom-out"));
        sec_tools.append(Some(&tr("Reset Zoom")), Some("win.zoom-reset"));
        sec_tools.append(Some(&tr("Web Inspector")), Some("win.toggle-inspector"));
        menu.append_section(None, &sec_tools);

        let sec_about = gio::Menu::new();
        sec_about.append(Some(&tr("About Figment")), Some("win.about"));
        menu.append_section(None, &sec_about);

        let menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(&tr("Main Menu"))
            .menu_model(&menu)
            .primary(true)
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

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header);
        toolbar_view.add_top_bar(&font_scan_revealer);
        toolbar_view.set_content(Some(&tab_view));

        let tab_overview = adw::TabOverview::builder()
            .view(&tab_view)
            .child(&toolbar_view)
            .enable_new_tab(true)
            .build();

        let toast_overlay = adw::ToastOverlay::new();
        toast_overlay.set_child(Some(&tab_overview));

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

        let this = Self {
            window,
            tab_view,
            tab_overview,
            toast_overlay,
            network_session,
            web_settings,
            catalog,
            font_status,
            back_btn,
            forward_btn,
            reload_btn,
            font_scan_revealer,
            font_scan_bar,
            font_scan_label,
            is_scanning_fonts: Rc::new(Cell::new(false)),
            last_download_dir: Rc::new(RefCell::new(None)),
        };

        this.setup_actions();
        this.setup_signals();
        this.setup_downloads();

        // Restore saved tabs, then append any CLI/figma:// URLs
        let mut pages = Vec::new();
        for url in &session.tabs {
            pages.push(this.open_tab(url, false));
        }
        if let Some(page) = pages.get(session.active_index) {
            this.tab_view.set_selected_page(page);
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

        // Keep TabPage loading spinner and reload button synced
        let page_load_weak = page.downgrade();
        let this_load = self.clone();
        web_view.connect_is_loading_notify(move |wv| {
            let loading = wv.is_loading();
            if let Some(page) = page_load_weak.upgrade() {
                page.set_loading(loading);
            }
            this_load.update_nav_sensitivity();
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
                let dl_dir = dirs::download_dir().unwrap_or_else(app_data_dir);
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

        // Reload local fonts in background thread with live progress bar
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("reload-fonts", None);
            act.connect_activate(move |_, _| {
                if this.is_scanning_fonts.replace(true) {
                    return;
                }

                this.font_scan_bar.set_fraction(0.0);
                this.font_scan_label.set_text(&tr("Scanning local fonts…"));
                this.font_scan_revealer.set_reveal_child(true);

                enum ScanEvent {
                    Progress(usize, usize),
                    Done(usize, usize),
                }

                let catalog = this.catalog.clone();
                let this_ui = this.clone();
                let (tx, rx) = std::sync::mpsc::channel::<ScanEvent>();

                thread::spawn(move || {
                    let mut last_sent = 0usize;
                    let fresh = FontCatalog::scan_with_progress(|done, total| {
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

                glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
                    let mut finished = None;
                    while let Ok(ev) = rx.try_recv() {
                        match ev {
                            ScanEvent::Progress(done, total) => {
                                let frac = if total > 0 {
                                    (done as f64 / total as f64).clamp(0.0, 1.0)
                                } else {
                                    1.0
                                };
                                this_ui.font_scan_bar.set_fraction(frac);
                                this_ui.font_scan_label.set_text(&tr_f(
                                    "Scanning local fonts… {done} / {total}",
                                    &[
                                        ("done", done.to_string()),
                                        ("total", total.to_string()),
                                    ],
                                ));
                            }
                            ScanEvent::Done(families, faces) => {
                                finished = Some((families, faces));
                            }
                        }
                    }

                    if let Some((families, faces)) = finished {
                        this_ui.font_scan_bar.set_fraction(1.0);
                        this_ui.font_scan_label.set_text(&tr_f(
                            "Loaded {families} font families ({faces} faces)",
                            &[
                                ("families", families.to_string()),
                                ("faces", faces.to_string()),
                            ],
                        ));
                        this_ui.show_toast(&tr_f(
                            "Loaded {families} font families ({faces} faces)",
                            &[
                                ("families", families.to_string()),
                                ("faces", faces.to_string()),
                            ],
                        ));

                        let rev = this_ui.font_scan_revealer.clone();
                        let flag = this_ui.is_scanning_fonts.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(750),
                            move || {
                                rev.set_reveal_child(false);
                                flag.set(false);
                            },
                        );
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                });
            });
            win.add_action(&act);
        }

        // Local fonts status dialog
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("show-fonts-info", None);
            act.connect_activate(move |_, _| {
                let (families, faces, files, dirs_text) = {
                    let g = this.catalog.read().unwrap();
                    let dirs_str = g
                        .scanned_dirs
                        .iter()
                        .map(|d| format!("• {}", d.display()))
                        .collect::<Vec<_>>()
                        .join("\n");
                    (g.family_count(), g.total_faces, g.files.len(), dirs_str)
                };
                let server_line = if this.font_status.primary_bound {
                    tr_f(
                        "Active on http://127.0.0.1:{port}",
                        &[("port", PRIMARY_PORT.to_string())],
                    )
                } else {
                    tr_f(
                        "Port {port} is in use by another process",
                        &[("port", PRIMARY_PORT.to_string())],
                    )
                };

                let body = tr_f(
                    "Font server: {server}\nFound: {families} families ({faces} faces in {files} files)\n\nScanned directories:\n{dirs}\n\nAfter installing new fonts, choose “Reload Local Fonts” (Ctrl+Shift+F) and reload the Figma tab.",
                    &[
                        ("server", server_line),
                        ("families", families.to_string()),
                        ("faces", faces.to_string()),
                        ("files", files.to_string()),
                        ("dirs", dirs_text),
                    ],
                );

                let dialog = adw::AlertDialog::builder()
                    .heading(&tr("Local Fonts for Figma"))
                    .body(&body)
                    .build();
                dialog.add_response("reload", &tr("Reload"));
                dialog.add_response("close", &tr("Close"));
                dialog.set_default_response(Some("close"));
                dialog.set_close_response("close");

                let win_ref = this.window.clone();
                dialog.connect_response(None, move |_, resp| {
                    if resp == "reload" {
                        let _ = gtk4::prelude::WidgetExt::activate_action(
                            &win_ref,
                            "win.reload-fonts",
                            None,
                        );
                    }
                });
                dialog.present(Some(&this.window));
            });
            win.add_action(&act);
        }

        // About dialog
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
                about.present(Some(&this.window));
            });
            win.add_action(&act);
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
        let n = self.tab_view.n_pages();
        for i in 0..n {
            let page = self.tab_view.nth_page(i);
            if let Ok(wv) = page.child().downcast::<WebView>() {
                if let Some(uri) = wv.uri() {
                    tabs.push(uri.to_string());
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
