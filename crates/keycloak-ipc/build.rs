fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Before glibc 2.34, `shm_open` lived in a library of its own.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=rt");
    }
}
