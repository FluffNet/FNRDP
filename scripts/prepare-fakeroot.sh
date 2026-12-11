#!/bin/sh
# Stage a fresh package tree. Package creation and installation are separate.
set -eu
cd "$(dirname "$0")/.."
repo=$PWD
destination="$repo/fakeroot"
build_dir=$1
cmake=$2

[ "$(uname -s)" = Linux ] || { echo 'Run make fakeroot on Fluff Linux/Arch Linux.' >&2; exit 1; }
[ ! -L "$destination" ] || { echo 'Refusing to replace a symlink at fakeroot.' >&2; exit 1; }
if [ -e "$destination" ] && [ ! -d "$destination" ]; then
    echo 'fakeroot already exists and is not a directory.' >&2; exit 1
fi
build_date=${SOURCE_DATE_EPOCH:-$(date +%s)}
case "$build_date" in ''|*[!0-9]*) echo 'SOURCE_DATE_EPOCH must be an integer timestamp.' >&2; exit 1 ;; esac
build_arch=$(uname -m)
case "$build_arch" in x86_64|aarch64) ;; *) echo "Unsupported package architecture: $build_arch" >&2; exit 1 ;; esac

stage=$(mktemp -d "$build_dir/fakeroot-stage.XXXXXX")
chmod 755 "$stage"
# Failed staging stays in build/ for inspection; the previous tree stays intact.
DESTDIR="$stage" "$cmake" --install "$build_dir" --prefix /usr --strip
install -m644 packaging/fnrdp.install "$stage/.INSTALL"
size=$(du -sk --apparent-size "$stage" | awk '{printf "%.0f\n", $1 * 1024}')
sed -e "s/^builddate = .*/builddate = $build_date/" \
    -e "s/^size = .*/size = $size/" \
    -e "s/^arch = .*/arch = $build_arch/" \
    .PKGINFO > "$stage/.PKGINFO"
chmod 644 "$stage/.PKGINFO"

if [ -d "$destination" ]; then
    backup=$(mktemp -d "$build_dir/fakeroot-backup.XXXXXX")
    mv "$destination" "$backup/fakeroot"
    printf 'Previous staging preserved at %s/fakeroot\n' "$backup"
fi
mv "$stage" "$destination"
printf 'Copied to fakeroot.\n'
