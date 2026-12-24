fn main() {
    // The Objective-C bindings name frameworks Bookstacker never uses (CloudKit, Metal, ...). Do not load them.
    println!("cargo:rustc-link-arg-bins=-Wl,-dead_strip_dylibs");
    println!("cargo:rerun-if-changed=build.rs");
}
