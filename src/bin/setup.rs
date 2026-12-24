//! 小星星积分榜 —— 安装工具（纯 Rust）
//!
//! 双击 setup.exe 直接安装（可改安装路径），自动 UAC 提权。
//! 卸载请在 Windows「设置 → 应用 → 应用和功能」里选「小星星积分榜」→ 卸载，
//! 卸载入口由本程序安装时写入注册表，调用 setup.exe uninstall（隐藏参数，界面不暴露）。
//!
//! 用法：
//!   setup.exe                      安装（交互询问路径，回车用默认 D:\ClassPoints）
//!   setup.exe /S                   静默安装到默认目录 D:\ClassPoints
//!   setup.exe /S /D=D:\xxx         静默安装到指定目录（NSIS 通用格式）
//!   setup.exe --dir="D:\xxx"       指定目录安装，不询问（兼容旧参数）
//!   setup.exe uninstall            卸载（内部/系统卸载入口调用）
//!   setup.exe uninstall /S         静默卸载，不等待回车
//!
//! 安装内容：
//!   1. 复制 class_points.exe / launcher.exe / native_display.exe / setup.exe / static 到安装目录
//!   2. 建好 static\avatars、static\uploads
//!   3. 放行入站 TCP 3000-3100（动态端口范围，netsh）
//!   4. sc create 注册开机自启服务 + 崩溃 3 秒重启 + 启动服务
//!   5. 桌面创建「小星星积分榜.lnk」指向 launcher.exe
//!   6. 写入注册表卸载信息（Windows 应用列表可见、可卸载）
//!   7. 打印 ip.txt 入口信息
//!
//! 安装目录默认 D:\ClassPoints（避开 C 盘还原卡）；数据库、日志都随程序放安装目录。
//! 卸载时保留学生数据（数据库 / ip.txt / 日志），只删程序文件、服务、快捷方式、注册表项。

use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use windows::core::{GUID, HSTRING, Interface};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    IShellLinkW, CSIDL_DESKTOPDIRECTORY, SHGetFolderPathW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// CLSID_ShellLink = {00021401-0000-0000-C000-000000000046}
const CLSID_SHELL_LINK: GUID = GUID::from_values(
    0x00021401,
    0x0000,
    0x0000,
    [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);
/// SHGFP_TYPE_CURRENT = 0
const SHGFP_TYPE_CURRENT: u32 = 0;

/// 安装目录（可配置，默认 D:\ClassPoints，避开 C 盘还原卡）
const DEFAULT_INSTALL_DIR: &str = r"D:\ClassPoints";
static INSTALL_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 获取当前安装目录
fn install_dir() -> &'static PathBuf {
    INSTALL_DIR.get_or_init(|| PathBuf::from(DEFAULT_INSTALL_DIR))
}

/// 设置安装目录（仅在 main 解析参数时调用一次）
fn set_install_dir(p: PathBuf) {
    let _ = INSTALL_DIR.set(p);
}

const SERVICE_NAME: &str = "ClassPoints";
/// 动态端口探测范围（与 main.rs 的 PORT_SCAN_RANGE 一致）
const PORT_START: u16 = 3000;
const PORT_END: u16 = 3100;
const FW_RULE: &str = "ClassPoints_TCP_3000_3100";
const LEGACY_FW_RULE: &str = "ClassPoints_TCP_3000";
const SHORTCUT_NAME: &str = "小星星积分榜.lnk";
/// Windows「应用和功能」卸载注册表项
const UNINST_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ClassPoints";

/// 静默安装标志（/S、/s、-S、--silent）
static SILENT: AtomicBool = AtomicBool::new(false);

fn is_silent() -> bool {
    SILENT.load(Ordering::Relaxed)
}

fn is_silent_arg(a: &str) -> bool {
    matches!(a, "/S" | "/s" | "-S" | "-s" | "--silent")
}

