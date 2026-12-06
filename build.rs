fn main() {
    println!("cargo:rerun-if-changed=vendor/libwebp-msvc");
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-msvc") {
        cc::Build::new()
            .include("vendor/libwebp-msvc")
            .file("vendor/libwebp-msvc/src/dsp/lossless_sse41.c")
            .compile("reg_webp_lossless_sse41");
    }
}
