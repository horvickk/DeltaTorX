#!/usr/bin/env bash
# Install an extracted release. No services, capabilities or polkit rules
# are installed. The system layout is required for the privileged helper.
set -euo pipefail
cd "$(dirname "$0")"
case "${1:-}" in
  --system)
    if [[ $EUID -ne 0 ]]; then echo 'Use sudo ./install.sh --system' >&2; exit 1; fi
    prefix=/usr/local
    ;;
  "")
    if [[ $EUID -eq 0 ]]; then echo 'For system installation use --system' >&2; exit 1; fi
    prefix=$HOME/.local
    ;;
  *) echo 'Usage: ./install.sh [--system]' >&2; exit 1 ;;
esac
test -x ./deltatorx && test -x ./deltatorx-cli && test -x ./engines/sing-box && test -x ./engines/tor/tor || exit 1
dest=$prefix/lib/deltatorx
umask 022
mkdir -p "$prefix/lib" "$prefix/bin" "$prefix/share/applications"
stage=$(mktemp -d "$prefix/lib/.deltatorx.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
cp -R engines deltatorx deltatorx-cli README.md Third-party.txt LICENSE "$stage/"
chmod -R u+rwX,go+rX,go-w "$stage"
if [[ -e "$dest" ]]; then
  if [[ ! -x "$dest/deltatorx-cli" || -L "$dest" ]]; then echo "Refusing to overwrite $dest" >&2; exit 1; fi
  mv -T "$dest" "$stage.previous"
fi
if ! mv -T "$stage" "$dest"; then
  if [[ -d "$stage.previous" ]]; then mv -T "$stage.previous" "$dest"; fi
  exit 1
fi
rm -rf "$stage.previous"
for exe in deltatorx deltatorx-cli; do
  ln -sfnT "../lib/deltatorx/$exe" "$prefix/bin/$exe"
done
install -m644 io.horvickk.DeltaTorX.desktop "$prefix/share/applications/"
printf 'Installed in %s/bin. Start deltatorx or deltatorx-cli as your normal user.\n' "$prefix"
