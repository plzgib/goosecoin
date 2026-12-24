#!/bin/sh
# GOOSECOIN WALLET: put the program in your menu (no root, nothing outside your home folder). Its names differ
# from the goosecoin-2 wallet's (goosecoin-wallet.desktop, ~/.local/bin/goosecoin), so installing or removing
# this one never touches that one. A wallet installed by an older copy of this file is replaced, not doubled.
#   ./install.sh              copy goosecoin-wallet to ~/.local/bin and add a menu entry
#   ./install.sh --uninstall  remove the program and the menu entry (your wallet's data stays)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
[ -n "${HOME:-}" ] || { echo "HOME is not set, so there is no home folder to install into."; exit 1; }
bin="$HOME/.local/bin/goosecoin-wallet"
icon="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/goosecoin3-wallet.png"
desk="${XDG_DATA_HOME:-$HOME/.local/share}/applications/goosecoin3-wallet.desktop"
if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$bin" "$bin.prev" "$bin".new* "$icon" "$desk"
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$(dirname "$desk")" || true
  echo "Removed the GOOSECOIN WALLET program and menu entry. Your wallet's data folder was not touched."
  exit 0
fi
# a menu entry is one line per setting, so a path with a line break or tab cannot go in one; and GLib (GNOME's
# menu) drops an entry whose program path has a % in it, however it is written
nl='
'
tab=$(printf '\t')
case "$bin$icon$desk" in
  *"$nl"* | *"$tab"* | *"$(printf '\r')"* | *%*)
    echo "Your home folder's path has a line break, tab or % in it, so a menu entry cannot point to it."
    echo "Run the wallet straight from this folder instead: $here/goosecoin-wallet"
    exit 1 ;;
esac
mkdir -p "$(dirname "$bin")" "$(dirname "$icon")" "$(dirname "$desk")"
# one step per line: under set -e a failure inside an && list would not stop the script
cp "$here/goosecoin-wallet" "$bin.new"
chmod 755 "$bin.new"
mv -f "$bin.new" "$bin"
# Exec= takes the path in double quotes: \ " ` $ get a backslash there, and the file's own escaping doubles
# every backslash again
exec_path=$(printf '%s' "$bin" | sed -e 's/\\/\\\\\\\\/g' -e 's/"/\\\\"/g' -e 's/`/\\\\`/g' -e 's/\$/\\\\$/g')
# Icon= by full path, so the menu and the taskbar find it without an icon-theme cache
icon_line="Icon=goosecoin3-wallet"
if [ -f "$here/goosecoin-wallet.png" ]; then
  cp "$here/goosecoin-wallet.png" "$icon" || exit 1
  icon_line="Icon=$(printf '%s' "$icon" | sed -e 's/\\/\\\\/g')"
fi
# StartupWMClass: the open window's class is the program's file name, goosecoin-wallet; with it GNOME and other
# taskbars match the window to this entry and show the goose, not a blank icon
cat > "$desk.new" <<DESK
[Desktop Entry]
Type=Application
Name=GOOSECOIN WALLET
Comment=Mine, send and receive GOOSE
Exec="$exec_path"
$icon_line
StartupWMClass=goosecoin-wallet
Terminal=false
Categories=Office;Finance;
DESK
mv -f "$desk.new" "$desk"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$(dirname "$desk")" || true
echo "Installed: $bin"
echo "Open it from your menu (GOOSECOIN WALLET) or run: goosecoin-wallet"
