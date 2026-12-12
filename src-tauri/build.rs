fn main() {
    let is_release = std::env::var("PROFILE").as_deref() == Ok("release");
    let is_msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    if is_release && is_msvc {
        // Hardening PE Windows: hilangkan referensi .pdb/RSDS & aktifkan mitigasi eksploitasi.
        println!("cargo:rustc-link-arg-bins=/DEBUG:NONE");
        println!("cargo:rustc-link-arg-bins=/GUARD:CF");
        println!("cargo:rustc-link-arg-bins=/DYNAMICBASE");
        println!("cargo:rustc-link-arg-bins=/HIGHENTROPYVA");
        println!("cargo:rustc-link-arg-bins=/NXCOMPAT");
        if arch == "x86_64" {
            println!("cargo:rustc-link-arg-bins=/CETCOMPAT");
        }
    }

    tauri_build::build()
}
