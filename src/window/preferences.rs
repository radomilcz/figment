//! Preferences dialog and the searchable local font browser.

use super::*;

/// Late-bound callback slot, filled after the closure that needs to call itself is built.
type SharedCallback = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

impl FigmentWindow {
    pub(super) fn show_preferences_dialog(&self) {
        let dialog = adw::PreferencesDialog::builder()
            .title(tr("Preferences"))
            .build();

        // =========================================================================
        // Page 1: General (Appearance & Language, Behavior, Storage)
        // =========================================================================
        let general_page = adw::PreferencesPage::builder()
            .name("general")
            .title(tr("General"))
            .icon_name("preferences-system-symbolic")
            .build();

        // --- Group 1: Appearance & Language ---
        let appearance_group = adw::PreferencesGroup::builder()
            .title(tr("Appearance & Language"))
            .build();

        // Language selector (Follow System + native language names)
        let lang_items: Vec<String> = std::iter::once(tr("Follow System"))
            .chain(
                AVAILABLE_LANGUAGES
                    .iter()
                    .map(|(_, native)| (*native).to_string()),
            )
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
            .title(tr("Language"))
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
                        .button_label(tr("Restart"))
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
            .title(tr("Appearance"))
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
            .title(tr("Startup Animation"))
            .subtitle(tr("Show the animated logo while Figment starts"))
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
            .title(tr("Behavior"))
            .build();

        let restore_tabs_row = adw::SwitchRow::builder()
            .title(tr("Restore Open Tabs"))
            .subtitle(tr("Reopen your previous tabs when launching Figment"))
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
            .title(tr("Desktop Notifications"))
            .subtitle(tr(
                "Show Figma mentions and comments as GNOME notifications",
            ))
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

        let ask_location_row = adw::SwitchRow::builder()
            .title(tr("Ask Where to Save Exports"))
            .subtitle(tr("Choose the folder and file name for every export"))
            .active(self.app_config.borrow().ask_download_location)
            .build();
        {
            let cfg_ref = self.app_config.clone();
            ask_location_row.connect_active_notify(move |row| {
                let mut cfg = cfg_ref.borrow_mut();
                cfg.ask_download_location = row.is_active();
                cfg.save();
            });
        }
        behavior_group.add(&ask_location_row);

        // Exports folder picker + reset button
        let exports_row = adw::ActionRow::builder()
            .title(tr("Exports Folder"))
            .subtitle_lines(1)
            .build();
        let reset_exports_btn = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text(tr("Reset to Default"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat"])
            .build();
        let choose_exports_btn = gtk4::Button::builder()
            .icon_name("folder-open-symbolic")
            .tooltip_text(tr("Choose Folder…"))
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
                    .title(tr("Choose Exports Folder"))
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
                    if let Ok(file) = res
                        && let Some(path) = file.path()
                    {
                        {
                            let mut cfg = cfg_cb.borrow_mut();
                            cfg.download_dir = Some(path);
                            cfg.save();
                        }
                        refresh_cb();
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
            .title(tr("Storage"))
            .build();

        let cache_row = adw::ActionRow::builder()
            .title(tr("Cache"))
            .subtitle(tr(
                "Clears temporary files without signing you out of Figma",
            ))
            .build();
        let clear_cache_btn = gtk4::Button::builder()
            .label(tr("Clear"))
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
            .title(tr("Fonts"))
            .icon_name("font-x-generic-symbolic")
            .build();

        // === Group 1: Overview & Searchable Font Browser ===
        let overview_group = adw::PreferencesGroup::new();

        // Port conflict notice shown ONLY when something is wrong (GNOME HIG: quiet when healthy)
        if !self.font_status.primary_bound {
            let warn_row = adw::ActionRow::builder()
                .title(tr("Another Font Service Is Active"))
                .subtitle(tr_f(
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
            .title(tr("Available Local Fonts"))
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
            .tooltip_text(tr("Reload Local Fonts"))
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
            .title(tr("Custom Folders"))
            .description(tr("Additional directories scanned for local fonts. Reload the Figma tab after making changes."))
            .build();

        // Official libadwaita 1.6+ ButtonRow at the bottom of the boxed list
        let add_folder_row = adw::ButtonRow::builder()
            .title(tr("Add Folder…"))
            .start_icon_name("list-add-symbolic")
            .build();

        page.add(&custom_group);

        // === Group 3: Collapsible System Folders & Technical Details (quiet by default) ===
        let details_group = adw::PreferencesGroup::new();

        let default_dirs = { self.catalog.read().unwrap().default_dirs.clone() };
        let existing_default_count = default_dirs.iter().filter(|d| d.exists()).count();
        let system_expander = adw::ExpanderRow::builder()
            .title(tr("System Font Folders"))
            .subtitle(tr_f(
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
                .title(dir.display().to_string())
                .subtitle_lines(1)
                .build();
            if !exists {
                row.add_css_class("dim-label");
                row.set_subtitle(&tr("Not present on this system"));
            } else {
                let open_btn = gtk4::Button::builder()
                    .icon_name("folder-open-symbolic")
                    .tooltip_text(tr("Open Folder"))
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
            .title(tr("Technical Details"))
            .build();
        tech_expander.add_prefix(&gtk4::Image::from_icon_name("preferences-system-symbolic"));

        let endpoint_row = adw::ActionRow::builder()
            .title(tr("Local Endpoint"))
            .subtitle(format!("http://127.0.0.1:{PRIMARY_PORT}"))
            .css_classes(["property"])
            .build();
        tech_expander.add_row(&endpoint_row);

        let files_count_row = adw::ActionRow::builder()
            .title(tr("Indexed Font Files"))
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
                            &[("done", done.to_string()), ("total", total.to_string())],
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
        let rebuild_custom_rows: SharedCallback = Rc::new(RefCell::new(None));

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
                        tr_f("{path} (not found)", &[("path", dir.display().to_string())])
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
                            .tooltip_text(tr("Open Folder"))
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
                        .tooltip_text(tr("Remove Folder"))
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
                    .title(tr("Choose Font Folder"))
                    .modal(true)
                    .build();
                let this_cb = this.clone();
                let dlg_cb = dlg.clone();
                let rebuild_cb = rebuild_add.clone();
                let rescan_cb = rescan_add.clone();
                chooser.select_folder(Some(&this.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res
                        && let Some(path) = file.path()
                    {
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
                });
            });
        }

        dialog.add(&page);
        dialog.present(Some(&self.window));
    }
}

pub(super) fn apply_color_scheme(scheme: &str) {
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
        .placeholder_text(tr("Search fonts…"))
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
            .label(styles.len().to_string())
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
        .title(tr("No Matching Fonts"))
        .description(tr("Try a different search query."))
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
        .title(tr("Available Local Fonts"))
        .child(&toolbar)
        .build()
}
