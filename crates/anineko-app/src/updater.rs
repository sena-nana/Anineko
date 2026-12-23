//! Checks GitHub Releases for a newer Anineko and downloads its installer.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

const LATEST_RELEASE_API: &str = "https://api.github.com/repos/sena-nana/Anineko/releases/latest";
const USER_AGENT: &str = "Anineko/0.1 (Windows)";
/// Version of the running build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A published release that is newer than the running build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub(crate) url: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(AvailableUpdate),
    Downloading {
        version: String,
        percent: u8,
    },
    /// The verified installer waits on disk.
    Ready {
        version: String,
        installer: PathBuf,
    },
    Failed(String),
}

impl UpdateState {
    #[must_use]
    pub const fn is_busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. })
    }

    #[must_use]
    pub fn status_label_zh(&self) -> String {
        match self {
            Self::Idle => format!("当前版本 {CURRENT_VERSION}"),
            Self::Checking => "正在检查更新…".to_owned(),
            Self::UpToDate => format!("当前版本 {CURRENT_VERSION}，已是最新"),
            Self::Available(update) => {
                format!("当前版本 {CURRENT_VERSION}，可更新到 {}", update.version)
            }
            Self::Downloading { version, percent } => format!("正在下载 {version}… {percent}%"),
            Self::Ready { version, .. } => format!("{version} 已下载，安装时应用会自动重启"),
            Self::Failed(err) => format!("更新失败：{err}"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

fn parse_version(text: &str) -> Option<[u64; 3]> {
    let core = text
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.').map(|part| part.parse().ok());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// The update offered by `release`, if it is newer than `current` and carries an installer whose
/// SHA-256 GitHub published. An installer that cannot be verified is an error, not an update.
fn select_update(release: Release, current: &str) -> Result<Option<AvailableUpdate>, String> {
    let latest = parse_version(&release.tag_name).ok_or("无法识别最新版本号")?;
    if Some(latest) <= parse_version(current) {
        return Ok(None);
    }
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name.ends_with("-setup.exe"))
        .ok_or("最新版本没有提供安装包")?;
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64)
        .ok_or("安装包缺少校验值")?
        .to_ascii_lowercase();
    Ok(Some(AvailableUpdate {
        version: release.tag_name.trim_start_matches('v').to_owned(),
        url: asset.browser_download_url,
        sha256,
        size: asset.size,
    }))
}

fn agent(proxy_url: Option<&str>) -> ureq::Agent {
    anineko_source::http::build_source_agent_with_proxy(
        Duration::from_secs(12),
        Duration::from_secs(600),
        proxy_url,
    )
}

fn check(proxy_url: Option<&str>) -> Result<Option<AvailableUpdate>, String> {
    let response = agent(proxy_url)
        .get(LATEST_RELEASE_API)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call();
    let body = match response {
        Ok(response) => response.into_body().read_to_string(),
        // No release has been published yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(err) => return Err(format!("无法连接 GitHub：{err}")),
    };
    let release = body
        .map_err(|err| err.to_string())
        .and_then(|body| serde_json::from_str(&body).map_err(|err| err.to_string()))
        .map_err(|err| format!("无法读取版本信息：{err}"))?;
    select_update(release, CURRENT_VERSION)
}

/// Copies `reader` to `target` and keeps the file only if its SHA-256 is `sha256`.
fn save_verified(
    mut reader: impl Read,
    target: &Path,
    sha256: &str,
    mut on_progress: impl FnMut(u64),
) -> Result<(), String> {
    let part = target.with_extension("part");
    let mut write =
        |hasher: &mut Sha256, on_progress: &mut dyn FnMut(u64)| -> std::io::Result<()> {
            let mut out = File::create(&part)?;
            let mut buffer = vec![0_u8; 64 * 1024];
            let mut received = 0_u64;
            loop {
                let read = reader.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                out.write_all(&buffer[..read])?;
                hasher.update(&buffer[..read]);
                received += read as u64;
                on_progress(received);
            }
            out.sync_all()
        };
    let mut hasher = Sha256::new();
    let result = write(&mut hasher, &mut on_progress)
        .map_err(|err| format!("下载中断：{err}"))
        .and_then(|()| {
            let actual: String = hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            if actual == sha256 {
                fs::rename(&part, target).map_err(|err| format!("无法保存安装包：{err}"))
            } else {
                Err("安装包校验不通过，已丢弃".to_owned())
            }
        });
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn download(
    update: &AvailableUpdate,
    dir: &Path,
    proxy_url: Option<&str>,
    tx: &mpsc::Sender<UpdateState>,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|err| format!("无法创建下载目录：{err}"))?;
    let installer = dir.join("anineko-setup.exe");
    let mut response = agent(proxy_url)
        .get(&update.url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|err| format!("无法下载安装包：{err}"))?;
    let mut reported = 0_u8;
    let reader = response.body_mut().with_config().limit(u64::MAX).reader();
    save_verified(reader, &installer, &update.sha256, |received| {
        let percent = (received * 100 / update.size.max(1)).min(100) as u8;
        if percent > reported {
            reported = percent;
            let _ = tx.send(UpdateState::Downloading {
                version: update.version.clone(),
                percent,
            });
        }
    })?;
    Ok(installer)
}

fn spawn(
    work: impl FnOnce(&mpsc::Sender<UpdateState>) -> UpdateState + Send + 'static,
) -> mpsc::Receiver<UpdateState> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("anineko-update".into())
        .spawn(move || {
            let last = work(&tx);
            let _ = tx.send(last);
        });
    rx
}

pub(crate) fn spawn_check(proxy_url: Option<String>) -> mpsc::Receiver<UpdateState> {
    spawn(move |_| match check(proxy_url.as_deref()) {
        Ok(Some(update)) => UpdateState::Available(update),
        Ok(None) => UpdateState::UpToDate,
        Err(err) => UpdateState::Failed(err),
    })
}

pub(crate) fn spawn_download(
    update: AvailableUpdate,
    dir: PathBuf,
    proxy_url: Option<String>,
) -> mpsc::Receiver<UpdateState> {
    spawn(
        move |tx| match download(&update, &dir, proxy_url.as_deref(), tx) {
            Ok(installer) => UpdateState::Ready {
                version: update.version,
                installer,
            },
            Err(err) => UpdateState::Failed(err),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, digest: Option<&str>) -> Release {
        Release {
            tag_name: tag.into(),
            assets: vec![Asset {
                name: format!("anineko-{tag}-setup.exe"),
                browser_download_url: "https://example.invalid/setup.exe".into(),
                size: 3,
                digest: digest.map(str::to_owned),
            }],
        }
    }

    #[test]
    fn only_a_newer_verifiable_release_is_offered() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let offered = |tag, digest| select_update(release(tag, digest), "0.9.0");
        assert_eq!(
            offered("v0.10.0", Some(digest.as_str()))
                .unwrap()
                .unwrap()
                .version,
            "0.10.0"
        );
        assert_eq!(offered("v0.9.0", Some(digest.as_str())), Ok(None));
        assert_eq!(offered("v0.8.9", Some(digest.as_str())), Ok(None));
        assert!(offered("v1.0.0", None).is_err());
        assert!(offered("nightly", Some(digest.as_str())).is_err());
    }

    #[test]
    fn a_download_with_the_wrong_hash_is_discarded() {
        let dir = std::env::temp_dir().join(format!("anineko-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("setup.exe");
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(save_verified(&b"abd"[..], &target, abc, |_| {}).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        save_verified(&b"abc"[..], &target, abc, |_| {}).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"abc");
        let _ = fs::remove_dir_all(&dir);
    }
}
