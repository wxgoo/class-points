//! 动态端口共享配置（主服务 / 托盘启动器 / 原生大屏共用）。
//!
//! 主服务启动时会探测并从首选端口起顺延选取一个真正可用的端口，
//! 写入 port.txt（纯端口号）与 ip.txt（含完整入口地址）。
//! 其他组件每次需要访问服务时实时读取这两个文件，避免端口漂移导致页面打不开。

use std::path::{Path, PathBuf};

/// 默认首选端口
pub const DEFAULT_PORT: u16 = 3000;
/// 自动顺延探测的端口数量（3000..=3100，与防火墙放行范围一致）
pub const PORT_SCAN_RANGE: u16 = 101;

pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 从安装目录读取服务实际绑定的端口
pub fn read_port_from_dir(dir: &Path) -> Option<u16> {
    if let Ok(s) = std::fs::read_to_string(dir.join("port.txt")) {
        if let Ok(p) = s.trim().parse::<u16>() {
            if p > 0 {
                return Some(p);
            }
        }
    }
    if let Ok(s) = std::fs::read_to_string(dir.join("ip.txt")) {
        for line in s.lines() {
            if let Some(v) = line.trim().strip_prefix("端口:") {
                if let Ok(p) = v.trim().parse::<u16>() {
                    if p > 0 {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

/// 环境变量指定的起始端口
pub fn env_port() -> Option<u16> {
    std::env::var("CLASS_POINTS_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|p| *p > 0)
}

/// 服务当前实际端口：port.txt / ip.txt 优先，其次环境变量，最后默认 3000
pub fn current_port() -> u16 {
    read_port_from_dir(&app_dir())
        .or_else(env_port)
        .unwrap_or(DEFAULT_PORT)
}
