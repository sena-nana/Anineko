//! One-click runtime `libmpv-2.dll` installer via `shinchiro/mpv-winbuild-cmake`
//! GitHub Releases + Windows native `tar.exe` (`libarchive` `.7z` extraction).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use serde::Deserialize;

const MPV_WINBUILD_LATEST_API: &str =
    "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest";

/// Live progress and terminal states for the background `libmpv-2.dll` installer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LibmpvInstallState {
    #[default]
    Idle,
    FetchingRelease,
    Downloading {
        received_bytes: u64,
        total_bytes: Option<u64>,
    },
    Extracting,
    Done(String),
    Failed(String),
}

impl LibmpvInstallState {
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::FetchingRelease | Self::Downloading { .. } | Self::Extracting
        )
    }

    #[must_use]
    pub fn status_label_zh(&self) -> String {
        match self {
            Self::Idle => "未开始".to_owned(),
            Self::FetchingRelease => "正在查询最新播放内核版本…".to_owned(),
            Self::Downloading {
                received_bytes,
                total_bytes: Some(total),
            } if *total > 0 => {
                let pct = (*received_bytes as f64 / *total as f64 * 100.0).clamp(0.0, 100.0);
                format!(
                    "正在下载播放内核… {pct:.0}% ({:.1} / {:.1} MB)",
                    *received_bytes as f64 / (1024.0 * 1024.0),
                    *total as f64 / (1024.0 * 1024.0)
                )
            }
            Self::Downloading { received_bytes, .. } => {
                format!(
                    "正在下载播放内核… {:.1} MB",
                    *received_bytes as f64 / (1024.0 * 1024.0)
                )
            }
            Self::Extracting => "正在解压 libmpv-2.dll…".to_owned(),
            Self::Done(_) => "播放内核安装完成，正在启用…".to_owned(),
            Self::Failed(err) => format!("安装失败：{err}"),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// Minimal GitHub Release asset metadata used for selecting a `libmpv` archive.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

/// Selects the most compatible Windows x86_64 `mpv-dev` archive from a release asset list.
#[must_use]
pub fn select_libmpv_release_asset(assets: &[ReleaseAsset]) -> Option<&ReleaseAsset> {
    let mut candidates: Vec<&ReleaseAsset> = assets
        .iter()
        .filter(|asset| {
            let lower = asset.name.to_ascii_lowercase();
            lower.starts_with("mpv-dev-")
                && lower.ends_with(".7z")
                && lower.contains("x86_64")
                && !lower.contains("aarch64")
                && !lower.contains("i686")
                && !lower.contains("debug")
        })
        .collect();

    // Prefer baseline x86_64 over x86_64-v3 for widest CPU compatibility.
    candidates.sort_by_key(|asset| {
        let lower = asset.name.to_ascii_lowercase();
        let is_v3 = lower.contains("-v3-");
        let is_llvm = lower.contains("llvm");
        (is_v3, is_llvm, asset.name.clone())
    });
    candidates.into_iter().next()
}

/// Spawns a background worker thread that downloads and extracts `libmpv-2.dll`
/// into `runtime_dir`, reporting progress updates on `tx`.
pub fn spawn_libmpv_install(
    runtime_dir: PathBuf,
    proxy_url: Option<String>,
    tx: mpsc::Sender<LibmpvInstallState>,
) {
    std::thread::Builder::new()
        .name("anineko-libmpv-install".into())
        .spawn(move || {
            let result = install_libmpv_blocking(&runtime_dir, proxy_url.as_deref(), &tx);
            if let Err(err) = result {
                let _ = tx.send(LibmpvInstallState::Failed(err));
            }
        })
        .ok();
}

fn install_libmpv_blocking(
    runtime_dir: &Path,
    proxy_url: Option<&str>,
    tx: &mpsc::Sender<LibmpvInstallState>,
) -> Result<(), String> {
    fs::create_dir_all(runtime_dir)
        .map_err(|err| format!("无法创建运行目录 {}：{err}", runtime_dir.display()))?;

    let _ = tx.send(LibmpvInstallState::FetchingRelease);
    let agent = anineko_source::http::build_source_agent_with_proxy(
        Duration::from_secs(12),
        Duration::from_secs(240),
        proxy_url,
    );

    let raw_json = agent
        .get(MPV_WINBUILD_LATEST_API)
        .header("User-Agent", "Anineko/0.1 (Windows)")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| format!("获取 GitHub Release 信息失败：{err}"))?
        .into_body()
        .read_to_string()
        .map_err(|err| format!("读取 GitHub Release 响应失败：{err}"))?;
    let release: GithubRelease = serde_json::from_str(&raw_json)
        .map_err(|err| format!("解析 GitHub Release JSON 失败：{err}"))?;

    let asset = select_libmpv_release_asset(&release.assets)
        .ok_or_else(|| "未在最新版本中找到适用于 x86_64 Windows 的 mpv-dev 安装包".to_owned())?;

    let total_bytes = (asset.size > 0).then_some(asset.size);
    let _ = tx.send(LibmpvInstallState::Downloading {
        received_bytes: 0,
        total_bytes,
    });

    let part_path = runtime_dir.join("libmpv-download.7z.part");
    let archive_path = runtime_dir.join("libmpv-download.7z");
    let _ = fs::remove_file(&part_path);
    let _ = fs::remove_file(&archive_path);

    let mut resp = agent
        .get(&asset.browser_download_url)
        .header("User-Agent", "Anineko/0.1 (Windows)")
        .call()
        .map_err(|err| format!("下载播放内核压缩包失败：{err}"))?;

    let content_len = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or(total_bytes);

    {
        let mut reader = resp.body_mut().as_reader();
        let mut out =
            File::create(&part_path).map_err(|err| format!("创建临时下载文件失败：{err}"))?;
        let mut buf = vec![0_u8; 64 * 1024];
        let mut received: u64 = 0;
        let mut last_reported: u64 = 0;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|err| format!("下载读取中断：{err}"))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])
                .map_err(|err| format!("写入下载文件失败：{err}"))?;
            received = received.saturating_add(n as u64);
            if received.saturating_sub(last_reported) >= 256 * 1024 {
                last_reported = received;
                let _ = tx.send(LibmpvInstallState::Downloading {
                    received_bytes: received,
                    total_bytes: content_len,
                });
            }
        }
        out.flush()
            .map_err(|err| format!("刷新下载缓存失败：{err}"))?;
    }

    fs::rename(&part_path, &archive_path).map_err(|err| format!("重命名下载压缩包失败：{err}"))?;

    let _ = tx.send(LibmpvInstallState::Extracting);
    let extract_res = extract_libmpv_dll_from_archive(&archive_path, runtime_dir);
    let _ = fs::remove_file(&archive_path);
    let _ = fs::remove_file(&part_path);
    let dll_path = extract_res?;

    let _ = tx.send(LibmpvInstallState::Done(
        dll_path.to_string_lossy().into_owned(),
    ));
    Ok(())
}

fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn tar_executable() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(sys_root) = std::env::var_os("SystemRoot") {
            let sys32 = PathBuf::from(sys_root).join("System32").join("tar.exe");
            if sys32.is_file() {
                return sys32;
            }
        }
        PathBuf::from(r"C:\Windows\System32\tar.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("tar")
    }
}

fn extract_libmpv_dll_from_archive(
    archive_path: &Path,
    runtime_dir: &Path,
) -> Result<PathBuf, String> {
    let tar = tar_executable();
    let mut list_cmd = Command::new(&tar);
    configure_hidden_command(&mut list_cmd);
    let list_out = list_cmd
        .arg("-tf")
        .arg(archive_path)
        .output()
        .map_err(|err| format!("调用 tar.exe 列举压缩包内容失败：{err}"))?;
    if !list_out.status.success() {
        let stderr = String::from_utf8_lossy(&list_out.stderr);
        return Err(format!("tar.exe 解析 .7z 压缩包失败：{}", stderr.trim()));
    }

    let listing = String::from_utf8_lossy(&list_out.stdout);
    let target_entry = listing
        .lines()
        .map(str::trim)
        .find(|line| {
            let lower = line.to_ascii_lowercase().replace('\\', "/");
            lower == "libmpv-2.dll" || lower == "./libmpv-2.dll" || lower.ends_with("/libmpv-2.dll")
        })
        .ok_or_else(|| "压缩包内未找到 libmpv-2.dll".to_owned())?
        .to_owned();

    let mut extract_cmd = Command::new(&tar);
    configure_hidden_command(&mut extract_cmd);
    let extract_out = extract_cmd
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(runtime_dir)
        .arg(&target_entry)
        .output()
        .map_err(|err| format!("调用 tar.exe 解压 libmpv-2.dll 失败：{err}"))?;
    if !extract_out.status.success() {
        let stderr = String::from_utf8_lossy(&extract_out.stderr);
        return Err(format!("tar.exe 解压失败：{}", stderr.trim()));
    }

    let final_dll = runtime_dir.join("libmpv-2.dll");
    let extracted_rel = target_entry.trim_start_matches("./").replace('\\', "/");
    let extracted_path = runtime_dir.join(&extracted_rel);
    if extracted_path != final_dll && extracted_path.is_file() {
        if final_dll.exists() {
            let _ = fs::remove_file(&final_dll);
        }
        fs::rename(&extracted_path, &final_dll)
            .map_err(|err| format!("移动 libmpv-2.dll 至目标目录失败：{err}"))?;
        if let Some(first_comp) = Path::new(&extracted_rel).components().next() {
            let nested_root = runtime_dir.join(first_comp.as_os_str());
            if nested_root != final_dll && nested_root.is_dir() {
                let _ = fs::remove_dir_all(&nested_root);
            }
        }
    }

    if !final_dll.is_file() {
        return Err("解压完成但未在目标目录找到 libmpv-2.dll".into());
    }
    Ok(final_dll)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_libmpv_asset_prefers_baseline_x86_64() {
        let assets = vec![
            ReleaseAsset {
                name: "mpv-aarch64-20250101.7z".into(),
                browser_download_url: "https://example.invalid/arm".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "mpv-dev-x86_64-v3-20250101-git-abc.7z".into(),
                browser_download_url: "https://example.invalid/v3".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "mpv-dev-x86_64-20250101-git-abc.7z".into(),
                browser_download_url: "https://example.invalid/base".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "mpv-x86_64-20250101-git-abc.7z".into(),
                browser_download_url: "https://example.invalid/mpv".into(),
                size: 100,
            },
        ];

        let chosen = select_libmpv_release_asset(&assets).expect("asset");
        assert_eq!(chosen.name, "mpv-dev-x86_64-20250101-git-abc.7z");
    }

    #[test]
    fn select_libmpv_asset_skips_debug_and_32bit() {
        let assets = vec![
            ReleaseAsset {
                name: "mpv-dev-i686-20250101.7z".into(),
                browser_download_url: "https://example.invalid/32".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "mpv-dev-x86_64-debug-20250101.7z".into(),
                browser_download_url: "https://example.invalid/dbg".into(),
                size: 100,
            },
        ];
        assert!(select_libmpv_release_asset(&assets).is_none());
    }
}
