use std::{
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
};
use thiserror::Error;
#[derive(Debug, Clone)]
pub struct Site {
    pub verify_root: PathBuf,
    pub port: u16,
    pub backend: Backend,
    pub log: PathBuf,
    pub hosts: Vec<String>,
}
impl Site {
    pub fn new(verify_root: PathBuf, port: u16, backend: Backend, log: PathBuf) -> Self {
        Self {
            verify_root,
            port,
            backend,
            log,
            hosts: Vec::new(),
        }
    }
    pub fn with_hosts(mut self, hosts: Vec<String>) -> Self {
        self.hosts = hosts;
        self
    }
}
#[derive(Debug, Clone)]
pub enum Backend {
    Static { root: PathBuf },
    Proxy { port: u16 },
    Php { root: PathBuf, upstreams: Vec<u16> },
}
#[derive(Debug, Error)]
pub enum CaddyError {
    #[error("No available local port")]
    NoPort,
    #[error("Path contains characters unsafe in a Caddyfile")]
    UnsafePath,
}
fn quote(path: &std::path::Path) -> Result<String, CaddyError> {
    let s = path.to_string_lossy().replace('\\', "/");
    if s.chars()
        .any(|c| c == '"' || c == '\n' || c == '\r' || c == '{' || c == '}')
    {
        return Err(CaddyError::UnsafePath);
    }
    Ok(format!("\"{s}\""))
}
fn foreign_host_guard(hosts: &[String]) -> String {
    // Unpublished sites are local-only: never accept arbitrary Host headers.
    let mut allowed = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    for h in hosts {
        let clean = h.trim();
        if !clean.is_empty() && !allowed.iter().any(|a| a.eq_ignore_ascii_case(clean)) {
            allowed.push(clean.to_string());
        }
    }
    format!(
        "        @foreign not host {}\n        respond @foreign \"Host not allowed\" 421\n",
        allowed.join(" ")
    )
}
pub fn generate(sites: &[Site]) -> Result<String, CaddyError> {
    // Loopback is a transport boundary, not proof that cloudflared sent a request.
    let mut result = String::from(
        "{\n    admin off\n    servers {\n        trusted_proxies static 127.0.0.0/8 ::1/128\n    }\n}\n",
    );
    for site in sites {
        let foreign_guard = foreign_host_guard(&site.hosts);
        result.push_str(&format!(
            r#"
http://:{} {{
    bind 127.0.0.1
    encode zstd gzip
    header {{
        X-Hostify-Verify hostify
        X-Content-Type-Options nosniff
        X-Frame-Options SAMEORIGIN
        Referrer-Policy strict-origin-when-cross-origin
    }}
"#,
            site.port
        ));
        if matches!(site.backend, Backend::Php { .. }) {
            result.push_str(r#"    map {http.request.header.X-Forwarded-Proto} {hostify_scheme} {hostify_https} {
        default http off
        https https on
    }
"#);
        }
        result.push_str(&format!(
            r#"    route {{
        @untrusted not remote_ip 127.0.0.0/8 ::1/128
        request_header @untrusted -X-Forwarded-*
        request_header @untrusted -X-Forwarded-For
        request_header @untrusted -X-Forwarded-Proto
        request_header @untrusted -X-Forwarded-Host
        request_header @untrusted -CF-Connecting-IP
        handle_path /.well-known/hostify-verify/* {{
            root * {}
            header Cache-Control no-store
            file_server
        }}
        handle /.well-known/hostify-caddy-ok {{
            respond 200
        }}
{}"#,
            quote(&site.verify_root)?,
            foreign_guard
        ));
        match &site.backend {
            Backend::Static { root } | Backend::Php { root, .. } => {
                let root_text = root.to_string_lossy();
                let root = PathBuf::from(root_text.strip_prefix(r"\\?\").unwrap_or(&root_text));
                // Strip only the public well-known prefix. Hidden descendants remain private.
                result.push_str(&format!(
                    r#"        handle_path /.well-known/* {{
            root * {}
            @hiddenWellKnown path_regexp (^|/)\.
            respond @hiddenWellKnown 404
            @wellKnownPrivate path_regexp "(?i)(\.php|\.(ini|log)$|::|:\$|[. ]$)"
            respond @wellKnownPrivate 404
            file_server
        }}
"#,
                    quote(&root.join(".well-known"))?
                ));
                match &site.backend {
                    Backend::Static { .. } => result.push_str(&format!(
                        r#"        handle {{
            root * {}
            @hidden path_regexp (^|/)\.
            respond @hidden 404
            file_server
        }}
"#,
                        quote(&root)?
                    )),
                    Backend::Php { upstreams, .. } => {
                        let upstreams = upstreams
                            .iter()
                            .map(|p| format!("127.0.0.1:{p}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        result.push_str(&format!(r#"        handle {{
            route {{
                @hidden path_regexp (^|/)\.
                respond @hidden 404
                @private path_regexp "(?i)(::|:\$|[. ]$|(^|/)(composer\.(json|lock)|[^/]*\.(ini|log))(/|$)|^/vendor(/|$))"
                respond @private 404
                root * {}
                php_fastcgi {} {{
                    env HTTPS {{hostify_https}}
                    env REQUEST_SCHEME {{hostify_scheme}}
                    lb_policy least_conn
                    lb_try_duration 30s
                    unhealthy_request_count 1
                }}
                @phpSource path_regexp (?i)\.php
                respond @phpSource 404
                file_server
            }}
        }}
"#, quote(&root)?, upstreams));
                    }
                    _ => unreachable!(),
                }
            }
            Backend::Proxy { port } => result.push_str(&format!(
                r#"        handle {{
            reverse_proxy 127.0.0.1:{} {{
                flush_interval -1
            }}
        }}
"#,
                port
            )),
        }
        result.push_str(&format!(
            "    }}\n    log {{\n        output file {}\n    }}\n}}\n",
            quote(&site.log)?
        ));
    }
    Ok(result)
}
/// Returns a currently bindable port. Callers must still handle a race at actual server startup.
pub fn allocate_port(start: u16, reserved: &[u16]) -> Result<u16, CaddyError> {
    (start.max(1)..=u16::MAX)
        .find(|port| {
            !reserved.contains(port) && TcpListener::bind((Ipv4Addr::LOCALHOST, *port)).is_ok()
        })
        .ok_or(CaddyError::NoPort)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_is_loopback_and_static() {
        let s = generate(&[Site {
            verify_root: "verify".into(),
            port: 9000,
            backend: Backend::Static {
                root: "site".into(),
            },
            log: "log".into(),
            hosts: vec![],
        }])
        .expect("config");
        assert!(s.contains("admin off"));
        assert!(s.contains("http://:9000 {"));
        assert!(s.contains("bind 127.0.0.1"));
        assert!(s.contains("respond @hidden 404"));
        assert!(s.contains("X-Hostify-Verify hostify"));
        assert!(!s.contains("browse"));
    }
    #[test]
    fn generated_configs_define_headers_well_known_and_proxy_trust() {
        for backend in [
            Backend::Static {
                root: "site".into(),
            },
            Backend::Proxy { port: 9001 },
            Backend::Php {
                root: "site".into(),
                upstreams: vec![9002],
            },
        ] {
            let php = matches!(backend, Backend::Php { .. });
            let static_or_php = !matches!(backend, Backend::Proxy { .. });
            let c = generate(&[Site::new("verify".into(), 9000, backend, "log".into())]).unwrap();
            for expected in [
                "trusted_proxies static 127.0.0.0/8 ::1/128",
                "@untrusted not remote_ip 127.0.0.0/8 ::1/128",
                "request_header @untrusted -X-Forwarded-Proto",
                "request_header @untrusted -CF-Connecting-IP",
                "encode zstd gzip",
                "X-Content-Type-Options nosniff",
                "Referrer-Policy strict-origin-when-cross-origin",
                "X-Frame-Options SAMEORIGIN",
            ] {
                assert!(c.contains(expected), "missing {expected}");
            }
            assert!(!c.contains("Strict-Transport-Security"));
            if static_or_php {
                assert!(c.contains("handle_path /.well-known/*"));
                assert!(c.contains("@hiddenWellKnown path_regexp (^|/)\\."));
                assert!(c.contains("respond @hidden 404"));
            }
            if php {
                assert!(c.contains("env HTTPS {hostify_https}"));
                assert!(c.contains("env REQUEST_SCHEME {hostify_scheme}"));
                assert!(c.contains("https https on"));
            }
        }
    }
    #[test]
    fn does_not_return_ephemeral_port_zero() {
        assert_ne!(allocate_port(0, &[]).expect("port"), 0);
    }
    #[test]
    fn skips_busy_port() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        if port < u16::MAX {
            assert_ne!(allocate_port(port, &[]).expect("port"), port);
        }
    }
}

#[cfg(test)]
mod marker_integration {
    use super::*;
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[tokio::test]
    async fn real_caddy_marker_and_hidden_paths() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            println!("SKIP real Caddy: LOCALAPPDATA is unavailable");
            return;
        };
        let binary = PathBuf::from(local).join("Hostify/bin/caddy.exe");
        if !binary.is_file() {
            println!("SKIP real Caddy: {} does not exist", binary.display());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("site/current");
        let marker = dir.path().join("verify");
        std::fs::create_dir_all(root.join(".well-known")).unwrap();
        std::fs::create_dir_all(&marker).unwrap();
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        std::fs::write(marker.join(&nonce), &nonce).unwrap();
        std::fs::write(root.join(".env"), "secret").unwrap();
        std::fs::write(root.join(".well-known/anything-else"), "secret").unwrap();
        std::fs::write(root.join("index.html"), "website").unwrap();
        let port = allocate_port(19000, &[]).unwrap();
        let config = generate(&[Site {
            verify_root: marker,
            port,
            backend: Backend::Static { root },
            log: dir.path().join("access.log"),
            hosts: vec!["www.example.test".into()],
        }])
        .unwrap();
        assert!(config.contains("handle_path /.well-known/hostify-verify/*"));
        assert!(!config.contains("browse"));
        let path = dir.path().join("Caddyfile");
        std::fs::write(&path, config).unwrap();
        let output = std::process::Command::new(&binary)
            .args(["validate", "--adapter", "caddyfile", "--config"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let child = std::process::Command::new(&binary)
            .args(["run", "--adapter", "caddyfile", "--config"])
            .arg(&path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let _child = Child(child);
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .unwrap();
        let base = format!("http://127.0.0.1:{port}");
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if client.get(&base).send().await.is_ok() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        let response = client
            .get(format!("{base}/.well-known/hostify-verify/{nonce}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["Cache-Control"], "no-store");
        assert_eq!(response.text().await.unwrap(), nonce);
        // The tunnel forwards the public hostname; a Host-bound site returns 200 with no body.
        for (path, body) in [
            ("/".to_string(), "website"),
            (
                format!("/.well-known/hostify-verify/{nonce}"),
                nonce.as_str(),
            ),
        ] {
            let response = client
                .get(format!("{base}{path}"))
                .header(reqwest::header::HOST, "www.example.test")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200, "{path}");
            assert_eq!(response.text().await.unwrap(), body, "{path}");
        }
        assert!(
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 2], port)),
                std::time::Duration::from_millis(500)
            )
            .is_err(),
            "the listener must stay on 127.0.0.1"
        );
        // Foreign Host header is rejected with 421 Misdirected Request.
        let foreign_resp = client
            .get(format!("{base}/"))
            .header(reqwest::header::HOST, "foreign.example")
            .send()
            .await
            .unwrap();
        assert_eq!(foreign_resp.status(), 421);

        let well_known = client
            .get(format!("{base}/.well-known/anything-else"))
            .send()
            .await
            .unwrap();
        assert_eq!(well_known.status(), 200);
        assert_eq!(well_known.text().await.unwrap(), "secret");
        for path in ["/.env", "/.well-known/hostify-verify/"] {
            assert_eq!(
                client
                    .get(format!("{base}{path}"))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                404,
                "{path}"
            );
        }
        let source = dir.path().join("source");
        std::fs::create_dir(&source).unwrap();
        for i in 0..5 {
            let text = format!("updated {i}");
            std::fs::write(source.join("index.html"), &text).unwrap();
            crate::import::import(&source, "directory", &dir.path().join("site")).unwrap();
            assert_eq!(
                client
                    .get(&base)
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap(),
                text
            );
        }
        assert_eq!(
            std::fs::read_dir(dir.path().join("site/releases"))
                .unwrap()
                .count(),
            3
        );
        println!(
            "Real Caddy validated and served the marker; hidden paths and directory listing returned 404"
        );
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn unpublished_sites_are_host_restricted_and_still_serve_local_preview() {
        for backend in [
            Backend::Static {
                root: "site".into(),
            },
            Backend::Proxy { port: 9001 },
            Backend::Php {
                root: "site".into(),
                upstreams: vec![9002],
            },
        ] {
            let config = generate(&[Site {
                verify_root: "verify".into(),
                port: 9000,
                backend,
                log: "log".into(),
                hosts: vec![],
            }])
            .unwrap();
            assert!(config.contains("@foreign not host localhost 127.0.0.1"));
            assert!(config.contains("respond @foreign \"Host not allowed\" 421"));
            assert!(config.contains("bind 127.0.0.1"));
        }
    }
    #[test]
    fn proxy_keeps_marker_headers_and_independent_health() {
        let c = generate(&[Site {
            verify_root: "verify".into(),
            port: 9000,
            backend: Backend::Proxy { port: 9001 },
            log: "log".into(),
            hosts: vec![],
        }])
        .unwrap();
        for text in [
            "handle_path /.well-known/hostify-verify/*",
            "handle /.well-known/hostify-caddy-ok",
            "reverse_proxy 127.0.0.1:9001",
            "flush_interval -1",
            "X-Hostify-Verify hostify",
        ] {
            assert!(c.contains(text));
        }
        assert!(!c.contains("file_server\n        }\n    }"));
    }
}

#[cfg(test)]
mod php_tests {
    use super::*;
    #[test]
    fn real_caddy_validates_php_pool_and_guards() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            eprintln!(
                "SKIP real Caddy PHP validation: LOCALAPPDATA unavailable; run live tests on a prepared Windows host."
            );
            return;
        };
        let binary = PathBuf::from(local).join("Hostify/bin/caddy.exe");
        if !binary.is_file() {
            eprintln!(
                "SKIP real Caddy PHP validation: {} missing; run live tests with Caddy installed.",
                binary.display()
            );
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let config = generate(&[Site {
            verify_root: d.path().join("verify"),
            port: 19000,
            backend: Backend::Php {
                root: d.path().to_owned(),
                upstreams: vec![19001, 19002],
            },
            log: d.path().join("access.log"),
            hosts: vec![],
        }])
        .unwrap();
        for expected in [
            "::",
            ":\\$",
            "(?i)\\.php",
            "lb_policy least_conn",
            "lb_try_duration 30s",
            "unhealthy_request_count 1",
            "127.0.0.1:19001 127.0.0.1:19002",
        ] {
            assert!(config.contains(expected), "{expected}");
        }
        let path = d.path().join("Caddyfile");
        std::fs::write(&path, config).unwrap();
        let result = std::process::Command::new(binary)
            .args(["validate", "--adapter", "caddyfile", "--config"])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
