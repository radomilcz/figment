# Figment

A native **GNOME** (`GTK4` + `libadwaita` + `WebKitGTK 6.0`) desktop client for **Figma**, written in **Rust**.
No Electron — a ~1.5 MB native binary with integrated GNOME tabs, built-in local font server with live folder watching, searchable font browser, desktop notifications, and `figma://` deep links.

## Features

- **Native GNOME HIG UI (`GTK4` + `libadwaita`)** — single standard-height header bar with integrated tabs (`AdwTabBar`), tab pinning, right-click tab menu, and `AdwTabOverview` grid.
- **Built-in Local Font Server + Auto-Watch** — scans system, Flatpak host (`/run/host/fonts`), and custom user-added font folders via `ttf-parser`, watches them live with `inotify`, and serves fonts to Figma on `http://127.0.0.1:44950` (and legacy fallback `18412`) with strict path allowlisting and CORS.
- **Searchable Font Browser** — open *Local Fonts…* (`Ctrl+,`) to browse/search all indexed font families and add custom watched directories.
- **Linux Shortcuts (`Ctrl+C/V/Z`)** — uses a Windows WebKit User-Agent so Figma enables local font discovery while keeping standard `Ctrl` shortcuts.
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

## Build & Install (Fedora)

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config gtk4-devel libadwaita-devel webkitgtk6.0-devel gettext
./install.sh
```

`./install.sh` builds the release binary, compiles all `po/*.po` translations, installs the binary to `~/.local/bin/figment`, installs the scalable + symbolic SVG icons, AppStream metainfo, and `.desktop` launcher, and registers the `x-scheme-handler/figma` MIME handler.

## Packaging

- **Fedora COPR / RPM:** [packaging/rpm/figment.spec](packaging/rpm/figment.spec)
- **Flatpak / Flathub:** [packaging/flatpak/io.github.radomilcz.Figment.yml](packaging/flatpak/io.github.radomilcz.Figment.yml) + [data/io.github.radomilcz.Figment.metainfo.xml](data/io.github.radomilcz.Figment.metainfo.xml)

## Contributing Translations

Want Figment in your language? See [po/README.md](po/README.md) — translate `po/figment.pot` into `po/<lang>.po`, add `<lang>` to `po/LINGUAS`, and open a Pull Request!

## License

GNU General Public License v3.0 or later — see [LICENSE](LICENSE).
