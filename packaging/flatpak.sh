#!/bin/bash
# Makes the Flatpak from the Debian package: packaging/flatpak.sh bootiso.deb BootISO.flatpak
# The application is the same file as in the other packages. Needs flatpak, dpkg-deb or ar, appstreamcli.
set -euo pipefail
deb=$(realpath "$1"); out=$(realpath -m "$2"); here=$(cd "$(dirname "$0")" && pwd)
id=dev._2c2t.BootISO
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cd "$work"

mkdir deb; (cd deb; ar x "$deb"; tar xf data.tar.*)
# Same result as "flatpak build-init", which wants the whole Sdk although nothing is compiled here.
mkdir -p app/files app/var
printf '[Application]\nname=%s\nruntime=org.gnome.Platform/x86_64/51\nsdk=org.gnome.Sdk/x86_64/51\n' $id > app/metadata
install -Dm755 deb/usr/bin/bootiso app/files/bin/bootiso
install -Dm644 "$here/../LICENSE" app/files/share/licenses/$id/LICENSE
install -Dm644 deb/usr/share/applications/bootiso.desktop app/files/share/applications/$id.desktop
sed -i "s/^Icon=.*/Icon=$id/" app/files/share/applications/$id.desktop
install -Dm644 "$here/../app/icons/icon.svg" app/files/share/icons/hicolor/scalable/apps/$id.svg
install -Dm644 "$here/../app/icons/128x128.png" app/files/share/icons/hicolor/128x128/apps/$id.png
install -Dm644 "$here/linux/metainfo.xml" app/files/share/metainfo/$id.metainfo.xml
sed -i "s/>bootiso.desktop</>$id.desktop</" app/files/share/metainfo/$id.metainfo.xml
# What software centres show.
appstreamcli compose --prefix=/ --origin=$id --result-root=app/files --data-dir=app/files/share/app-info/xmls \
    --icons-dir=app/files/share/app-info/icons/flatpak --components=$id app/files

# UDisks opens the keys and asks for the permission, logind keeps the computer awake. Read access to
# the files is for the ISO files dropped on the window; downloads go to the Downloads folder.
flatpak build-finish app --command=bootiso --share=network --share=ipc --socket=wayland --socket=fallback-x11 --device=dri \
    --system-talk-name=org.freedesktop.UDisks2 --system-talk-name=org.freedesktop.login1 \
    --filesystem=host:ro --filesystem=xdg-download
flatpak build-export --arch=x86_64 --disable-sandbox repo app stable
flatpak build-bundle --arch=x86_64 --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo repo "$out" $id stable
