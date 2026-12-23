//! 构建脚本：把 static/app_icon.ico 编译成 Windows 资源并链接到全部五个 exe。
//! 需要 Windows SDK 的 rc.exe（本机 MSVC 工具链已具备）。
//! 若找不到 rc.exe 则跳过，不影响编译。

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    // 优先：环境变量指定的 SDK 版本
    if let Ok(kits) = env::var("WindowsSdkDir") {
        let base = PathBuf::from(kits).join("bin");
        if let Ok(ver) = env::var("WindowsSdkVersion") {
            let ver = ver.trim_end_matches('\\');
            for arch in ["x64", "x86"] {
                let p = base.join(ver).join(arch).join("rc.exe");
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    // 兜底：扫描 Windows Kits 10 的各版本 bin 目录
    let kits_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&kits_root)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort_by(|a, b| b.cmp(a)); // 新版本优先
    for v in versions {
        for arch in ["x64", "x86"] {
            let p = v.join(arch).join("rc.exe");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=static/app_icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    let rc = match find_rc_exe() {
        Some(p) => p,
        None => {
            println!("cargo:warning=未找到 rc.exe，跳过 exe 图标嵌入");
            return;
        }
    };

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let res = out.join("app_icon.res");
    // rc.exe 相对 .rc 所在目录解析图标路径，故把工作目录设为 static
    let static_dir = PathBuf::from("static");

    let status = Command::new(&rc)
        .current_dir(&static_dir)
        .arg("/nologo")
        .arg(format!("/fo{}", res.display()))
        .arg("app_icon.rc")
        .status()
        .expect("运行 rc.exe 失败");

    if !status.success() {
        println!("cargo:warning=rc.exe 编译图标资源失败，跳过图标嵌入");
        return;
    }

    for bin in ["class_points", "launcher", "setup", "native_display", "installer"] {
        println!("cargo:rustc-link-arg-bin={}={}", bin, res.display());
    }
}
