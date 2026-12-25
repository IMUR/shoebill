//! HTTPS: serve the same app over TLS from a certificate and key on disk,
//! pick up renewed files without a restart, and turn the plain-HTTP port into
//! a signpost to the HTTPS address.

use crate::config::Server;
use anyhow::{Context, Result};
use axum::extract::State;
use axum::http::{header, HeaderMap, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Router;
use axum_server::tls_rustls::RustlsConfig;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Marks requests that arrived over TLS, so the login cookie can be flagged Secure.
#[derive(Clone, Copy)]
pub struct OverTls;

pub fn install_crypto() {
    // rustls needs one process-wide provider; a second call is harmless.
    // ring is used because it cross-compiles to a static Pi binary without extra tooling.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub async fn load(cert: &Path, key: &Path) -> Result<RustlsConfig> {
    RustlsConfig::from_pem_file(cert, key)
        .await
        .with_context(|| format!("cannot use the certificate {} with the key {}", cert.display(), key.display()))
}

/// Start the HTTPS listener. Returns once it is bound; serving continues in the background.
pub async fn start(server: &Server, app: Router) -> Result<()> {
    let cert = PathBuf::from(&server.tls_cert);
    let key = PathBuf::from(&server.tls_key);
    let config = load(&cert, &key).await?;
    let addr: SocketAddr = server.https_listen.parse().with_context(|| format!("{} is not an address like 0.0.0.0:443", server.https_listen))?;
    let listener = std::net::TcpListener::bind(addr).with_context(|| format!("cannot listen on {addr}"))?;
    listener.set_nonblocking(true)?;
    let serving = axum_server::from_tcp_rustls(listener, config.clone())?;
    tokio::spawn(async move {
        if let Err(e) = serving.serve(app.into_make_service_with_connect_info::<SocketAddr>()).await {
            tracing::error!("the HTTPS listener stopped: {e}");
        }
    });
    tokio::spawn(watch(config, cert, key));
    Ok(())
}

fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Renewals replace the files; reload when either one changes.
async fn watch(config: RustlsConfig, cert: PathBuf, key: PathBuf) {
    let mut seen = (stamp(&cert), stamp(&key));
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let now = (stamp(&cert), stamp(&key));
        if now == seen {
            continue;
        }
        // give the renewal a moment to finish writing both files
        tokio::time::sleep(Duration::from_secs(5)).await;
        let now = (stamp(&cert), stamp(&key));
        match config.reload_from_pem_file(&cert, &key).await {
            Ok(()) => tracing::info!("certificate reloaded from {}", cert.display()),
            Err(e) => tracing::error!("the new certificate could not be loaded, keeping the old one: {e}"),
        }
        seen = now;
    }
}

struct Target {
    public_url: String,
    https_port: u16,
}

/// Where a plain-HTTP request should go instead.
fn destination(target: &Target, host_header: Option<&str>, path_and_query: &str) -> String {
    let base = if !target.public_url.is_empty() {
        target.public_url.trim_end_matches('/').to_string()
    } else {
        let host = host_header.unwrap_or("localhost");
        // drop the port, keeping bracketed IPv6 addresses whole
        let name = match host.rfind(':') {
            Some(i) if !host[i..].contains(']') => &host[..i],
            _ => host,
        };
        if target.https_port == 443 {
            format!("https://{name}")
        } else {
            format!("https://{name}:{}", target.https_port)
        }
    };
    format!("{base}{path_and_query}")
}

async fn redirect(State(target): State<Arc<Target>>, headers: HeaderMap, uri: Uri) -> Response {
    let path = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    // Temporary, so turning HTTPS off later is not undone by a browser's memory.
    Redirect::temporary(&destination(&target, host, path)).into_response()
}

/// A router that answers every plain-HTTP request with a redirect to HTTPS.
pub fn redirect_router(server: &Server) -> Router {
    let https_port = server.https_listen.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(443);
    let target = Arc::new(Target { public_url: server.public_url.clone(), https_port });
    Router::new().fallback(redirect).with_state(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations() {
        let named = Target { public_url: "https://birds.shoes/".into(), https_port: 443 };
        assert_eq!(destination(&named, Some("192.168.254.136:8090"), "/api/day?date=2026-12-17"), "https://birds.shoes/api/day?date=2026-12-17");
        let bare = Target { public_url: String::new(), https_port: 443 };
        assert_eq!(destination(&bare, Some("shoebill.local:8090"), "/"), "https://shoebill.local/");
        let odd = Target { public_url: String::new(), https_port: 8443 };
        assert_eq!(destination(&odd, Some("192.168.1.5"), "/x"), "https://192.168.1.5:8443/x");
        assert_eq!(destination(&odd, Some("[fe80::1]:8090"), "/"), "https://[fe80::1]:8443/");
        assert_eq!(destination(&odd, None, "/"), "https://localhost:8443/");
    }
}
