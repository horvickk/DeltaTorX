#!/usr/bin/env bash
# Stage pinned native executables and rule sets for this architecture.
set -euo pipefail
cd "$(dirname "$0")/.."
cache=$PWD/cache
vendor=$PWD/vendor/linux
mkdir -p "$cache" "$vendor"
case "$(uname -m)" in
  x86_64) arch=amd64; digest=4ee312005becc6cdb9315508f42238d2908eac62cde895d2000aa278ec7feeec ;;
  aarch64) arch=arm64; digest=ec4d676f4f92b6f75065eb9b8e5ea9a3f4181d0624ba1517b5bebd4409bf4182 ;;
  *) echo 'The bundled engines require x86_64 or aarch64.' >&2; exit 1 ;;
esac
download() {
  curl --proto '=https' --proto-redir '=https' -fLsS --retry 3 "$1" -o "$2.part"
  mv -f "$2.part" "$2"
}
verified() {
  if ! echo "$2  $3" | sha256sum --status -c - 2>/dev/null; then download "$1" "$3"; fi
  echo "$2  $3" | sha256sum -c -
}

# Match the signed Expert Bundle used for Windows. Import only into an
# ephemeral keyring and check the signing primary fingerprint as well.
tor=tor-expert-bundle-linux-$(uname -m)-16.0.4.tar.gz
key=EF6E286DDA85EA2A4BA7DE684E2C6E8793298290
verified https://raw.githubusercontent.com/torproject/torbrowser-launcher/main/share/torbrowser-launcher/tor-browser-developers.asc \
  dec5a4dfb6e6d307b13f231d04334620f3b8f0b2417deadbdd2383af3f5ae418 "$cache/developers.asc"
ring=$(mktemp -d)
trap 'rm -rf "$ring"' EXIT
gpg --homedir "$ring" --batch --import "$cache/developers.asc"
verify_tor() {
  gpg --homedir "$ring" --batch --status-fd 1 --verify "$cache/$tor.asc" "$cache/$tor" 2>/dev/null |
    grep -E "^\\[GNUPG:\\] VALIDSIG .* $key$"
}
if ! verify_tor; then
  for base in https://dist.torproject.org/torbrowser https://archive.torproject.org/tor-package-archive/torbrowser; do
    download "$base/16.0.4/$tor" "$cache/$tor" && download "$base/16.0.4/$tor.asc" "$cache/$tor.asc" && verify_tor && break
  done
fi
verify_tor
rm -rf "$vendor"
mkdir -p "$vendor"/{docs,bridges,rules}
tar -xzf "$cache/$tor" -C "$vendor"
chmod +x "$vendor/tor/tor" "$vendor/tor/pluggable_transports/lyrebird"
LD_LIBRARY_PATH="$vendor/tor:$vendor/tor/lib" ldd "$vendor/tor/tor"
LD_LIBRARY_PATH="$vendor/tor:$vendor/tor/lib" "$vendor/tor/tor" --version
cp ../Android/app/src/main/assets/bridges/*.txt "$vendor/bridges/"
router=sing-box-1.14.11-linux-$arch.tar.gz
verified "https://github.com/SagerNet/sing-box/releases/download/v1.14.11/$router" "$digest" "$cache/$router"
tar -xzf "$cache/$router" --strip-components=1 -C "$vendor" "${router%.tar.gz}/sing-box" "${router%.tar.gz}/LICENSE"

fetch_commit() {
  local repo="$1" rev="$2"
  git init -q "$cache/$repo"
  if ! git -C "$cache/$repo" cat-file -e "$rev^{commit}" 2>/dev/null; then
    git -C "$cache/$repo" fetch --quiet --depth=1 --no-tags "https://github.com/SagerNet/$repo.git" "$rev"
  fi
}
rules() {
  fetch_commit "$1" "$2"
  fetch_commit "$1" "$3"
  git -C "$cache/$1" archive "$2" -- "$4" | tar -xf - -C "$vendor/rules"
  git -C "$cache/$1" show "$3:LICENSE" > "$vendor/docs/$1-license.txt"
}
rules sing-geoip c948ee42f8a031c96bda72b172dc97a9906083d5 ecd02c178af5efbac38d427a8d178f940327de1f 'geoip-*.srs'
rules sing-geosite e3b748b84f88df0a1b0fd793722aa91a12bf13bf dd64ae0ebf2ee69166c0510042b3e96c085f27df 'geosite-*.srs'
source_rev=dd41fd809165ededc39f55d8017713cc7a223b30
fetch_commit sing-box "$source_rev"
git -C "$cache/sing-box" archive -o "$vendor/docs/sing-box-source.zip" "$source_rev"

export CGO_ENABLED=0
GOBIN="$vendor" go install -trimpath -ldflags="-s -w" www.bamsoftware.com/git/dnstt.git/dnstt-client@v1.20260501.0
go version -m "$vendor/dnstt-client" > "$vendor/docs/dnstt-dependencies.txt"
echo 'DNSTT v1.20260501.0 CC0-1.0 https://www.bamsoftware.com/software/dnstt/' >> "$vendor/docs/dnstt-dependencies.txt"
(
  cd gate
  go mod download
  go mod verify
  python3 prepare.py
  go test -mod=vendor -timeout 60s . github.com/xen0bit/veepin/internal/ppp
  go build -mod=vendor -trimpath -ldflags="-s -w" -o "$vendor/gate" .
  cp build/gate-licenses.txt "$vendor/docs/"
  go version -m "$vendor/gate" > "$vendor/docs/gate-dependencies.txt"
)
