fn main() {
    // Without this, a new build of the web interface would not be embedded again.
    println!("cargo:rerun-if-changed=../../web/dist");
}
