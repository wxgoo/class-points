//! Gitee 远程升级：检查最新 Release、下载单文件安装包并静默重装。
//!
//! 使用 Windows 自带 curl.exe（Schannel TLS，自动跟随 Gitee 302 到 foruda.gitee.com），
//! 不引入额外 HTTP 依赖；所有网络调用都在 tokio::task::spawn_blocking 中执行。

use serde::Serialize;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 当前程序版本（与 Cargo.toml version 及 Gitee Release tag vX.Y.Z 对应）
pub const APP_VERSION: &str = "1.0.2";
/// Gitee 公开仓库
pub const GITEE_REPO: &str = "wxgoo/class-points";
const GITEE_API_LATEST: &str = "https://gitee.com/api/v5/repos/wxgoo/class-points/releases/latest";
const GITEE_RELEASES: &str = "https://gitee.com/wxgoo/class-points/releases";
const CACHE_TTL: Duration = Duration::from_secs(180);
const FOOTER_MAGIC: &[u8; 8] = b"CPACKV1!";

#[derive(Clone, Serialize)]
pub struct UpgradeInfo {
    pub ok: bool,
    pub current: String,
    pub latest: String,
    pub need_update: bool,
    pub download_url: String,
    pub release_name: String,
    pub release_url: String,
    pub body: String,
    pub published_at: String,
    pub error: String,
}

impl UpgradeInfo {
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            current: APP_VERSION.to_string(),
            latest: String::new(),
            need_update: false,
            download_url: String::new(),
            release_name: String::new(),
            release_url: GITEE_RELEASES.to_string(),
            body: String::new(),
            published_at: String::new(),
            error: msg.into(),
        }
    }
}

static CACHE: OnceLock<Mutex<Option<(Instant, UpgradeInfo)>>> = OnceLock::new();

fn cache_lock() -> &'static Mutex<Option<(Instant, UpgradeInfo)>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

/// 解析 "v1.0.1" → [1, 0, 1]
fn parse_version(s: &str) -> Vec<u64> {
    let s = s.trim().trim_start_matches(|c| c == 'v' || c == 'V');
    s.split('.')
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

fn version_newer(latest: &str, current: &str) -> bool {
    let a = parse_version(latest);
    let b = parse_version(current);
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn curl_output(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("curl.exe")
        .args(args)
        .output()
        .map_err(|e| format!("无法运行 curl.exe：{}", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "curl 请求失败（code {}）：{}",
            out.status.code().unwrap_or(-1),
            err.trim().lines().last().unwrap_or("")
        ));
    }
    Ok(out.stdout)
}

/// 查询 Gitee 最新 Release（带 3 分钟缓存，force=true 强制刷新）
pub fn check_upgrade(force: bool) -> UpgradeInfo {
    if !force {
        if let Ok(guard) = cache_lock().lock() {
            if let Some((ts, info)) = guard.as_ref() {
                if ts.elapsed() < CACHE_TTL && info.ok {
                    return info.clone();
                }
            }
        }
    }

    let info = match curl_output(&[
        "-fsSL",
        "--connect-timeout",
        "8",
        "--max-time",
        "20",
        GITEE_API_LATEST,
    ]) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(v) => {
                let tag = v
                    .get("tag_name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let latest = tag.trim_start_matches(|c| c == 'v' || c == 'V').to_string();
                let mut download_url = String::new();
                if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
                    let mut fallback = String::new();
                    for a in assets {
                        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
                        let url = a
                            .get("browser_download_url")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        if url.is_empty() || !name.to_lowercase().ends_with(".exe") {
                            continue;
                        }
                        if name.contains("一键安装包") || name.to_lowercase().contains("installer") {
                            download_url = url.to_string();
                            break;
                        }
                        if fallback.is_empty() {
                            fallback = url.to_string();
                        }
                    }
                    if download_url.is_empty() {
                        download_url = fallback;
                    }
                }
                let need_update = !latest.is_empty() && version_newer(&latest, APP_VERSION);
                UpgradeInfo {
                    ok: true,
                    current: APP_VERSION.to_string(),
                    latest: latest.clone(),
                    need_update,
                    download_url,
                    release_name: v
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    release_url: v
                        .get("html_url")
                        .and_then(|x| x.as_str())
                        .unwrap_or(GITEE_RELEASES)
                        .to_string(),
                    body: v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    published_at: v
                        .get("created_at")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    error: String::new(),
                }
            }
            Err(e) => UpgradeInfo::err(format!("解析 Gitee Release 失败：{}", e)),
        },
        Err(e) => UpgradeInfo::err(format!("连接 Gitee 失败：{}", e)),
    };

    if info.ok {
        if let Ok(mut guard) = cache_lock().lock() {
            *guard = Some((Instant::now(), info.clone()));
        }
    }
    info
}

