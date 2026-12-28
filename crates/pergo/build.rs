fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if let Err(e) = embed_resource::compile(
        "assets/app.rc",
        embed_resource::ParamsIncludeDirs(["assets"]),
    )
    .manifest_optional()
    {
        println!("cargo:warning=could not embed the Windows icon resource: {e}");
    }
}
