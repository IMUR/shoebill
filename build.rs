// The UI is embedded from web/dist. If it has not been built yet, put a
// placeholder there so the server still compiles and says what is missing.
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=web/dist");
    let dist = Path::new("web/dist");
    if !dist.join("index.html").exists() {
        std::fs::create_dir_all(dist).expect("create web/dist");
        std::fs::write(
            dist.join("index.html"),
            "<!doctype html><meta charset=utf-8><title>shoebill</title>\
             <body style=\"font-family:sans-serif;padding:2rem\">\
             <h1>shoebill</h1><p>The server is running, but the UI was not built into it. \
             Run <code>npm ci &amp;&amp; npm run build</code> in <code>web/</code>, then rebuild.</p>\
             <p>The API is at <a href=\"/api/status\">/api/status</a>.</p>",
        )
        .expect("write placeholder index.html");
    }
}
