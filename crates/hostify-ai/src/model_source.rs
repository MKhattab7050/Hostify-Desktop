//! Model identifier validation and fixed-host metadata sources.
use futures_util::StreamExt;
pub use reqwest::Url as SourceUrl;
use reqwest::{Url, redirect::Policy};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelId {
    Ollama {
        name: String,
        tag: Option<String>,
    },
    HuggingFace {
        owner: String,
        repo: String,
        quant: Option<String>,
    },
}

#[derive(Debug, Serialize)]
pub struct ModelSourceError {
    pub code: &'static str,
    pub message: String,
}
impl std::fmt::Display for ModelSourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for ModelSourceError {}
fn error(code: &'static str, message: &str) -> ModelSourceError {
    ModelSourceError {
        code,
        message: message.to_owned(),
    }
}
fn invalid() -> ModelSourceError {
    error("invalid_model_name", "Invalid model name.")
}
fn part(s: &str, lowercase: bool) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() && (!lowercase || !c.is_ascii_uppercase()))
        && chars.all(|c| {
            c.is_ascii_alphanumeric() && (!lowercase || !c.is_ascii_uppercase())
                || matches!(c, '.' | '_' | '-')
        })
}
pub fn validate_model_name(name: &str) -> Result<ModelId, ModelSourceError> {
    if name.is_empty()
        || name.chars().count() > 200
        || name.contains("://")
        || name.contains("..")
        || name.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '\\' | '@' | '?' | '#' | '%')
        })
        || name.starts_with(['-', '.'])
    {
        return Err(invalid());
    }
    let first = name.split('/').next().ok_or_else(invalid)?;
    if (first.contains('.') || first.contains(':'))
        && name.contains('/')
        && first != "hf.co"
        && first != "huggingface.co"
    {
        return Err(invalid());
    }
    let segments: Vec<_> = name.split('/').collect();
    if first == "hf.co" || first == "huggingface.co" {
        if segments.len() != 3 || !part(segments[1], false) {
            return Err(invalid());
        }
        let (repo, quant) = split_tag(segments[2])?;
        if !part(repo, false) || quant.is_some_and(|q| !part(q, false)) {
            return Err(invalid());
        }
        return Ok(ModelId::HuggingFace {
            owner: segments[1].to_owned(),
            repo: repo.to_owned(),
            quant: quant.map(str::to_owned),
        });
    }
    if segments.len() > 2 {
        return Err(invalid());
    }
    let (last, tag) = split_tag(segments.last().copied().ok_or_else(invalid)?)?;
    if !part(last, true)
        || tag.is_some_and(|t| !part(t, true))
        || (segments.len() == 2 && !part(first, true))
    {
        return Err(invalid());
    }
    let model = if segments.len() == 2 {
        format!("{first}/{last}")
    } else {
        last.to_owned()
    };
    Ok(ModelId::Ollama {
        name: model,
        tag: tag.map(str::to_owned),
    })
}
fn split_tag(s: &str) -> Result<(&str, Option<&str>), ModelSourceError> {
    let mut parts = s.split(':');
    let name = parts.next().ok_or_else(invalid)?;
    let tag = parts.next();
    if parts.next().is_some() {
        return Err(invalid());
    }
    Ok((name, tag))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GgufFile {
    pub name: String,
    pub bytes: Option<u64>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ModelLicense {
    pub name: String,
    pub url: String,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub name: String,
    pub source: &'static str,
    pub runnable: Option<bool>,
    pub unsupported_reason: Option<String>,
    pub download_bytes: Option<u64>,
    pub format: Option<String>,
    pub quantization: Option<String>,
    pub architecture: Option<String>,
    pub license: Option<ModelLicense>,
    pub gated: Option<bool>,
    pub revision: Option<String>,
    pub source_url: String,
    pub gguf_files: Option<Vec<GgufFile>>,
}

pub struct SourceClient {
    ollama_base: Url,
    hf_base: Url,
    client: reqwest::Client,
}
impl SourceClient {
    pub fn new() -> Result<Self, ModelSourceError> {
        let ollama = Url::parse("https://registry.ollama.ai")
            .map_err(|_| error("source_unavailable", "Could not configure model source."))?;
        let hf = Url::parse("https://huggingface.co")
            .map_err(|_| error("source_unavailable", "Could not configure model source."))?;
        Self::with_bases(ollama, hf)
    }
    #[doc(hidden)]
    pub fn with_bases(ollama: Url, hf: Url) -> Result<Self, ModelSourceError> {
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| error("source_unavailable", "Could not configure model source."))?;
        Ok(Self {
            ollama_base: ollama,
            hf_base: hf,
            client,
        })
    }
    async fn get(
        &self,
        url: Url,
        accept: Option<&str>,
        hf: bool,
    ) -> Result<Vec<u8>, ModelSourceError> {
        let mut request = self.client.get(url);
        if let Some(value) = accept {
            request = request.header(reqwest::header::ACCEPT, value);
        }
        let response = request
            .send()
            .await
            .map_err(|_| error("source_unavailable", "Model source is unavailable."))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND
            || (hf
                && (status == reqwest::StatusCode::UNAUTHORIZED
                    || status == reqwest::StatusCode::FORBIDDEN))
        {
            return Err(error(
                "model_not_found",
                if hf {
                    "Model not found; it may be private or gated."
                } else {
                    "Model not found."
                },
            ));
        }
        if !status.is_success() {
            return Err(error(
                "source_unavailable",
                "Model source returned an unsuccessful status.",
            ));
        }
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|_| error("source_unavailable", "Could not read model source."))?;
            if chunk.len() > MAX_BODY.saturating_sub(body.len()) {
                return Err(error(
                    "source_invalid_response",
                    "Model source response is too large.",
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
    pub async fn inspect(&self, id: &ModelId) -> Result<ModelInfo, ModelSourceError> {
        match id {
            ModelId::Ollama { name, tag } => {
                // Validate again because ModelId is public and can be constructed by callers.
                let display = format!(
                    "{}{}",
                    name,
                    tag.as_ref().map(|t| format!(":{t}")).unwrap_or_default()
                );
                if validate_model_name(&display)? != *id {
                    return Err(invalid());
                }
                let path = if name.contains('/') {
                    name.clone()
                } else {
                    format!("library/{name}")
                };
                let url = self
                    .ollama_base
                    .join(&format!(
                        "/v2/{path}/manifests/{}",
                        tag.as_deref().unwrap_or("latest")
                    ))
                    .map_err(|_| invalid())?;
                let body = self
                    .get(
                        url,
                        Some("application/vnd.docker.distribution.manifest.v2+json"),
                        false,
                    )
                    .await?;
                let data: Value = serde_json::from_slice(&body)
                    .map_err(|_| error("source_invalid_response", "Invalid model source JSON."))?;
                let layers = data
                    .get("layers")
                    .and_then(Value::as_array)
                    .ok_or_else(|| error("source_invalid_response", "Invalid manifest layers."))?;
                let config = data
                    .get("config")
                    .and_then(|v| v.get("size"))
                    .and_then(Value::as_u64)
                    .ok_or_else(|| error("source_invalid_response", "Invalid manifest size."))?;
                let mut size = config;
                let mut gguf = false;
                for layer in layers {
                    let n = layer.get("size").and_then(Value::as_u64).ok_or_else(|| {
                        error("source_invalid_response", "Invalid manifest size.")
                    })?;
                    size = size.checked_add(n).ok_or_else(|| {
                        error("source_invalid_response", "Invalid manifest size.")
                    })?;
                    gguf |= layer.get("mediaType").and_then(Value::as_str)
                        == Some("application/vnd.ollama.image.model");
                }
                Ok(ModelInfo {
                    name: display,
                    source: "ollama",
                    runnable: Some(true),
                    unsupported_reason: None,
                    download_bytes: Some(size),
                    format: gguf.then(|| "gguf".into()),
                    quantization: None,
                    architecture: None,
                    license: None,
                    gated: Some(false),
                    revision: Some(format!("sha256:{:x}", Sha256::digest(&body))),
                    source_url: if name.contains('/') {
                        format!("https://ollama.com/{name}")
                    } else {
                        format!("https://ollama.com/library/{name}")
                    },
                    gguf_files: None,
                })
            }
            ModelId::HuggingFace { owner, repo, quant } => {
                let display = format!(
                    "hf.co/{owner}/{repo}{}",
                    quant.as_ref().map(|q| format!(":{q}")).unwrap_or_default()
                );
                if validate_model_name(&display)? != *id {
                    return Err(invalid());
                }
                let mut url = self
                    .hf_base
                    .join(&format!("/api/models/{owner}/{repo}"))
                    .map_err(|_| invalid())?;
                url.query_pairs_mut().append_pair("blobs", "true");
                let body = self.get(url, None, true).await?;
                let data: Value = serde_json::from_slice(&body)
                    .map_err(|_| error("source_invalid_response", "Invalid model source JSON."))?;
                if !data.is_object() {
                    return Err(error("source_invalid_response", "Invalid model metadata."));
                }
                Ok(hf_info(owner, repo, quant.as_deref(), &data, true))
            }
        }
    }
    pub async fn search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ModelInfo>, ModelSourceError> {
        if query.chars().count() == 0 || query.chars().count() > 100 {
            return Err(error(
                "invalid_model_name",
                "Search query must contain 1 to 100 characters.",
            ));
        }
        let mut url = self
            .hf_base
            .join("/api/models")
            .map_err(|_| error("source_unavailable", "Could not configure model source."))?;
        url.query_pairs_mut()
            .append_pair("search", query)
            .append_pair("filter", "gguf")
            .append_pair("limit", &limit.min(30).to_string())
            .append_pair("full", "true");
        let body = self.get(url, None, true).await?;
        let data: Value = serde_json::from_slice(&body)
            .map_err(|_| error("source_invalid_response", "Invalid model source JSON."))?;
        let items = data
            .as_array()
            .ok_or_else(|| error("source_invalid_response", "Invalid model search response."))?;
        let mut results = Vec::new();
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let candidate = format!("hf.co/{id}");
            if let Ok(ModelId::HuggingFace {
                owner,
                repo,
                quant: None,
            }) = validate_model_name(&candidate)
            {
                results.push(hf_info(&owner, &repo, None, item, false));
            }
        }
        Ok(results)
    }
}
fn truthy(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::String(s) => Some(!s.is_empty()),
        Value::Null => None,
        _ => None,
    }
}
fn hf_info(
    owner: &str,
    repo: &str,
    quant: Option<&str>,
    data: &Value,
    inspected: bool,
) -> ModelInfo {
    let url = format!("https://huggingface.co/{owner}/{repo}");
    let gated = data.get("gated").and_then(truthy);
    let private = data.get("private").and_then(Value::as_bool);
    let files = data
        .get("siblings")
        .and_then(Value::as_array)
        .map(|siblings| {
            siblings
                .iter()
                .filter_map(|s| {
                    let name = s.get("rfilename")?.as_str()?;
                    name.to_ascii_lowercase()
                        .ends_with(".gguf")
                        .then(|| GgufFile {
                            name: name.to_owned(),
                            bytes: s.get("size").and_then(Value::as_u64),
                        })
                })
                .collect::<Vec<_>>()
        });
    let tags = data.get("tags").and_then(Value::as_array);
    let custom = tags
        .map(|t| t.iter().any(|v| v.as_str() == Some("custom_code")))
        .unwrap_or(false)
        || data
            .get("config")
            .and_then(|v| v.get("auto_map"))
            .is_some_and(|v| !v.is_null());
    let selected = files.as_ref().and_then(|f| {
        if let Some(q) = quant {
            f.iter().find(|v| {
                v.name
                    .to_ascii_lowercase()
                    .contains(&q.to_ascii_lowercase())
            })
        } else if f.len() == 1 {
            f.first()
        } else {
            None
        }
    });
    let reason = if gated == Some(true) {
        Some("This repository is gated. Hostify cannot use source credentials yet.".to_owned())
    } else if private == Some(true) {
        Some("This repository is private. Hostify cannot use source credentials yet.".to_owned())
    } else if files.as_ref().is_some_and(Vec::is_empty) {
        Some("This repository has no GGUF file. Ollama cannot run it through Hostify.".to_owned())
    } else if custom {
        Some("This model requires running its own code, which Hostify does not do.".to_owned())
    } else if quant.is_some() && files.is_some() && selected.is_none() {
        Some(format!(
            "No GGUF file matches quantization {}.",
            quant.unwrap_or_default()
        ))
    } else if selected.is_some_and(|f| f.name.to_ascii_lowercase().contains("-00001-of-"))
        || (quant.is_none()
            && files.as_ref().is_some_and(|f| {
                f.iter()
                    .any(|v| v.name.to_ascii_lowercase().contains("-00001-of-"))
            }))
    {
        Some("Multi-part GGUF files are not supported.".to_owned())
    } else {
        None
    };
    let runnable = if reason.is_some() {
        Some(false)
    } else if files.is_some()
        && (inspected
            || (gated.is_some()
                && private.is_some()
                && (tags.is_some() || data.get("config").is_some())))
    {
        Some(true)
    } else {
        None
    };
    let license = data
        .get("cardData")
        .and_then(|v| v.get("license"))
        .and_then(Value::as_str)
        .map(|name| ModelLicense {
            name: name.to_owned(),
            url: url.clone(),
        });
    ModelInfo {
        name: format!(
            "hf.co/{owner}/{repo}{}",
            quant.map(|q| format!(":{q}")).unwrap_or_default()
        ),
        source: "huggingface",
        runnable,
        unsupported_reason: reason,
        download_bytes: selected.and_then(|f| f.bytes),
        format: files
            .as_ref()
            .filter(|f| !f.is_empty())
            .map(|_| "gguf".into()),
        quantization: quant.map(str::to_owned),
        architecture: None,
        license,
        gated,
        revision: data.get("sha").and_then(Value::as_str).map(str::to_owned),
        source_url: url,
        gguf_files: files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    fn server(
        status: &str,
        body: Vec<u8>,
        extra: &str,
    ) -> (Url, mpsc::Receiver<String>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let status = status.to_owned();
        let extra = extra.to_owned();
        let handle = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0u8; 8192];
            let count = socket.read(&mut request).unwrap();
            let _ = tx.send(String::from_utf8_lossy(&request[..count]).into_owned());
            let headers = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
                body.len()
            );
            let _ = socket.write_all(headers.as_bytes());
            let _ = socket.write_all(&body);
        });
        (Url::parse(&format!("http://{addr}")).unwrap(), rx, handle)
    }
    fn client(url: Url) -> SourceClient {
        SourceClient::with_bases(url.clone(), url).unwrap()
    }
    async fn inspect_hf(body: &str, name: &str) -> ModelInfo {
        let (url, _, handle) = server("200 OK", body.as_bytes().to_vec(), "");
        let result = client(url)
            .inspect(&validate_model_name(name).unwrap())
            .await
            .unwrap();
        handle.join().unwrap();
        result
    }
    #[test]
    fn model_source_identifiers() {
        for name in [
            "",
            "../../etc/passwd",
            "http://x/y",
            "a b",
            "a\nb",
            "hf.co/../x",
            "HF.CO/a/b",
            "localhost:5000/x",
            "127.0.0.1/x",
            "evil.com/x",
            "[::1]/x",
            "x\\y",
            "-foo",
            ".foo",
            "foo@bar",
            "foo?x",
            "foo#x",
            "foo%20",
            "a/b/c",
        ] {
            assert!(validate_model_name(name).is_err(), "{name:?}");
        }
        for name in [
            "llama",
            "llama:latest",
            "namespace/model:q4",
            "hf.co/Owner/Repo:Q4_K_M",
            "huggingface.co/Owner/Repo",
        ] {
            assert!(validate_model_name(name).is_ok(), "{name}");
        }
    }
    #[tokio::test]
    async fn model_source_ollama_manifest_and_404() {
        let body = br#"{"config":{"size":12},"layers":[{"size":30,"mediaType":"application/vnd.ollama.image.model"},{"size":7}]}"#.to_vec();
        let (url, rx, handle) = server("200 OK", body.clone(), "");
        let info = client(url)
            .inspect(&validate_model_name("llama").unwrap())
            .await
            .unwrap();
        assert_eq!(info.download_bytes, Some(49));
        assert_eq!(info.format.as_deref(), Some("gguf"));
        assert_eq!(
            info.revision,
            Some(format!("sha256:{:x}", Sha256::digest(&body)))
        );
        let request = rx.recv().unwrap();
        assert!(request.starts_with("GET /v2/library/llama/manifests/latest "));
        assert!(
            request
                .to_lowercase()
                .contains("accept: application/vnd.docker.distribution.manifest.v2+json")
        );
        handle.join().unwrap();
        let (url, _, handle) = server("404 Not Found", vec![], "");
        assert_eq!(
            client(url)
                .inspect(&validate_model_name("llama").unwrap())
                .await
                .unwrap_err()
                .code,
            "model_not_found"
        );
        handle.join().unwrap();
    }
    #[tokio::test]
    async fn model_source_redirect_and_oversize() {
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        other.set_nonblocking(true).unwrap();
        let location = format!(
            "Location: http://{}/target\r\n",
            other.local_addr().unwrap()
        );
        let (url, _, handle) = server("302 Found", vec![], &location);
        assert_eq!(
            client(url)
                .inspect(&validate_model_name("llama").unwrap())
                .await
                .unwrap_err()
                .code,
            "source_unavailable"
        );
        handle.join().unwrap();
        assert_eq!(
            other.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let (url, _, handle) = server("200 OK", vec![b' '; MAX_BODY + 1], "");
        assert_eq!(
            client(url)
                .inspect(&validate_model_name("llama").unwrap())
                .await
                .unwrap_err()
                .code,
            "source_invalid_response"
        );
        handle.join().unwrap();
    }
    #[tokio::test]
    async fn model_source_hf_rules() {
        let base = r#"{"gated":false,"private":false,"tags":[],"sha":"abc","siblings":[{"rfilename":"model-Q4.gguf","size":42},{"rfilename":"model-Q8.gguf","size":99}]}"#;
        let info = inspect_hf(base, "hf.co/Owner/Repo").await;
        assert_eq!(info.runnable, Some(true));
        assert_eq!(info.download_bytes, None);
        assert_eq!(info.gguf_files.unwrap().len(), 2);
        let info = inspect_hf(base, "hf.co/Owner/Repo:q8").await;
        assert_eq!(info.download_bytes, Some(99));
        assert_eq!(
            inspect_hf(base, "hf.co/Owner/Repo:q3").await.runnable,
            Some(false)
        );
        for (body, reason) in [
            (r#"{"gated":true}"#, "gated"),
            (r#"{"private":true}"#, "private"),
            (r#"{"siblings":[]}"#, "no GGUF"),
            (
                r#"{"siblings":[{"rfilename":"x.gguf"}],"tags":["custom_code"]}"#,
                "own code",
            ),
            (
                r#"{"siblings":[{"rfilename":"x-00001-of-00002.gguf"}]}"#,
                "Multi-part",
            ),
        ] {
            let info = inspect_hf(body, "hf.co/a/b").await;
            assert_eq!(info.runnable, Some(false));
            assert!(info.unsupported_reason.unwrap().contains(reason));
        }
    }
    #[tokio::test]
    async fn model_source_malformed_and_search_encoding() {
        let (url, _, handle) = server("200 OK", b"{".to_vec(), "");
        assert_eq!(
            client(url)
                .inspect(&validate_model_name("hf.co/a/b").unwrap())
                .await
                .unwrap_err()
                .code,
            "source_invalid_response"
        );
        handle.join().unwrap();
        let (url, rx, handle) = server("200 OK", br#"[{"id":"a/b"}]"#.to_vec(), "");
        let items = client(url).search("a & b", 50).await.unwrap();
        assert_eq!(items[0].runnable, None);
        assert_eq!(items[0].download_bytes, None);
        let request = rx.recv().unwrap();
        assert!(
            request.starts_with("GET /api/models?search=a+%26+b&filter=gguf&limit=30&full=true ")
        );
        handle.join().unwrap();
    }
}
