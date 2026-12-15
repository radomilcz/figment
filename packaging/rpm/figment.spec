Name:           figment
Version:        0.4.1
Release:        1%{?dist}
Summary:        Unofficial native GNOME client for Figma with tabs and local fonts

# The release profile strips the binary, so there is nothing for debuginfo to extract.
%global debug_package %{nil}

License:        GPL-3.0-or-later
URL:            https://github.com/radomilcz/figment
Source0:        %{url}/archive/v%{version}/%{name}-%{version}.tar.gz
# Rust crates vendored by packaging/rpm/make-srpm.sh (cargo vendor --locked)
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo
BuildRequires:  rust >= 1.85
BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4) >= 4.16
BuildRequires:  pkgconfig(libadwaita-1) >= 1.8
BuildRequires:  pkgconfig(webkitgtk-6.0)
BuildRequires:  gettext
BuildRequires:  desktop-file-utils

Requires:       gtk4
Requires:       libadwaita
Requires:       webkitgtk6.0
Requires:       hicolor-icon-theme

%description
Figment is a lightweight, native GNOME (GTK4 + libadwaita + WebKitGTK) wrapper
for Figma written in Rust. It provides integrated tabs, a built-in local font
server with automatic folder watching, searchable local font browser, session
persistence, and figma:// URI handling.

Figment is not affiliated with or endorsed by Figma, Inc.

%prep
%autosetup -n %{name}-%{version}
tar --no-same-owner -xJf %{SOURCE1}
mkdir -p .cargo
cat > .cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
EOF

%build
cargo build --release --locked --offline

%install
install -Dm755 target/release/figment %{buildroot}%{_bindir}/figment
install -Dm644 data/io.github.radomilcz.Figment.svg \
  %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/io.github.radomilcz.Figment.svg
install -Dm644 data/io.github.radomilcz.Figment-symbolic.svg \
  %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/io.github.radomilcz.Figment-symbolic.svg
install -Dm644 data/io.github.radomilcz.Figment.desktop \
  %{buildroot}%{_datadir}/applications/io.github.radomilcz.Figment.desktop
install -Dm644 data/io.github.radomilcz.Figment.metainfo.xml \
  %{buildroot}%{_datadir}/metainfo/io.github.radomilcz.Figment.metainfo.xml

for po in po/*.po; do
  lang=$(basename "$po" .po)
  install -d "%{buildroot}%{_datadir}/locale/$lang/LC_MESSAGES"
  msgfmt --check -o "%{buildroot}%{_datadir}/locale/$lang/LC_MESSAGES/figment.mo" "$po"
done

%find_lang %{name}

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.radomilcz.Figment.desktop

%files -f %{name}.lang
%license LICENSE
%doc README.md
%{_bindir}/figment
%{_datadir}/applications/io.github.radomilcz.Figment.desktop
%{_datadir}/metainfo/io.github.radomilcz.Figment.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/io.github.radomilcz.Figment.svg
%{_datadir}/icons/hicolor/symbolic/apps/io.github.radomilcz.Figment-symbolic.svg

%changelog
* Tue Dec 15 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.4.1-1
- New app icon: a rounder toucan with a black head, a blue eye and a striped beak
- Canvas cursors (resize, rotate, modifier keys) update right away
  instead of lagging until the mouse moves

* Tue Dec 15 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.4.0-1
- Fix exports never being saved
- Optionally ask where to save each export (on by default)
- New FigJam board and Slides deck from the main menu
- Offer to open a copied Figma link; Open Copied Link menu item
- Shorter main menu with a compact zoom row
- Czech: use "karta" for tabs, as GNOME does

* Tue Dec 15 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.3.3-1
- New Design File button and Ctrl+N shortcut

* Tue Dec 15 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.3.2-1
- Screenshots and unofficial-client notice in AppStream metadata

* Tue Dec 15 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.3.1-1
- Offer a tab reload when local fonts change; report font changes to Figma
- Build with vendored Rust crates for Fedora Copr

* Tue Dec 15 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.3.0-1
- Release 0.3.0: working local fonts in WebKitGTK, variable fonts, Preferences dialog,
  Toucan icon and splash screen, 8 new translations

* Mon Dec 14 2026 Radomil Martinec <107274849+radomilcz@users.noreply.github.com> - 0.2.0-1
- Release 0.2.0 with original GNOME HIG icon, automatic font watching, tab pinning, and shortcuts dialog
