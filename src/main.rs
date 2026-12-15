mod font_server;
mod fonts;
mod i18n;
mod session;
mod splash;
mod watcher;
mod window;

use crate::font_server::{FontServerStatus, start_font_servers};
use crate::fonts::{FontCatalog, SharedFontCatalog};
use crate::session::{AppConfig, normalize_figma_url};
use crate::window::FigmentWindow;
use gtk4::{gio, glib, prelude::*};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, RwLock};

pub const APP_ID: &str = "io.github.radomilcz.Figment";

fn main() -> glib::ExitCode {
    let app_config = AppConfig::load();
    i18n::init(&app_config.language);

    // Scan local fonts (including user-added custom directories) upfront
    let catalog: SharedFontCatalog =
        Arc::new(RwLock::new(FontCatalog::scan(&app_config.custom_font_dirs)));
    {
        let g = catalog.read().unwrap();
        eprintln!(
            "Figment: found {} font families ({} faces in {} files)",
            g.family_count(),
            g.total_faces,
            g.files.len()
        );
    }
    let font_status: FontServerStatus = start_font_servers(catalog.clone());

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    // Register global keyboard shortcuts
    app.set_accels_for_action("win.new-design", &["<Primary>n"]);
    app.set_accels_for_action("win.new-tab", &["<Primary>t"]);
    app.set_accels_for_action("win.close-tab", &["<Primary>w"]);
    app.set_accels_for_action("win.next-tab", &["<Primary>Tab", "<Primary>Page_Down"]);
    app.set_accels_for_action("win.prev-tab", &["<Primary><Shift>Tab", "<Primary>Page_Up"]);
    app.set_accels_for_action("win.reload-tab", &["<Primary>r", "F5"]);
    app.set_accels_for_action("win.tab-overview", &["<Primary><Shift>o"]);
    app.set_accels_for_action("win.copy-url", &["<Primary>l"]);
    app.set_accels_for_action("win.toggle-fullscreen", &["F11"]);
    app.set_accels_for_action("win.reload-fonts", &["<Primary><Shift>f"]);
    app.set_accels_for_action("win.show-preferences", &["<Primary>comma"]);
    app.set_accels_for_action("win.show-shortcuts", &["<Primary>question"]);
    app.set_accels_for_action("win.toggle-inspector", &["<Primary><Shift>i"]);
    app.set_accels_for_action("win.go-home", &["<Alt>Home"]);
    app.set_accels_for_action("win.go-back", &["<Alt>Left"]);
    app.set_accels_for_action("win.go-forward", &["<Alt>Right"]);
    app.set_accels_for_action("win.zoom-in", &["<Primary>plus", "<Primary>equal"]);
    app.set_accels_for_action("win.zoom-out", &["<Primary>minus"]);
    app.set_accels_for_action("win.zoom-reset", &["<Primary>0"]);

    for idx in 1..=9 {
        app.set_accels_for_action(
            &format!("win.select-tab-{idx}"),
            &[&format!("<Primary>{idx}")],
        );
    }

    let main_win: Rc<RefCell<Option<FigmentWindow>>> = Rc::new(RefCell::new(None));

    // Normal launch (no URI args)
    {
        let main_win = main_win.clone();
        let catalog = catalog.clone();
        let font_status = font_status.clone();
        app.connect_activate(move |app| {
            let mut slot = main_win.borrow_mut();
            if let Some(existing) = slot.as_ref() {
                existing.window.present();
                return;
            }
            let fw = FigmentWindow::new(app, catalog.clone(), font_status.clone(), vec![]);
            fw.window.present();
            *slot = Some(fw);
        });
    }

    // Launch or hand-off with figma:// or https://www.figma.com/... URLs
    {
        let main_win = main_win.clone();
        let catalog = catalog.clone();
        let font_status = font_status.clone();
        app.connect_open(move |app, files, _hint| {
            let urls: Vec<String> = files
                .iter()
                .filter_map(|f| normalize_figma_url(&f.uri()))
                .collect();

            let mut slot = main_win.borrow_mut();
            if let Some(existing) = slot.as_ref() {
                for u in urls {
                    existing.open_tab(&u, true);
                }
                existing.window.present();
                return;
            }
            let fw = FigmentWindow::new(app, catalog.clone(), font_status.clone(), urls);
            fw.window.present();
            *slot = Some(fw);
        });
    }

    app.run()
}
