use std::path::Path;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(web_bundle)");
    if Path::new("web-dist/index.html").is_file() {
        println!("cargo::rustc-cfg=web_bundle");
        println!("cargo::rerun-if-changed=web-dist");
    } else {
        // Cargo reruns a script on every build while a watched path is missing,
        // which would recompile birka each time. The crate root also notices a
        // bundle that appears later.
        println!("cargo::rerun-if-changed=.");
    }
}
