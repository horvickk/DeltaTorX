"""Verify the actual 64-bit ELF load segments in every packaged Android APK."""
import struct
import sys
import zipfile

PAGE = 16 * 1024


def check_elf(data, path):
    if data[:6] != b"\x7fELF\x02\x01":
        raise ValueError(f"{path}: expected little-endian ELF64")
    offset, = struct.unpack_from("<Q", data, 32)
    stride, count = struct.unpack_from("<HH", data, 54)
    loads = 0
    for i in range(count):
        kind, _, pos, address, _, _, _, alignment = struct.unpack_from(
            "<IIQQQQQQ", data, offset + i * stride
        )
        if kind != 1:  # PT_LOAD
            continue
        loads += 1
        if alignment < PAGE or alignment & (alignment - 1) or (address - pos) % alignment:
            raise ValueError(f"{path}: LOAD {i} is not 16 KB aligned (align={alignment:#x})")
    if not loads:
        raise ValueError(f"{path}: missing LOAD segments")


def check_apk(path):
    with zipfile.ZipFile(path) as apk:
        libs = [name for name in apk.namelist()
                if name.startswith(("lib/arm64-v8a/", "lib/x86_64/")) and name.endswith(".so")]
        if "armeabi-v7a" not in path and "lib/arm64-v8a/libtor.so" not in libs:
            raise ValueError(f"{path}: missing ARM64 Tor executable")
        for name in libs:
            check_elf(apk.read(name), f"{path}/{name}")
        print(f"{path}: 16 KB ELF checks passed for {len(libs)} 64-bit libraries")


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("Usage: check-apk-alignment.py APK [APK ...]")
    for apk_path in sys.argv[1:]:
        check_apk(apk_path)
