//! authlib-injector points the game's session checks at Ely.by instead of
//! Mojang, so an Ely.by account can join servers and shows its Ely.by skin
//!
//! The jar is fetched from the project's own release manifest, checked against
//! the SHA-256 the manifest lists, and cached under the metadata folder. A
//! cached copy is used as-is for a while and kept when the network is down

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::LauncherResult;
use crate::game::GameError;

const LATEST_URL: &str = "https://authlib-injector.yushi.moe/artifact/latest.json";

/// How long a cached jar is used before the manifest is checked for a newer one
const RECHECK_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

const JAR_NAME: &str = "authlib-injector.jar";
const MANIFEST_NAME: &str = "authlib-injector.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Artifact {
    version: String,
    download_url: String,
    checksums: Checksums,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Checksums {
    sha256: String,
}

/// The `-javaagent` argument that routes the game through `target`, downloading
/// the jar first if there is no good cached copy
#[tracing::instrument(level = "debug", skip(http))]
pub async fn java_agent_argument(http: &reqwest::Client, target: &str) -> LauncherResult<String> {
    let dir = oneclient_common::paths::metadata_dir()?.join("authlib-injector");
    let jar = ensure_jar(http, &dir, LATEST_URL).await?;
    Ok(format!("-javaagent:{}={target}", jar.display()))
}

async fn ensure_jar(
    http: &reqwest::Client,
    dir: &Path,
    latest_url: &str,
) -> LauncherResult<PathBuf> {
    let jar = dir.join(JAR_NAME);
    let manifest = dir.join(MANIFEST_NAME);
    let cached = cached_artifact(&jar, &manifest).await;

    if let Some(artifact) = &cached
        && !is_stale(&manifest)
    {
        tracing::debug!(version = %artifact.version, "using cached authlib-injector");
        return Ok(jar);
    }

    match download_latest(http, dir, latest_url, cached.as_ref()).await {
        Ok(()) => Ok(jar),
        Err(err) if cached.is_some() => {
            tracing::warn!("couldn't update authlib-injector, keeping the cached copy: {err}");
            Ok(jar)
        }
        Err(err) => Err(GameError::AuthlibInjector(err).into()),
    }
}

/// The saved manifest, if the jar beside it still matches its checksum
async fn cached_artifact(jar: &Path, manifest: &Path) -> Option<Artifact> {
    let artifact: Artifact = polyio::read_json(manifest).await.ok()?;
    let bytes = polyio::read(jar).await.ok()?;
    sha256_matches(&bytes, &artifact.checksums.sha256).then_some(artifact)
}

fn is_stale(manifest: &Path) -> bool {
    std::fs::metadata(manifest)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_none_or(|age| age > RECHECK_AFTER)
}

async fn download_latest(
    http: &reqwest::Client,
    dir: &Path,
    latest_url: &str,
    cached: Option<&Artifact>,
) -> Result<(), String> {
    let latest: Artifact = http
        .get(latest_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|err| oneclient_net::error_chain(&err))?
        .json()
        .await
        .map_err(|err| format!("unexpected release manifest: {err}"))?;

    polyio::create_dir_all(dir)
        .await
        .map_err(|err| err.to_string())?;

    if cached.is_some_and(|cached| cached.checksums.sha256 == latest.checksums.sha256) {
        // Same build, only the manifest's timestamp needs renewing
        return write_manifest(dir, &latest).await;
    }

    tracing::info!(version = %latest.version, "downloading authlib-injector");
    let bytes = http
        .get(&latest.download_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|err| oneclient_net::error_chain(&err))?
        .bytes()
        .await
        .map_err(|err| oneclient_net::error_chain(&err))?;

    if !sha256_matches(&bytes, &latest.checksums.sha256) {
        return Err(format!(
            "authlib-injector {} didn't match its published checksum",
            latest.version
        ));
    }

    polyio::write_atomic(dir.join(JAR_NAME), &bytes)
        .await
        .map_err(|err| err.to_string())?;
    write_manifest(dir, &latest).await
}

async fn write_manifest(dir: &Path, artifact: &Artifact) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(artifact).map_err(|err| err.to_string())?;
    polyio::write_atomic(dir.join(MANIFEST_NAME), json)
        .await
        .map_err(|err| err.to_string())
}

fn sha256_matches(bytes: &[u8], expected: &str) -> bool {
    polyio::to_hex(&Sha256::digest(bytes)).eq_ignore_ascii_case(expected.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves `latest.json` and the jar it names, counting the jar downloads
    async fn fake_release(
        jar: &'static [u8],
        sha256: String,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let downloads = std::sync::Arc::new(AtomicUsize::new(0));
        let manifest = format!(
            r#"{{"build_number":1,"version":"1.2.5","download_url":"{base}/jar","checksums":{{"sha256":"{sha256}"}}}}"#
        );
        let counter = downloads.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 2048];
                let n = socket.read(&mut buf).await.unwrap();
                let request = String::from_utf8_lossy(&buf[..n]);
                let body: Vec<u8> = if request.starts_with("GET /jar") {
                    counter.fetch_add(1, Ordering::SeqCst);
                    jar.to_vec()
                } else {
                    manifest.clone().into_bytes()
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            }
        });
        (base, downloads)
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        polyio::to_hex(&Sha256::digest(bytes))
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oc-authlib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[tokio::test]
    async fn downloads_once_then_uses_the_cache() {
        use std::sync::atomic::Ordering;

        let jar: &'static [u8] = b"fake agent jar";
        let (base, downloads) = fake_release(jar, sha256_hex(jar)).await;
        let dir = scratch_dir("cache");
        let http = reqwest::Client::new();

        let path = ensure_jar(&http, &dir, &format!("{base}/latest.json"))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), jar);
        ensure_jar(&http, &dir, &format!("{base}/latest.json"))
            .await
            .unwrap();
        assert_eq!(downloads.load(Ordering::SeqCst), 1);

        // Offline with a good cache still launches
        let path = ensure_jar(&http, &dir, "http://127.0.0.1:1/latest.json")
            .await
            .unwrap();
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_jar_that_fails_its_checksum_is_refused() {
        let (base, _) = fake_release(b"tampered", sha256_hex(b"original")).await;
        let dir = scratch_dir("tampered");

        let result = ensure_jar(
            &reqwest::Client::new(),
            &dir,
            &format!("{base}/latest.json"),
        )
        .await;
        assert!(result.is_err());
        assert!(!dir.join(JAR_NAME).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_corrupted_cache_is_downloaded_again() {
        let jar: &'static [u8] = b"fake agent jar";
        let (base, downloads) = fake_release(jar, sha256_hex(jar)).await;
        let dir = scratch_dir("corrupt");
        let http = reqwest::Client::new();
        let url = format!("{base}/latest.json");

        ensure_jar(&http, &dir, &url).await.unwrap();
        std::fs::write(dir.join(JAR_NAME), b"broken").unwrap();
        let path = ensure_jar(&http, &dir, &url).await.unwrap();

        assert_eq!(std::fs::read(path).unwrap(), jar);
        assert_eq!(downloads.load(std::sync::atomic::Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
