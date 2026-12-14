#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

echo "==> Building Figment (release)..."
cargo build --release

echo "==> Compiling translations..."
for po in po/*.po; do
  [ -e "$po" ] || continue
  lang=$(basename "$po" .po)
  mkdir -p "$HOME/.local/share/locale/$lang/LC_MESSAGES"
  msgfmt --check -o "$HOME/.local/share/locale/$lang/LC_MESSAGES/figment.mo" "$po"
  echo "    installed locale: $lang"
done

echo "==> Installing binary, icons, metainfo, and desktop entry..."
install -Dm755 target/release/figment "$HOME/.local/bin/figment"
install -Dm644 data/io.github.radomilcz.Figment.svg \
  "$HOME/.local/share/icons/hicolor/scalable/apps/io.github.radomilcz.Figment.svg"
install -Dm644 data/io.github.radomilcz.Figment-symbolic.svg \
  "$HOME/.local/share/icons/hicolor/symbolic/apps/io.github.radomilcz.Figment-symbolic.svg"
install -Dm644 data/io.github.radomilcz.Figment.metainfo.xml \
  "$HOME/.local/share/metainfo/io.github.radomilcz.Figment.metainfo.xml"

mkdir -p "$HOME/.local/share/applications"
sed "s|^Exec=.*|Exec=$HOME/.local/bin/figment %U|" \
  data/io.github.radomilcz.Figment.desktop \
  > "$HOME/.local/share/applications/io.github.radomilcz.Figment.desktop"

gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
xdg-mime default io.github.radomilcz.Figment.desktop x-scheme-handler/figma 2>/dev/null || true

echo "==> Done! Launch Figment from your application launcher or run 'figment'."
