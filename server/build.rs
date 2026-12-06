fn main() {
    // ONNX Runtime's Android static library references Android logging and
    // the usual system libraries. Rust links libc/libm by default, but the
    // ONNX Runtime archive needs these explicitly.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        for lib in ["log", "dl", "z", "m"] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
