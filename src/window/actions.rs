//! Window actions (`win.*`), keyboard shortcuts, the shortcuts dialog and the About dialog.

use super::*;

impl FigmentWindow {
    pub(super) fn setup_actions(&self) {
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

        // Desktop notification clicked: switch to the tab it came from (app-level,
        // because GNOME notifications can only trigger `app.*` actions)
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("show-web-notification", None);
            act.connect_activate(move |_, _| this.show_last_web_notification());
            self.app.add_action(&act);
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

        // New Figma design file in a new tab
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("new-design", None);
            act.connect_activate(move |_, _| {
                this.open_tab(NEW_DESIGN_URL, true);
            });
            win.add_action(&act);
        }

        // New FigJam board / Slides deck in a new tab
        for (name, url) in [
            ("new-figjam", NEW_FIGJAM_URL),
            ("new-slides", NEW_SLIDES_URL),
        ] {
            let this = self.clone();
            let act = gio::SimpleAction::new(name, None);
            act.connect_activate(move |_, _| {
                this.open_tab(url, true);
            });
            win.add_action(&act);
        }

        // Open a Figma link from the clipboard
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("open-copied-link", None);
            act.connect_activate(move |_, _| this.open_copied_link());
            win.add_action(&act);
        }

        // Open a given Figma link (used by the clipboard toast)
        {
            let this = self.clone();
            let act = gio::SimpleAction::new("open-link", Some(glib::VariantTy::STRING));
            act.connect_activate(move |_, param| {
                if let Some(url) = param.and_then(|p| p.get::<String>())
                    && is_figma_url(&url)
                {
                    this.open_tab(&url, true);
                }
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
                if n > 1
                    && let Some(cur) = tv.selected_page()
                {
                    let pos = tv.page_position(&cur);
                    let next = (pos + 1) % n;
                    tv.set_selected_page(&tv.nth_page(next));
                }
            });
            win.add_action(&act);
        }
        {
            let tv = self.tab_view.clone();
            let act = gio::SimpleAction::new("prev-tab", None);
            act.connect_activate(move |_, _| {
                let n = tv.n_pages();
                if n > 1
                    && let Some(cur) = tv.selected_page()
                {
                    let pos = tv.page_position(&cur);
                    let prev = (pos - 1 + n) % n;
                    tv.set_selected_page(&tv.nth_page(prev));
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
                if let Some(wv) = this.active_webview()
                    && let Some(insp) = wv.inspector()
                {
                    insp.show();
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
                if let Some(page) = this.context_or_selected_page()
                    && let Ok(wv) = page.child().downcast::<WebView>()
                    && let Some(uri) = wv.uri()
                {
                    this.copy_text_to_clipboard(uri.as_str());
                    this.show_toast(&tr("Link copied to clipboard"));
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
                    .comments(tr("Native GNOME (GTK4 + libadwaita + WebKitGTK) wrapper for Figma with tabs and built-in local font support."))
                    .license_type(gtk4::License::Gpl30)
                    .build();

                // Replace the static 128px app icon with our live eye-tracking Toucan canvas
                if let Some(root) = about.child()
                    && let Some(img) = find_icon_image(&root, "io.github.radomilcz.Figment")
                        && let Some(parent_box) =
                            img.parent().and_then(|p| p.downcast::<gtk4::Box>().ok())
                        {
                            let toucan = create_about_toucan(128, &root);
                            img.set_visible(false);
                            parent_box.prepend(&toucan);
                        }

                about.present(Some(&this.window));
            });
            win.add_action(&act);
        }
    }

    pub(super) fn show_shortcuts_dialog(&self) {
        let dialog = adw::ShortcutsDialog::new();

        let sec_tabs = adw::ShortcutsSection::new(Some(&tr("Tabs")));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("New Design File"),
            "win.new-design",
        ));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("New Tab"),
            "win.new-tab",
        ));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("Close Tab"),
            "win.close-tab",
        ));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("Next Tab"),
            "win.next-tab",
        ));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("Previous Tab"),
            "win.prev-tab",
        ));
        sec_tabs.add(adw::ShortcutsItem::new(
            &tr("Switch to Tab 1–9"),
            "<Primary>1...9",
        ));
        sec_tabs.add(adw::ShortcutsItem::from_action(
            &tr("Tab Overview"),
            "win.tab-overview",
        ));
        dialog.add(sec_tabs);

        let sec_nav = adw::ShortcutsSection::new(Some(&tr("Navigation")));
        sec_nav.add(adw::ShortcutsItem::from_action(&tr("Back"), "win.go-back"));
        sec_nav.add(adw::ShortcutsItem::from_action(
            &tr("Forward"),
            "win.go-forward",
        ));
        sec_nav.add(adw::ShortcutsItem::from_action(
            &tr("Reload Tab"),
            "win.reload-tab",
        ));
        sec_nav.add(adw::ShortcutsItem::from_action(
            &tr("Figma Home"),
            "win.go-home",
        ));
        sec_nav.add(adw::ShortcutsItem::from_action(
            &tr("Copy Link"),
            "win.copy-url",
        ));
        dialog.add(sec_nav);

        let sec_view = adw::ShortcutsSection::new(Some(&tr("View & Fonts")));
        sec_view.add(adw::ShortcutsItem::from_action(
            &tr("Zoom In"),
            "win.zoom-in",
        ));
        sec_view.add(adw::ShortcutsItem::from_action(
            &tr("Zoom Out"),
            "win.zoom-out",
        ));
        sec_view.add(adw::ShortcutsItem::from_action(
            &tr("Reset Zoom"),
            "win.zoom-reset",
        ));
        sec_view.add(adw::ShortcutsItem::from_action(
            &tr("Fullscreen"),
            "win.toggle-fullscreen",
        ));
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
}

fn find_icon_image(widget: &gtk4::Widget, target_icon: &str) -> Option<gtk4::Image> {
    if let Ok(img) = widget.clone().downcast::<gtk4::Image>()
        && img.icon_name().as_deref() == Some(target_icon)
    {
        return Some(img);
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