/// 解析安装目录参数：兼容 NSIS 的 /D=路径 与旧版 --dir=路径
fn parse_dir_arg(args: &[String]) -> Option<PathBuf> {
    for a in args {
        let v = a
            .strip_prefix("--dir=")
            .or_else(|| a.strip_prefix("/D="))
            .or_else(|| a.strip_prefix("/d="))
            .or_else(|| a.strip_prefix("-D="));
        if let Some(v) = v {
            let v = v.trim().trim_matches('"').trim();
            if !v.is_empty() {
                return Some(PathBuf::from(v));
            }
        }
    }
    None
}

/// 静默模式下把关键步骤写入安装目录 install.log，便于无人值守时排查
fn silent_log(msg: &str) {
    if !is_silent() {
        return;
    }
    use std::io::Write;
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(install_dir().join("install.log"))
    {
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}

fn step(msg: &str) {
    println!("\n==> {}", msg);
    silent_log(msg);
}

/// 是否以管理员身份运行
fn is_admin() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

/// 以管理员身份重新运行自身（UAC 弹窗），args 为附加参数
fn relaunch_elevated(extra: &str) -> bool {
    let exe = match env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let params = HSTRING::from(extra);
    let file = HSTRING::from(exe.to_string_lossy().as_ref());
    let ret = unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("runas"),
            &file,
            &params,
            None,
            SW_SHOWNORMAL,
        )
    };
    (ret.0 as isize) > 32
}

/// 递归复制目录
fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// 找到 static 资源目录：优先 setup.exe 同目录，其次上级两级（项目根），最后当前目录
fn find_static_dir(exe_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        exe_dir.join("static"),
        exe_dir.join("..").join("..").join("static"),
        env::current_dir().unwrap_or_default().join("static"),
    ];
    candidates.into_iter().find(|p| p.is_dir())
}

/// 执行外部命令并打印结果，返回是否成功
fn run_cmd(program: &str, args: &[&str], quiet: bool) -> bool {
    if !quiet {
        println!("   $ {} {}", program, args.join(" "));
    }
    match Command::new(program).args(args).output() {
        Ok(out) => {
            let ok = out.status.success();
            if !ok && !quiet {
                let err = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                if !err.trim().is_empty() {
                    println!("     ! {}", err.trim());
                } else if !stdout.trim().is_empty() {
                    println!("     ! {}", stdout.trim());
                }
            }
            ok
        }
        Err(e) => {
            if !quiet {
                println!("     ! 无法运行 {}: {}", program, e);
            }
            false
        }
    }
}

/// 获取桌面绝对路径
fn desktop_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let ok = unsafe {
        SHGetFolderPathW(
            None,
            CSIDL_DESKTOPDIRECTORY as i32,
            None,
            SHGFP_TYPE_CURRENT,
            &mut buf,
        )
    };
    if ok.is_ok() {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..len]);
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    // 兜底：USERPROFILE\Desktop
    env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop"))
}

/// 创建桌面 .lnk 快捷方式（IShellLinkW + IPersistFile）
fn create_shortcut(target: &Path, workdir: &Path, lnk_path: &Path, desc: &str) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&CLSID_SHELL_LINK, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("创建 ShellLink 失败: {}", e))?;
        link.SetPath(&HSTRING::from(target.to_string_lossy().as_ref()))
            .map_err(|e| format!("SetPath 失败: {}", e))?;
        link.SetWorkingDirectory(&HSTRING::from(workdir.to_string_lossy().as_ref()))
            .map_err(|e| format!("SetWorkingDirectory 失败: {}", e))?;
        link.SetIconLocation(&HSTRING::from(target.to_string_lossy().as_ref()), 0)
            .map_err(|e| format!("SetIconLocation 失败: {}", e))?;
        link.SetDescription(&HSTRING::from(desc))
            .map_err(|e| format!("SetDescription 失败: {}", e))?;
        let persist: IPersistFile = link
            .cast()
            .map_err(|e| format!("转 IPersistFile 失败: {}", e))?;
        persist
            .Save(&HSTRING::from(lnk_path.to_string_lossy().as_ref()), true)
            .map_err(|e| format!("保存快捷方式失败: {}", e))?;
    }
    Ok(())
}

