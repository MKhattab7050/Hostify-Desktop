use std::{env, fs, io, path::Path};
fn walk(root: &Path, dir: &Path, out: &mut String) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() { walk(root, &path, out)?; }
        else if kind.is_file() {
            let rel = path.strip_prefix(root).map_err(io::Error::other)?.to_string_lossy().replace('\\', "/");
            let mime = match path.extension().and_then(|s| s.to_str()).unwrap_or("") {
                "html" => "text/html; charset=utf-8", "js" => "text/javascript; charset=utf-8", "css" => "text/css; charset=utf-8", "json" => "application/json", "webmanifest" => "application/manifest+json", "svg" => "image/svg+xml", "png" => "image/png", "ico" => "image/x-icon", "woff2" => "font/woff2", _ => "application/octet-stream",
            };
            let absolute = path.canonicalize()?;
            out.push_str(&format!("({:?}, {:?}, include_bytes!({:?})),\n", format!("/{rel}"), mime, absolute.to_string_lossy()));
        }
    }
    Ok(())
}
fn main() -> io::Result<()> {
    let root = Path::new("../../dist-remote");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut content = String::from("static ASSETS: &[(&str, &str, &[u8])] = &[\n");
    if root.is_dir() { walk(root, root, &mut content)?; }
    content.push_str("];\n");
    let out = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR missing"))?;
    fs::write(Path::new(&out).join("remote_assets.rs"), content)
}