fn is_admin() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

fn upgrade_log(msg: &str) {
    use std::io::Write;
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(std::env::temp_dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("upgrade.log"))
    {
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}

/// 下载 Gitee 最新安装包并启动静默升级；立即返回，不等待安装完成（服务会被重启）
pub fn start_upgrade(info: &UpgradeInfo) -> Result<String, String> {
    if info.download_url.is_empty() {
        return Err("最新 Release 中没有可用的单文件安装包".into());
    }
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .ok_or_else(|| "无法确定安装目录".to_string())?;

    let tmp = std::env::temp_dir().join("ClassPointsUpgrade");
    std::fs::create_dir_all(&tmp).map_err(|e| format!("创建下载目录失败：{}", e))?;
    let exe_path = tmp.join(format!("ClassPoints_Installer_{}.exe", info.latest));

    upgrade_log(&format!(
        "开始升级：当前 {} → 最新 {}，下载 {}",
        APP_VERSION, info.latest, info.download_url
    ));

    // 下载失败时清理残留文件，避免下次误用旧包
    let dl = curl_output(&[
        "-fL",
        "--retry",
        "1",
        "--connect-timeout",
        "15",
        "--max-time",
        "300",
        "-o",
        &exe_path.to_string_lossy(),
        &info.download_url,
    ]);
    if let Err(e) = dl {
        let _ = std::fs::remove_file(&exe_path);
        upgrade_log(&format!("下载失败：{}", e));
        return Err(format!("下载安装包失败：{}", e));
    }

    // 校验是否为有效的自解压安装包（尾部 24 字节含 CPACKV1! 魔数）
    let data = std::fs::read(&exe_path).map_err(|e| format!("读取安装包失败：{}", e))?;
    if data.len() < 1024 * 1024 || data[data.len() - 24..data.len() - 16] != *FOOTER_MAGIC {
        let _ = std::fs::remove_file(&exe_path);
        upgrade_log("下载文件校验失败（不是有效的单文件安装包）");
        return Err("下载的安装包校验失败，请稍后重试或手动前往 Gitee 下载".into());
    }

    // 使用 NSIS 通用静默参数 /S /D=<目录>，installer/setup 均支持
    let dir_arg = format!("/D={}", dir.to_string_lossy());
    let args = ["/S", dir_arg.as_str()];

    let launched = if is_admin() {
        // 服务以 LocalSystem 运行，本身已是管理员，直接启动即可（无需 UAC 弹窗）
        Command::new(&exe_path)
            .args(args)
            .current_dir(&tmp)
            .spawn()
            .map(|_| true)
            .map_err(|e| format!("启动安装程序失败：{}", e))
    } else {
        // 非提权环境（如开发调试）请求 UAC 提权安装
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let params = format!(
            "\"{}\" /S /D=\"{}\"",
            exe_path.to_string_lossy(),
            dir.to_string_lossy()
        );
        let ret = unsafe {
            ShellExecuteW(
                None,
                windows::core::w!("runas"),
                &HSTRING::from(exe_path.to_string_lossy().as_ref()),
                &HSTRING::from(params),
                &HSTRING::from(tmp.to_string_lossy().as_ref()),
                SW_SHOWNORMAL,
            )
        };
        Ok((ret.0 as isize) > 32)
    };

    match launched {
        Ok(true) => {
            upgrade_log(&format!("已启动静默安装：{}", exe_path.display()));
            Ok(format!(
                "已下载 v{} 安装包并启动升级，服务将自动重启，请稍候刷新页面。",
                info.latest
            ))
        }
        Ok(false) => {
            upgrade_log("提权启动安装程序失败");
            Err("无法启动升级程序，请右键安装包以管理员身份运行".into())
        }
        Err(e) => {
            upgrade_log(&format!("启动失败：{}", e));
            Err(e)
        }
    }
}