/// 写入 Windows 卸载信息，使程序出现在「设置 → 应用 → 应用和功能」中，可点「卸载」
fn register_uninstall_info(dir: &Path, setup_path: &Path) {
    step("注册 Windows 卸载入口（设置 → 应用 → 应用和功能）");
    let icon = dir.join("native_display.exe").to_string_lossy().to_string();
    let location = dir.to_string_lossy().to_string();
    let uninst = format!("\"{}\" uninstall --no-pause", setup_path.to_string_lossy());
    let entries: [(&str, String); 6] = [
        ("DisplayName", "小星星积分榜".to_string()),
        ("DisplayIcon", icon),
        ("DisplayVersion", "1.0.3".to_string()),
        ("Publisher", "ClassPoints".to_string()),
        ("InstallLocation", location),
        ("UninstallString", uninst),
    ];
    let mut ok = true;
    for (name, value) in entries {
        if !run_cmd(
            "reg",
            &["add", UNINST_KEY, "/v", name, "/t", "REG_SZ", "/d", &value, "/f"],
            true,
        ) {
            ok = false;
        }
    }
    for name in ["NoModify", "NoRepair"] {
        if !run_cmd(
            "reg",
            &["add", UNINST_KEY, "/v", name, "/t", "REG_DWORD", "/d", "1", "/f"],
            true,
        ) {
            ok = false;
        }
    }
    if ok {
        println!("   已注册，可在 Windows 设置中卸载");
    } else {
        println!("   ! 卸载信息写入失败（请确认已用管理员权限运行）");
    }
}

/// 删除 Windows 卸载信息
fn unregister_uninstall_info() {
    run_cmd("reg", &["delete", UNINST_KEY, "/f"], true);
}

