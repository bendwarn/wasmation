fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Cua's native backend links Swift concurrency via @rpath.
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        println!("cargo:rerun-if-changed=src/vision.m");
        cc::Build::new()
            .file("src/vision.m")
            .flag("-fobjc-arc")
            .compile("anchor");
        for framework in ["Foundation", "Vision", "CoreGraphics"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
