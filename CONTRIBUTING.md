# Contributing to Figment

Thanks for helping! Bug reports, fixes, and translations are all welcome.

## Building

On Fedora:

```bash
sudo dnf install rust cargo clippy rustfmt gcc pkgconf-pkg-config \
  gtk4-devel libadwaita-devel webkitgtk6.0-devel gettext
./install.sh   # release build + install to ~/.local
```

## Before opening a pull request

Run the same checks as CI:

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

If you touched the local-font code, also open a Figma design file with
`FIGMENT_DEBUG=1 figment` and check that the `Figment font bridge:` lines appear
(see [How local fonts work](#how-local-fonts-work)).

## How local fonts work

Figma's web app looks for a local *font agent* at `http://127.0.0.1:44950/figma/…`,
but only in Chromium-based browsers and Firefox, so Figment identifies as Chrome on Linux.

WebKitGTK blocks plain-HTTP requests to `127.0.0.1` from the HTTPS Figma page (mixed content),
so Figment injects `src/window/font_bridge.js` into `figma.com` frames. The script intercepts
those `XMLHttpRequest`/`fetch` calls and answers them in-process through a WebKitGTK script
message handler (`src/font_server.rs` → `handle_bridge_request`). No socket is involved.

Figment also listens on `127.0.0.1:44950` (and legacy `18412`) with a strict path allowlist
and CORS, so other browsers on the same machine can use the fonts too.

Figma loads the font list when a file opens. When fonts change, Figment shows a toast
offering to reload the tab.

This depends on internal behaviour of Figma's frontend, which may change without notice.
A healthy `FIGMENT_DEBUG=1` session logs lines like:

```
Figment font bridge: /figma/font-files -> served 293 files
CONSOLE LOG [Local fonts] using agent
Figment font bridge: /figma/font-file -> /home/you/.local/share/fonts/SomeFont.ttf (185356 bytes)
```

## Code layout

| Path | What lives there |
| --- | --- |
| `src/main.rs` | App startup, single instance, `figma://` handling |
| `src/window/mod.rs` | Main window, tabs, WebView setup, session saving |
| `src/window/actions.rs` | `win.*` actions, keyboard shortcuts, About dialog |
| `src/window/preferences.rs` | Preferences dialog and font browser |
| `src/window/font_bridge.rs`, `font_bridge.js` | Script injected into Figma that forwards font-agent requests to Rust |
| `src/font_server.rs` | Figma font-agent protocol, shared by the bridge and the HTTP listeners |
| `src/fonts.rs` | Font scanning and metadata (`ttf-parser`, variable fonts) |
| `src/watcher.rs` | Live font folder watching |
| `src/session.rs` | Persisted tabs, window size, and settings |
| `src/splash.rs` | Splash screen and the About dialog toucan |
| `po/` | Translations — see [po/README.md](po/README.md) |

## Commit messages

Short imperative subject line (`Fix …`, `Add …`), then a body explaining *why* when it is not obvious.