/// 从注册表读取已安装目录（系统卸载入口调用时恢复路径）
fn registry_install_location() -> Option<String> {
    let out = Command::new("reg")
        .args(["query", UNINST_KEY, "/v", "InstallLocation"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if line.contains("InstallLocation") {
            let mut it = line.split_whitespace();
            let _ = it.next(); // InstallLocation
            let _ = it.next(); // REG_SZ
            let rest: Vec<&str> = it.collect();
            if !rest.is_empty() {
                return Some(rest.join(" "));
            }
        }
    }
    None
}

fn install() {
    let source_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| env::current_dir().unwrap_or_default());
    let install_dir = install_dir().clone();
    let svc_exe = install_dir.join("class_points.exe");
    let launcher_exe = install_dir.join("launcher.exe");
    let native_display_exe = install_dir.join("native_display.exe");
    let setup_exe = install_dir.join("setup.exe");

    step("准备目录");
    let _ = std::fs::create_dir_all(&install_dir);
    let _ = std::fs::create_dir_all(install_dir.join("static").join("avatars"));
    let _ = std::fs::create_dir_all(install_dir.join("static").join("uploads"));

    // 必须先停掉旧服务再替换 exe：Windows 会锁定正在运行的服务文件，
    // 否则 class_points.exe 复制会静默失败，升级后仍跑旧版（端口逻辑不生效）。
    step("清理旧服务");
    run_cmd("sc.exe", &["stop", SERVICE_NAME], true);
    run_cmd("sc.exe", &["delete", SERVICE_NAME], true);
    std::thread::sleep(std::time::Duration::from_secs(1));

    step("复制程序文件");
    let src_svc = source_dir.join("class_points.exe");
    if src_svc.is_file() {
        match std::fs::copy(&src_svc, &svc_exe) {
            Ok(_) => println!("   class_points.exe 已复制"),
            Err(e) => println!("   ! class_points.exe 复制失败（可能被占用）: {}", e),
        }
    } else if !svc_exe.is_file() {
        println!("   ! 找不到 class_points.exe（源: {}），且目标已无旧文件", src_svc.display());
    } else {
        println!("   沿用已有的 class_points.exe");
    }

    let src_launcher = source_dir.join("launcher.exe");
    if src_launcher.is_file() {
        std::fs::copy(&src_launcher, &launcher_exe).map(|_| println!("   launcher.exe 已复制")).ok();
    } else if !launcher_exe.is_file() {
        println!("   ! 找不到 launcher.exe（源: {}）", src_launcher.display());
    } else {
        println!("   沿用已有的 launcher.exe");
    }

    // 原生轻量大屏（默认显示模式依赖它；缺失会回退 Edge）
    let src_native = source_dir.join("native_display.exe");
    if src_native.is_file() {
        match std::fs::copy(&src_native, &native_display_exe) {
            Ok(_) => println!("   native_display.exe 已复制"),
            Err(e) => println!("   ! native_display.exe 复制失败（可能被占用）: {}", e),
        }
    } else if !native_display_exe.is_file() {
        println!("   ! 找不到 native_display.exe（源: {}）", src_native.display());
    } else {
        println!("   沿用已有的 native_display.exe");
    }

    // 把 setup.exe 也放进安装目录：Windows 卸载入口固定调用它，避免源目录被删后无法卸载
    let src_setup = source_dir.join("setup.exe");
    let current_exe = env::current_exe().ok();
    if current_exe.as_deref() != Some(setup_exe.as_path()) {
        if src_setup.is_file() {
            match std::fs::copy(&src_setup, &setup_exe) {
                Ok(_) => println!("   setup.exe 已复制"),
                Err(e) => println!("   ! setup.exe 复制失败: {}", e),
            }
        }
    }

    step("复制 static 资源");
    if let Some(static_src) = find_static_dir(&source_dir) {
        match copy_dir(&static_src, &install_dir.join("static")) {
            Ok(_) => println!("   已从 {} 复制", static_src.display()),
            Err(e) => println!("   ! 复制 static 失败: {}", e),
        }
    } else {
        println!("   ! 未找到 static 目录，跳过（头像需自行放入 static\\avatars）");
    }

    step(&format!("放行入站防火墙 TCP {}-{}（动态端口）", PORT_START, PORT_END));
    // 清理旧版仅放行 3000 的规则，避免升级后动态端口被防火墙拦截
    if run_cmd("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={}", LEGACY_FW_RULE)], true) {
        run_cmd("netsh", &["advfirewall", "firewall", "delete", "rule", &format!("name={}", LEGACY_FW_RULE)], true);
        println!("   已移除旧规则 {}", LEGACY_FW_RULE);
    }
    if run_cmd("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={}", FW_RULE)], true) {
        println!("   规则已存在，跳过");
    } else {
        let added = run_cmd(
            "netsh",
            &[
                "advfirewall", "firewall", "add", "rule",
                &format!("name={}", FW_RULE),
                "dir=in", "action=allow", "protocol=TCP",
                &format!("localport={}-{}", PORT_START, PORT_END),
            ],
            false,
        );
        println!("   {}", if added { "已添加" } else { "添加失败，请检查管理员权限" });
    }

    step("注册开机自启服务");
    let binpath = format!("\"{}\"", svc_exe.to_string_lossy());
    let created = run_cmd(
        "sc.exe",
        &[
            "create", SERVICE_NAME,
            "binPath=", &binpath,
            "start=", "auto",
            "DisplayName=", "Class Points Server",
        ],
        false,
    );
    if !created {
        println!("   ! sc create 失败，请确认已以管理员身份运行");
    } else {
        run_cmd("sc.exe", &["description", SERVICE_NAME, "班级学生积分服务（大屏展示+手机扫码），原生 sc create 部署"], true);
        run_cmd("sc.exe", &["config", SERVICE_NAME, "start=", "auto"], true);
    }

    step("配置崩溃后 3 秒自动重启");
    run_cmd(
        "sc.exe",
        &[
            "failure", SERVICE_NAME, "reset=", "86400",
            "actions=", "restart/3000/restart/3000/restart/3000",
        ],
        false,
    );
    run_cmd("sc.exe", &["failureflag", SERVICE_NAME, "1"], true);

    step("启动服务");
    run_cmd("sc.exe", &["start", SERVICE_NAME], false);
    std::thread::sleep(std::time::Duration::from_secs(2));
    run_cmd("sc.exe", &["query", SERVICE_NAME], false);

    step("创建桌面快捷方式");
    if launcher_exe.is_file() {
        if let Some(desktop) = desktop_dir() {
            let lnk = desktop.join(SHORTCUT_NAME);
            match create_shortcut(&launcher_exe, &install_dir, &lnk, "小星星积分榜（托盘常驻）") {
                Ok(_) => println!("   已创建：{}", lnk.display()),
                Err(e) => println!("   ! {}", e),
            }
        } else {
            println!("   ! 找不到桌面路径，跳过快捷方式");
        }
    } else {
        println!("   ! 未找到 launcher.exe，跳过快捷方式");
    }

    register_uninstall_info(&install_dir, &setup_exe);

    step("读取入口信息 ip.txt");
    let ip_file = install_dir.join("ip.txt");
    match std::fs::read_to_string(&ip_file) {
        Ok(s) => println!("{}", s.trim_end()),
        Err(_) => println!("   ip.txt 尚未生成，请查看 {}\\server.log", install_dir.display()),
    }

    println!("\n安装完成。桌面双击「{}」即可呼出大屏。", SHORTCUT_NAME);
    println!("如需卸载：Windows 设置 → 应用 → 应用和功能 → 小星星积分榜 → 卸载。");
}

