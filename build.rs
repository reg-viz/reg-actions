fn main() {
    println!("cargo:rerun-if-changed=vendor/libwebp-sse41");
    let target = std::env::var("TARGET").unwrap_or_default();
    if matches!(
        target.as_str(),
        "x86_64-pc-windows-msvc" | "x86_64-apple-darwin"
    ) {
        let mut build = cc::Build::new();
        build
            .include("vendor/libwebp-sse41")
            .file("vendor/libwebp-sse41/src/dsp/lossless_sse41.c");
        if target == "x86_64-apple-darwin" {
            build.flag("-msse4.1");
        }
        build.compile("reg_webp_lossless_sse41");
    }
}
