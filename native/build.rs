fn main() {
    println!("cargo:rustc-check-cfg=cfg(litedisplay)");
    if std::env::var_os("CARGO_FEATURE_LITEDISPLAY").is_some() {
        println!("cargo:rustc-cfg=litedisplay");
    }
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=litecua.manifest");
    println!("cargo:rerun-if-changed=../assets/litecua.ico");
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
