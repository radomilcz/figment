# Figment

![Figment editing its own toucan icon in Figma](data/screenshots/01-toucan.png)

I wanted a dignified way to use Figma on Linux: a native GNOME app that works with the fonts installed on my system. That is Figment.

- Native GTK4 and libadwaita window with tabs, pinned tabs, and tab overview
- Your local fonts in Figma, including variable fonts and your own font folders, picked up as you add them
- Remembers your tabs, sign-in, and window size
- Desktop notifications, exports to Downloads, and `figma://` links
- 10 languages

Press `Ctrl+?` in Figment to see all keyboard shortcuts.

## Install

**Flatpak:** download `figment-<version>.flatpak` from the [latest release](https://github.com/radomilcz/figment/releases/latest), then:

```bash
flatpak install --user figment-<version>.flatpak
```

**From source (Fedora):**

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config gtk4-devel libadwaita-devel webkitgtk6.0-devel gettext
./install.sh
```

## Fonts not showing up?

Reload the tab (`Ctrl+R`). If that does not help, run `FIGMENT_DEBUG=1 figment` from a terminal, open a design file, and attach the output to an [issue](https://github.com/radomilcz/figment/issues).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for building, checks, and how local fonts work. To translate Figment, see [po/README.md](po/README.md).

## Authorship

The idea, the whole design, the Toucan icon, and the animations are by Radomil Martinec.
The code was written with AI assistance (Claude), reviewed and directed by the author.

Figment is an unofficial client and is not affiliated with or endorsed by Figma, Inc.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
