//! Redirect the C runtime's reference, not any daemon function or test.
fn main() {
    println!("cargo:rustc-link-arg-bin=httpd-rs=-Wl,--wrap=main");
}
