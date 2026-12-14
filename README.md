# Figment

A native **GNOME** (`GTK4` + `libadwaita` + `WebKitGTK 6.0`) desktop wrapper for **Figma**, written in **Rust**.
No Electron — a ~1.3 MB native binary featuring GNOME tabs, built-in local font support, session persistence, and `figma://` deep links.

## Features

- **Native GNOME UI (`GTK4` + `libadwaita`)** — `AdwTabBar`, `AdwTabView`, and `AdwTabOverview` (GNOME Web-style tab grid).
- **Built-in Local Font Server (no external daemon needed)** — automatically scans `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts`, and `~/.fonts` via `ttf-parser`, serving fonts to Figma on `http://127.0.0.1:44950` (and legacy fallback `18412`) with strict path allowlisting and CORS headers.
- **Linux Shortcuts (`Ctrl+C/V/Z`)** — uses a Windows WebKit User-Agent so Figma enables local font discovery while keeping standard `Ctrl` shortcuts.
- **Persistent Session & Tab Restore** — saves cookies, open tabs, and window state under `~/.local/share/figment/`.
- **OAuth Popups & Exports** — Google/SSO sign-in works in transient popup windows; PNG/SVG/PDF/FIG exports save into your Downloads directory with an `AdwToast` notification and *Open Folder* button.
- **`figma://` URI Handler** — opens `figma://` links directly as a new tab in the running Figment instance.
- **Multilingual (GNU gettext)** — ships with English & Czech (`cs`) and makes contributing new languages effortless.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+T` | New Tab |
| `Ctrl+W` | Close Tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous Tab |
| `Ctrl+Shift+O` | Tab Overview |
| `Ctrl+R` / `F5` | Reload Tab |
| `Alt+←` / `Alt+→` / `Alt+Home` | Back / Forward / Home |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom In / Out / Reset |
| `F11` | Toggle Fullscreen |
| `Ctrl+Shift+F` | Reload Local Fonts |
| `Ctrl+Shift+I` | Web Inspector |

## Build & Install (Fedora)

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config gtk4-devel libadwaita-devel webkitgtk6.0-devel gettext
./install.sh
```

`./install.sh` compiles the release binary, builds all `po/*.po` translations, installs the binary to `~/.local/bin/figment`, installs the SVG icon & `.desktop` launcher, and registers the `x-scheme-handler/figma` MIME handler.

## Contributing Translations

Want Figment in your language? See [po/README.md](po/README.md) — just translate `po/figment.pot` into `po/<lang>.po`, add `<lang>` to `po/LINGUAS`, and open a Pull Request!

## License

GNU General Public License v3.0 or later — see [LICENSE](LICENSE).
