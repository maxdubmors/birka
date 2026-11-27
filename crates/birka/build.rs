use std::path::Path;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(web_bundle)");
    println!("cargo::rerun-if-changed=web-dist");
    println!("cargo::rerun-if-changed=web-placeholder");
    if Path::new("web-dist/index.html").is_file() {
        println!("cargo::rustc-cfg=web_bundle");
    }
}
