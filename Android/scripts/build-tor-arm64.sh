#!/usr/bin/env bash
# Rebuild the PIE executable launched from nativeLibraryDir, not a JNI shared object.
# Source and patches match the original October 19 Delta-Kronecker Android build.
set -euo pipefail
export ANDROID_NDK_ROOT="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to NDK r27c}"
export ANDROID_NDK="$ANDROID_NDK_ROOT"
export PATH="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"
out="$(pwd)/libtor.so"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
prefix="$work/deps"
mkdir "$prefix"
jobs="$(nproc)"
cc=aarch64-linux-android24-clang
patch_rev=adf7d80406ecd7e2b92faefb70b53f1e70f0bb67

git clone -q --depth=1 -b tor-0.4.9.11 https://gitlab.torproject.org/tpo/core/tor.git tor
git -C tor rev-parse HEAD
[[ "$(git -C tor rev-parse HEAD)" == f3d28b2e0978ca07* ]]
git init -q delta
git -C delta fetch -q --depth=1 https://github.com/the-Delta-Kronecker/tor.git "$patch_rev"
git -C delta checkout -q --detach "$patch_rev"
for patch in delta/patches/*.patch; do
    tr -d '\r' < "$patch" | git -C tor apply -
done

download() {
    curl -fsSL --retry 3 "$1" -o source.tar.gz
    echo "$2  source.tar.gz" | sha256sum --check
    tar -xzf source.tar.gz
}
download https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz \
    9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23
(
    cd zlib-1.3.1
    CC="$cc" AR=llvm-ar RANLIB=llvm-ranlib CFLAGS="-O2 -fPIC" ./configure --static --prefix="$prefix"
    make -j"$jobs" && make install
)
openssl_url=https://github.com/openssl/openssl/releases/download/openssl-3.0.16/openssl-3.0.16.tar.gz
download "$openssl_url" "$(curl -fsSL --retry 3 "$openssl_url.sha256" | cut -c1-64)"
(
    cd openssl-3.0.16
    ./Configure android-arm64 -D__ANDROID_API__=24 --prefix="$prefix" --openssldir="$prefix/ssl" no-shared no-tests
    make -j"$jobs" && make install_sw
)
download https://github.com/libevent/libevent/releases/download/release-2.1.12-stable/libevent-2.1.12-stable.tar.gz \
    92e6de1be9ec176428fd2367677e61ceffc2ee1cb119035037a27d346b0403bb
cmake -S libevent-2.1.12-stable -B event-build \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake" \
    -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-24 \
    -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
    -DEVENT__DISABLE_TESTS=ON -DEVENT__DISABLE_REGRESS=ON -DEVENT__DISABLE_SAMPLES=ON \
    -DEVENT__DISABLE_OPENSSL=ON -DEVENT__LIBRARY_TYPE=STATIC -DBUILD_SHARED_LIBS=OFF \
    -DCMAKE_HAVE_LIBC_PTHREAD=1 -DTHREADS_PREFER_PTHREAD_FLAG=ON
cmake --build event-build -j"$jobs"
cmake --install event-build
(cd tor && autoreconf -fi)
mkdir build
cd build
CC="$cc" AR=llvm-ar RANLIB=llvm-ranlib STRIP=llvm-strip NM=llvm-nm \
    ../tor/configure --host=aarch64-linux-android --build="$(../tor/config.guess)" \
    --with-openssl-dir="$prefix" --with-libevent-dir="$prefix" --with-zlib-dir="$prefix" \
    --disable-asciidoc --disable-man --disable-html-docs --disable-unittests \
    --disable-tool-name-check --disable-zstd --disable-lzma --enable-pic \
    CPPFLAGS="-I$prefix/include" CFLAGS="-O2 -fPIC" \
    LDFLAGS="-L$prefix/lib -L$prefix/lib64 -Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=16384"
make -j"$jobs"
cp src/app/tor "$out"
llvm-readelf -lW "$out" | grep -E 'INTERP|LOAD'
sha256sum "$out"
