fn main() {
    for f in ["web/dist/index.html", "web/dist/nvl-bundle.js"] {
        println!("cargo:rerun-if-changed={f}");
        if !std::path::Path::new(f).exists() {
            panic!("{f} is missing: run `cd web && npm ci && npm run build` first");
        }
    }
}
