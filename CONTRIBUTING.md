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
(see [How local fonts work](README.md#how-local-fonts-work)).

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
