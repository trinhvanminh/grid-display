fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.manifest");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Embed the application manifest (DPI awareness, supported OS versions,
        // long paths) into the PE image. `embed-manifest` works with both the
        // MSVC linker and cross-compilation through cargo-xwin.
        embed_manifest::embed_manifest_file("assets/app.manifest")
            .expect("failed to embed assets/app.manifest");
    }
}
