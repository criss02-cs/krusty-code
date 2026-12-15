//! On Windows: the icon and the product name of the executable.

fn main() {
    println!("cargo:rerun-if-changed=assets/krustycode.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/krustycode.ico")
            .set("ProductName", "Krusty Code")
            .set("FileDescription", "Krusty Code")
            .set("InternalName", "krustycode");
        if let Err(e) = res.compile() {
            // Without the SDK the program still builds, only without the icon.
            println!("cargo:warning=icona dell'eseguibile non incorporata: {e}");
        }
    }
}
