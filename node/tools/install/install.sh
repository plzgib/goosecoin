#!/bin/sh
# Goose3 wallet: install the program and desktop menu/taskbar entry (no root,
# nothing outside your home folder). Its desktop/icon names differ from the
# legacy goosecoin-2 wallet (goosecoin-wallet.desktop, ~/.local/bin/goosecoin),
# so installing or removing this one never touches that one.
#   ./install.sh              copy goosecoin-wallet to ~/.local/bin and add a menu/taskbar entry
#   ./install.sh --uninstall  remove the program and menu entry (your wallet's data stays)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin="$HOME/.local/bin/goosecoin-wallet"
icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
icon="$icon_dir/256x256/apps/goosecoin3-wallet.png"
desk="${XDG_DATA_HOME:-$HOME/.local/share}/applications/goosecoin3-wallet.desktop"

# Reject control characters (newline, CR, tab) that cannot be represented safely in desktop entries.
check_desktop_path() {
  nl='
'
  cr=$(printf '\r')
  tab=$(printf '\t')
  case "$1" in
    *"$nl"*|*"$cr"*|*"$tab"*)
      echo "Refusing desktop entry path with control characters" >&2
      exit 1
      ;;
  esac
}

# Freedesktop desktop-entry value escaping for string keys (Icon=) and quoted Exec= args.
escape_desktop_value() {
  check_desktop_path "$1"
  printf '%s' "$1" | sed 's/\\/\\\\/g'
}

escape_desktop_exec_arg() {
  check_desktop_path "$1"
  printf '%s' "$1" | sed 's/\\/\\\\\\\\/g; s/"/\\\\"/g; s/\$/\\\\$/g; s/`/\\\\`/g; s/%/%%/g'
}

refresh_desktop_caches() {
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "$(dirname "$desk")" || true
  fi
  if [ -f "$icon_dir/index.theme" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -f -t "$icon_dir" || true
  fi
}

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$bin" "$icon" "$desk"
  refresh_desktop_caches
  echo "Removed the Goose3 wallet program and menu entry. Your wallet's data folder was not touched."
  exit 0
fi

check_desktop_path "$bin"
check_desktop_path "$icon"
mkdir -p "$(dirname "$bin")" "$(dirname "$icon")" "$(dirname "$desk")"
cp "$here/goosecoin-wallet" "$bin.new" && chmod 755 "$bin.new" && mv -f "$bin.new" "$bin"
icon_entry="goosecoin3-wallet"
if [ -f "$here/goosecoin-wallet.png" ]; then
  cp "$here/goosecoin-wallet.png" "$icon"
  chmod 644 "$icon"
  icon_entry=$(escape_desktop_value "$icon")
fi
exec_bin=$(escape_desktop_exec_arg "$bin")

cat > "$desk" <<DESK
[Desktop Entry]
Type=Application
Name=Goose3 wallet
Comment=Mine, send and receive GOOSE
Exec="$exec_bin"
Icon=$icon_entry
Terminal=false
StartupNotify=true
StartupWMClass=goosecoin-wallet
Categories=Finance;Network;
DESK

refresh_desktop_caches
echo "Installed: $bin"
echo "Open it from your menu (Goose3 wallet) or run: goosecoin-wallet"