fn uninstall() {
    let dir = install_dir().clone();

    step("停止并删除服务");
    run_cmd("sc.exe", &["stop", SERVICE_NAME], true);
    let deleted = run_cmd("sc.exe", &["delete", SERVICE_NAME], false);
    println!("   {}", if deleted { "服务已删除" } else { "服务可能不存在或删除失败" });

    step("删除防火墙规则");
    for rule in [FW_RULE, LEGACY_FW_RULE] {
        run_cmd(
            "netsh",
            &["advfirewall", "firewall", "delete", "rule", &format!("name={}", rule)],
            true,
        );
    }

    step("删除桌面快捷方式（含旧名字，避免残留）");
    if let Some(desktop) = desktop_dir() {
        // 新旧名字都清理：旧版叫「班级积分大屏.lnk」，新版叫「小星星积分榜.lnk」
        for name in [SHORTCUT_NAME, "班级积分大屏.lnk"] {
            let lnk = desktop.join(name);
            if lnk.is_file() {
                match std::fs::remove_file(&lnk) {
                    Ok(_) => println!("   已删除：{}", lnk.display()),
                    Err(e) => println!("   ! 删除失败: {}", e),
                }
            }
        }
    }

    step("删除程序文件（保留学生数据）");
    for name in ["class_points.exe", "launcher.exe", "native_display.exe", "setup.exe"] {
        let p = dir.join(name);
        if p.is_file() {
            match std::fs::remove_file(&p) {
                Ok(_) => println!("   已删除 {}", name),
                Err(e) => println!("   ! 删除 {} 失败（可能正在运行）: {}", name, e),
            }
        }
    }
    for name in ["static", "edge_profile"] {
        let p = dir.join(name);
        if p.is_dir() {
            let _ = std::fs::remove_dir_all(&p);
        }
    }

    step("清除 Windows 卸载信息");
    unregister_uninstall_info();

    println!("\n卸载完成。学生数据已保留在 {}（数据库 / ip.txt / 日志）。", dir.display());
    println!("如需彻底清除，请手动删除该目录。");
}

