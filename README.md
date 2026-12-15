# Figment

A native **GNOME** (`GTK4` + `libadwaita` + `WebKitGTK 6.0`) desktop client for **Figma**, written in **Rust**.
No Electron — a ~1.5 MB native binary with integrated GNOME tabs, built-in local font server with live folder watching, searchable font browser, desktop notifications, and `figma://` deep links.

## Features

- **Native GNOME HIG UI (`GTK4` + `libadwaita`)** — single standard-height header bar with integrated tabs (`AdwTabBar`), tab pinning, right-click tab menu, and `AdwTabOverview` grid.
- **Built-in Local Fonts + Auto-Watch** — scans system, Flatpak host (`/run/host/fonts`), and custom user-added font folders via `ttf-parser` (including variable fonts and their named instances), watches them live with `inotify`, and hands them to Figma through a native WebKitGTK message bridge (see [How local fonts work](#how-local-fonts-work)). Only indexed font files are ever served.
- **Searchable Font Browser** — open *Local Fonts…* (`Ctrl+,`) to browse/search all indexed font families and add custom watched directories.
- **Linux Shortcuts (`Ctrl+C/V/Z`)** — identifies as Chrome on Linux, so Figma uses its local font agent and standard `Ctrl` shortcuts.
- **Persistent Session & Pinned Tabs** — restores cookies, open & pinned tabs, and window geometry from `~/.local/share/figment/`.
- **OAuth Popups, Notifications & Exports** — Google/SSO sign-in in transient popup windows, native GNOME desktop notifications for Figma mentions/comments, and PNG/SVG/PDF/FIG exports into your Downloads folder with an *Open Folder* toast.
- **`figma://` URI Handler** — opens `figma://` links directly as a new tab in the running instance.
- **Multilingual (GNU gettext)** — ships with 10 languages: English (`en`), Czech (`cs`), Slovak (`sk`), German (`de`), French (`fr`), Spanish (`es`), Italian (`it`), Polish (`pl`), Brazilian Portuguese (`pt_BR`), and Ukrainian (`uk`); see [po/README.md](po/README.md) to add more.

## Keyboard Shortcuts

Press `Ctrl+?` anytime inside Figment for the native GNOME Shortcuts dialog:

| Shortcut | Action |
| --- | --- |
| `Ctrl+T` / `Ctrl+W` | New Tab / Close Tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous Tab |
| `Ctrl+1` – `Ctrl+9` | Switch to Tab 1–9 |
| `Ctrl+Shift+O` | Tab Overview |
| `Ctrl+L` | Copy active Figma link |
| `Ctrl+R` / `F5` | Reload Tab |
| `Alt+←` / `Alt+→` / `Alt+Home` | Back / Forward / Figma Home |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom In / Out / Reset |
| `F11` | Toggle Fullscreen |
| `Ctrl+,` / `Ctrl+Shift+F` | Local Fonts dialog / Reload Local Fonts |
| `Ctrl+?` | Keyboard Shortcuts |
| `Ctrl+Shift+I` | Web Inspector (hidden from menu) |

## Install the Flatpak bundle

Download `figment-<version>.flatpak` from the [latest release](https://github.com/radomilcz/figment/releases/latest) and run:

```bash
flatpak install --user figment-0.3.1.flatpak
```

The GNOME runtime is installed from Flathub automatically. Fonts from `/usr/share/fonts` and `~/.local/share/fonts` are available out of the box; add other font folders in *Preferences → Local Fonts*. The bundle does not update itself — install a newer bundle to upgrade.

## Build & Install (Fedora)

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config gtk4-devel libadwaita-devel webkitgtk6.0-devel gettext
./install.sh
```

`./install.sh` builds the release binary, compiles all `po/*.po` translations, installs the binary to `~/.local/bin/figment`, installs the scalable + symbolic SVG icons, AppStream metainfo, and `.desktop` launcher, and registers the `x-scheme-handler/figma` MIME handler.

## How local fonts work

Figma's web app looks for a local *font agent* at `http://127.0.0.1:44950/figma/…` — but only in Chromium-based browsers and Firefox, so Figment identifies as Chrome on Linux.

WebKitGTK blocks plain-HTTP requests to `127.0.0.1` from the HTTPS Figma page (mixed content), so Figment injects a small user script into `figma.com` frames that intercepts those `XMLHttpRequest`/`fetch` calls and answers them in-process through a WebKitGTK script message handler (`src/window.rs` → `FONT_BRIDGE_JS`, `src/font_server.rs` → `handle_bridge_request`). No network socket is involved on that path.

Figment additionally listens on `127.0.0.1:44950` (and legacy `18412`) with strict path allowlisting and CORS, so other browsers on the same machine can use the fonts too.

This depends on internal behaviour of Figma's frontend, which may change without notice. If local fonts stop appearing, see [Troubleshooting](#troubleshooting).

## Troubleshooting

Run Figment from a terminal with web console output enabled:

```bash
pkill -x figment; FIGMENT_DEBUG=1 figment
```

Then open a design file. A healthy session logs lines like:

```
Figment font bridge: /figma/font-files -> served 293 files
CONSOLE LOG [Local fonts] using agent
Figment font bridge: /figma/font-file -> /home/you/.local/share/fonts/SomeFont.ttf (185356 bytes)
```

If there is no `font-files` line, Figma never reached the bridge — please open an issue and attach the log.

## Development

```bash
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
./install.sh          # release build + install to ~/.local, then restart Figment
```

CI (`.github/workflows/ci.yml`) runs the same checks plus translation, desktop-entry, and AppStream validation on every push and pull request.

## Packaging

- **Fedora COPR / RPM:** [packaging/rpm/figment.spec](packaging/rpm/figment.spec)
- **Flatpak / Flathub:** [packaging/flatpak/io.github.radomilcz.Figment.yml](packaging/flatpak/io.github.radomilcz.Figment.yml) + [data/io.github.radomilcz.Figment.metainfo.xml](data/io.github.radomilcz.Figment.metainfo.xml)

## Contributing Translations

Want Figment in your language? See [po/README.md](po/README.md) — translate `po/figment.pot` into `po/<lang>.po`, add `<lang>` to `po/LINGUAS`, and open a Pull Request!

## License

GNU General Public License v3.0 or later — see [LICENSE](LICENSE).
