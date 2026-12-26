#[cfg(windows)]
#[path = "src/icon.rs"]
mod icon;
fn main() {
    println!("cargo:rerun-if-env-changed=DELTATORX_VERSION");
    println!("cargo:rerun-if-changed=src/icon.rs");
    #[cfg(windows)]
    {
        let version = std::env::var("DELTATORX_VERSION")
            .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string());
        let target = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("app.ico");
        // A 64 x 64 32-bit DIB in a single-entry icon directory.
        let mut data = vec![0u8, 0, 1, 0, 1, 0, 64, 64, 0, 0, 1, 0, 32, 0];
        for n in [
            40u32 + 64 * 64 * 4 + 64 * 8,
            22,
            40,
            64,
            128,
            0x00200001,
            0,
            64 * 64 * 4,
            0,
            0,
            0,
            0,
        ] {
            data.extend_from_slice(&n.to_le_bytes());
        }
        let bytes = icon::rgba();
        for row in bytes.chunks_exact(64 * 4).rev() {
            for c in row.chunks_exact(4) {
                data.extend_from_slice(&[c[2], c[1], c[0], c[3]]);
            }
        }
        data.extend_from_slice(&[0; 64 * 8]);
        std::fs::write(&target, data).unwrap();
        let mut res = winresource::WindowsResource::new();
        res.set_icon(target.to_str().unwrap())
            .set("ProductName", "DeltaTorX")
            .set("FileDescription", "DeltaTorX desktop")
            .set("CompanyName", "horvickk")
            .set("FileVersion", &version)
            .set("ProductVersion", &version);
        let parts: Vec<u64> = version
            .split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect();
        if let [a, b, c] = parts[..] {
            let number = (a << 48) | (b << 32) | (c << 16);
            res.set_version_info(winresource::VersionInfo::FILEVERSION, number);
            res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
        }
        res.compile().expect("Windows application resources");
    }
}