fn pause() {
    println!("\n按回车键退出...");
    io::stdout().flush().ok();
    let mut buf = String::new();
    let _ = io::stdin().read_line(&mut buf);
}

fn main() {
    let args: Vec<OsString> = env::args_os().collect();
    let arg_str: Vec<String> = args
        .iter()
        .skip(1)
        .map(|s| s.to_string_lossy().to_string())
        .collect();
    let silent = arg_str.iter().any(|a| is_silent_arg(a));
    SILENT.store(silent, Ordering::Relaxed);
    let no_pause = silent || arg_str.iter().any(|a| a == "--no-pause");
    let elevated = arg_str.iter().any(|a| a == "--elevated");
    let is_uninstall = arg_str
        .iter()
        .any(|a| a.eq_ignore_ascii_case("uninstall") || a.eq_ignore_ascii_case("/uninstall"));

    // 解析 /D=路径 或 --dir=路径（安装目录，避开 C 盘还原卡）
    let mut dir_from_arg = false;
    if let Some(d) = parse_dir_arg(&arg_str) {
        set_install_dir(d);
        dir_from_arg = true;
    }

    // 系统卸载入口调用时，从注册表恢复安装目录
    if is_uninstall && !dir_from_arg {
        if let Some(d) = registry_install_location() {
            if !d.trim().is_empty() {
                set_install_dir(PathBuf::from(d.trim()));
            }
        }
    }

    // 双击安装：只问一次路径，回车用默认；静默模式或带 /D=、--dir= 则不询问
    if !is_uninstall && !dir_from_arg && !silent {
        println!("========================================");
        println!("      小星星积分榜  安装程序");
        println!("========================================");
        println!();
        println!("  程序和学生数据会放在同一目录。");
        println!("  建议选 D 盘等非还原分区（C 盘开机还原会导致数据丢失）。");
        println!();
        println!("  默认路径: {}", install_dir().display());
        print!("  直接回车使用默认，或输入其他路径: ");
        io::stdout().flush().ok();
        let mut d = String::new();
        let _ = io::stdin().read_line(&mut d);
        let d = d.trim();
        if !d.is_empty() {
            set_install_dir(PathBuf::from(d));
        }
        println!("  → 将安装到: {}", install_dir().display());
        println!();
    }

    if !elevated && !is_admin() {
        println!("需要管理员权限，正在请求提权...");
        io::stdout().flush().ok();
        // 透传全部原始参数（含 /S、/D=、uninstall），避免静默标志在提权后丢失
        let mut parts: Vec<String> = Vec::new();
        for a in arg_str.iter().skip(1) {
            if a == "--elevated" {
                continue;
            }
            let s = a.trim();
            if s.is_empty() {
                continue;
            }
            parts.push(if s.contains(' ') || s.contains('"') {
                format!("\"{}\"", s.replace('"', "\\\""))
            } else {
                s.to_string()
            });
        }
        if !dir_from_arg {
            parts.push(format!("--dir=\"{}\"", install_dir().to_string_lossy()));
        }
        parts.push("--elevated".to_string());
        if relaunch_elevated(&parts.join(" ")) {
            return;
        }
        println!("提权失败，请右键 setup.exe 选择「以管理员身份运行」。");
        if !no_pause {
            pause();
        }
        return;
    }

    silent_log(&format!(
        "开始{}，目录: {}",
        if is_uninstall { "卸载" } else { "安装" },
        install_dir().display()
    ));
    if is_uninstall {
        uninstall();
    } else {
        install();
    }
    silent_log(if is_uninstall { "卸载完成" } else { "安装完成" });

    if !no_pause {
        pause();
    }
}
