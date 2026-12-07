use std::path::Path;

fn main() {
    // Track new and removed Vite chunks as well as changes to existing assets.
    println!("cargo:rerun-if-changed=console/dist");
    assert!(
        Path::new("console/dist/index.html").is_file(),
        "Build the OpenLynx console before compiling the root package: run `make openlynx-console` (or install dependencies and run the build in console)."
    );
}
