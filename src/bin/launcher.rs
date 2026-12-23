//! 小星星积分榜 —— 系统托盘常驻启动器（纯 Rust，双显示模式）
//!
//! 两种大屏模式（通过托盘菜单随时切换，配置存 display_mode.txt）：
//!   - native（默认）：原生 GDI+ 绘制，无浏览器内核，内存约 31MB，适合 4G 班级电脑
//!   - edge：系统 Edge --app 独立窗口，视觉效果最全，内存约 390MB
//!
//! 行为：
//!   - 双击桌面快捷方式 → 托盘常驻 + 按当前模式打开大屏
//!   - 右上角关闭 / Alt+F4 关闭大屏窗口 → 托盘程序仍在，双击图标可再次唤起
//!   - 托盘右键菜单：打开大屏 / 收起大屏 / 最大化切换 / 切换显示模式 / 积分管理 / 复制局域网地址 / 退出
//!   - 单实例：命名 Mutex，不占用端口；再次双击桌面图标会唤起已运行实例
//!   - 大屏地址固定用 127.0.0.1；手机访问走 ip.txt 里的局域网地址
//!
//! 实际端口实时从 port.txt / ip.txt 读取（服务动态探测），未生成时回退环境变量或 3000
//! 可用环境变量覆盖：CLASS_POINTS_PORT（首选起始端口，默认 3000，占用时自动顺延）

// GUI 子系统：双击快捷方式不再弹出黑色命令行窗口
#![windows_subsystem = "windows"]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use tao::event::Event;
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIconBuilder,
};

#[path = "../port_config.rs"]
mod port_config;

#[cfg(windows)]
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetForegroundWindow, GetWindowTextW, PostMessageW,
            SetForegroundWindow, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
        },
    },
};

/// 写一行到 launcher.log（GUI 程序无控制台，便于排查）
fn log_line(msg: &str) {
    let line = format!(
        "[{}] {}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        msg
    );
    let path = app_dir().join("launcher.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 服务实际端口：优先 port.txt / ip.txt，其次环境变量，最后 3000
fn port() -> u16 {
    port_config::current_port()
}

/// 本机大屏地址：永远走 127.0.0.1，与手机局域网访问互不干扰
fn display_url() -> String {
    format!("http://127.0.0.1:{}/display", port())
}

/// 显示模式：native（默认，省内存）或 edge（视觉全）。配置存 display_mode.txt
#[derive(Clone, Copy, PartialEq, Debug)]
enum DisplayMode {
    Native,
    Edge,
}

fn display_mode() -> DisplayMode {
    let path = app_dir().join("display_mode.txt");
    if let Ok(s) = std::fs::read_to_string(path) {
        if s.trim().eq_ignore_ascii_case("edge") {
            return DisplayMode::Edge;
        }
    }
    DisplayMode::Native
}

fn set_display_mode(mode: DisplayMode) {
    let path = app_dir().join("display_mode.txt");
    let text = match mode {
        DisplayMode::Native => "native",
        DisplayMode::Edge => "edge",
    };
    let _ = std::fs::write(path, text);
    log_line(&format!("显示模式切换为 {}", text));
}

/// 学生积分管理页地址：从服务自动生成的 ip.txt 读取（兼容旧键名「积分兑换:」「扫码页:」）
fn redeem_url() -> String {
    let ip_txt = app_dir().join("ip.txt");
    if let Ok(content) = std::fs::read_to_string(&ip_txt) {
        for line in content.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("积分管理:")
                .or_else(|| line.strip_prefix("积分兑换:"))
                .or_else(|| line.strip_prefix("扫码页:"))
            {
                let v = v.trim();
                if v.starts_with("http://") || v.starts_with("https://") {
                    return v.to_string();
                }
            }
        }
        for line in content.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("局域网IP:") {
                let ip = v.trim();
                if !ip.is_empty() {
                    return format!("http://{}:{}/redeem", ip, port());
                }
            }
        }
    }
    format!("http://127.0.0.1:{}/redeem", port())
}

/// 托盘图标：优先用 app_icon.ico（醒目），失败则用代码画的蓝圆点
fn make_icon() -> Icon {
    let ico = app_dir().join("static").join("app_icon.ico");
    if let Ok(icon) = Icon::from_path(&ico, Some((32, 32))) {
        return icon;
    }
    let (w, h) = (32u32, 32u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let r = (dx * dx + dy * dy).sqrt();
            if r < 13.0 {
                if r < 6.0 {
                    rgba.extend_from_slice(&[255, 255, 255, 255]);
                } else {
                    rgba.extend_from_slice(&[30, 110, 220, 255]);
                }
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Icon::from_rgba(rgba, w, h).expect("创建托盘图标失败")
}

/// 复制文本到系统剪贴板（调用系统自带 clip.exe）
fn copy_to_clipboard(text: &str) {
    if let Ok(mut child) = Command::new("clip").stdin(Stdio::piped()).spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }
}

// 单实例：命名 Mutex，避免固定端口被其他软件占用
#[cfg(windows)]
mod single_instance {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
    use windows::Win32::System::Threading::CreateMutexW;

    pub fn acquire() -> Option<HANDLE> {
        unsafe {
            let name = HSTRING::from("ClassPointsLauncher_SingleInstance_Mutex");
            let h = CreateMutexW(None, true, &name).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(h);
                None
            } else {
                Some(h)
            }
        }
    }
}

#[cfg(not(windows))]
mod single_instance {
    pub fn acquire() -> Option<()> {
        Some(())
    }
}

// ---------- Edge 独立窗口管理 ----------

#[cfg(windows)]
fn find_edge() -> PathBuf {
    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("msedge.exe")
}

/// 预写 Edge 独立 profile 的配置，跳过首次运行的"登录同步/欢迎"弹窗。
/// 只有在 Preferences 不存在时才写（不覆盖用户后续在独立窗口里的设置）。
#[cfg(windows)]
fn prepare_edge_profile(profile: &PathBuf) {
    let default_dir = profile.join("Default");
    if std::fs::create_dir_all(&default_dir).is_err() {
        return;
    }
    let prefs = default_dir.join("Preferences");
    if prefs.exists() {
        return;
    }
    let json = r#"{
  "browser": {
    "has_seen_welcome_page": true,
    "has_seen_default_browser_promo": true,
    "show_home_button": false
  },
  "profile": {
    "exit_type": "Normal",
    "exited_cleanly": true,
    "name": "小星星积分榜"
  },
  "sync": { "requested": false },
  "signin": { "allowed": false },
  "edge": {
    "first_run_finished": true,
    "show_import_on_first_run": false
  }
}"#;
    let _ = std::fs::write(&prefs, json);

    let local_state = profile.join("Local State");
    if !local_state.exists() {
        let state = r#"{
  "browser": { "enabled_labs_experiments": [] },
  "profile": { "last_used": "Default", "info_cache": {
    "Default": { "name": "小星星积分榜", "is_using_default_name": false }
  } }
}"#;
        let _ = std::fs::write(&local_state, state);
    }
    log_line("已初始化 Edge 独立 profile（跳过首次运行弹窗）");
}

/// 枚举顶层窗口，找标题含"小星星积分榜"的大屏窗口
#[cfg(windows)]
fn find_display_window() -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::HWND;
    use std::sync::Mutex;

    static FOUND: Mutex<Option<isize>> = Mutex::new(None);
    unsafe extern "system" fn cb(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n > 0 {
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            // 同时匹配新版（小星星积分榜）与旧版（班级积分榜/班级积分大屏）窗口
            if title.contains("小星星积分榜") || title.contains("班级积分榜") || title.contains("班级积分大屏") {
                *FOUND.lock().unwrap() = Some(hwnd.0 as isize);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    *FOUND.lock().unwrap() = None;
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(0));
    }
    FOUND.lock().unwrap().map(|p| windows::Win32::Foundation::HWND(p as *mut core::ffi::c_void))
}

/// 启动或唤起原生大屏（GDI+，约 31MB）
#[cfg(windows)]
fn open_native_display() {
    if let Some(hwnd) = find_display_window() {
        log_line("找到已有原生大屏窗口，恢复并激活");
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let exe = app_dir().join("native_display.exe");
    if !exe.exists() {
        log_line("警告：native_display.exe 不存在，回退到 Edge 模式");
        open_edge_display();
        return;
    }
    log_line(&format!("启动原生大屏: {}", exe.display()));
    let _ = Command::new(&exe).spawn();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if let Some(hwnd) = find_display_window() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                let _ = SetForegroundWindow(hwnd);
            }
            log_line("原生大屏窗口已就绪");
            return;
        }
    }
    log_line("警告：等待原生大屏窗口超时");
}

/// 按当前模式启动/唤起大屏
#[cfg(windows)]
fn open_display() {
    match display_mode() {
        DisplayMode::Native => open_native_display(),
        DisplayMode::Edge => open_edge_display(),
    }
}

/// 启动或唤起 Edge 大屏独立窗口
#[cfg(windows)]
fn open_edge_display() {
    if let Some(hwnd) = find_display_window() {
        log_line("找到已有大屏窗口，恢复并激活");
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }

    let edge = find_edge();
    let profile = app_dir().join("edge_profile");
    prepare_edge_profile(&profile);
    let url = display_url();
    log_line(&format!("启动 Edge 大屏: {} --app={}", edge.display(), url));

    // 内存优化：实测 4G 班级电脑关键。默认 Edge 约 508MB/7进程，
    // 加下列参数后约 261MB/5进程，省一半。单进程模式(--single-process)会导致
    // Edge 启动失败，不可用，故采用多进程+限制渲染进程的稳妥方案。
    let _ = Command::new(&edge)
        .arg(format!("--app={}", url))
        .arg("--window-size=1920,1080")
        .arg("--window-position=0,0")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-sync")
        .arg("--disable-extensions")
        .arg("--disable-background-networking")
        .arg("--disable-component-update")
        .arg("--disable-default-apps")
        .arg("--renderer-process-limit=1")
        .arg("--js-flags=--max-old-space-size=128")
        .arg("--disable-features=msEdgeSigninSync,msEdgeWelcomePage,msEdgeSidebarV2,msEdgeFRE,msEdgeSyncPromo,Translate,BackForwardCache,MediaRouter,OptimizationHints")
        .arg(format!("--user-data-dir={}", profile.display()))
        .spawn();

    // 等待窗口出现并激活
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if let Some(hwnd) = find_display_window() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                let _ = SetForegroundWindow(hwnd);
            }
            log_line("大屏窗口已就绪");
            return;
        }
    }
    log_line("警告：等待大屏窗口超时");
}

/// 收起（最小化）大屏窗口到任务栏
#[cfg(windows)]
fn minimize_display() {
    if let Some(hwnd) = find_display_window() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        log_line("大屏窗口已最小化");
    }
}

/// 最大化 / 还原切换
#[cfg(windows)]
fn toggle_maximize() {
    if let Some(hwnd) = find_display_window() {
        unsafe {
            let cur = GetForegroundWindow();
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            if cur == hwnd {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }
    }
}

/// 关闭大屏窗口（托盘程序继续运行）
#[cfg(windows)]
fn close_display() {
    if let Some(hwnd) = find_display_window() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        log_line("已关闭大屏窗口（托盘保留）");
    }
}

#[cfg(not(windows))]
fn open_display() {}
#[cfg(not(windows))]
fn minimize_display() {}
#[cfg(not(windows))]
fn toggle_maximize() {}
#[cfg(not(windows))]
fn close_display() {}

enum UserEvent {
    Menu(MenuEvent),
    ShowWindow,
}

fn main() {
    let mode_txt = match display_mode() { DisplayMode::Native => "轻量原生", DisplayMode::Edge => "Edge" };
    log_line(&format!("launcher 启动（显示模式: {}）", mode_txt));

    let _guard = match single_instance::acquire() {
        Some(g) => g,
        None => {
            log_line("检测到已有实例，发送唤起信号后退出");
            let _ = std::fs::write(app_dir().join("show_signal"), b"1");
            return;
        }
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // 后台线程：轮询信号文件，发现"唤起"请求就唤醒事件循环
    let notice_proxy = proxy.clone();
    let signal_path = app_dir().join("show_signal");
    let _ = std::fs::remove_file(&signal_path);
    std::thread::spawn(move || loop {
        if signal_path.exists() {
            let _ = std::fs::remove_file(&signal_path);
            let _ = notice_proxy.send_event(UserEvent::ShowWindow);
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    });

    // 托盘菜单事件转发到事件循环
    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = menu_proxy.send_event(UserEvent::Menu(e));
    })));

    // ---- 托盘菜单 ----
    let menu = Menu::new();
    let i_open = MenuItem::new("打开大屏", true, None);
    let i_hide = MenuItem::new("收起大屏", true, None);
    let i_max = MenuItem::new("最大化 / 还原", true, None);
    let mode_label = match display_mode() {
        DisplayMode::Native => "切换显示模式（当前：轻量原生 → 切到 Edge）",
        DisplayMode::Edge => "切换显示模式（当前：Edge → 切到轻量原生）",
    };
    let i_mode = MenuItem::new(mode_label, true, None);
    let i_qr = MenuItem::new("积分管理", true, None);
    let i_copy = MenuItem::new("复制局域网地址", true, None);
    let i_sep = PredefinedMenuItem::separator();
    let i_quit = MenuItem::new("退出程序", true, None);

    let id_open = i_open.id().clone();
    let id_hide = i_hide.id().clone();
    let id_max = i_max.id().clone();
    let id_mode = i_mode.id().clone();
    let id_qr = i_qr.id().clone();
    let id_copy = i_copy.id().clone();
    let id_quit = i_quit.id().clone();

    let _ = menu.append(&i_open);
    let _ = menu.append(&i_hide);
    let _ = menu.append(&i_max);
    let _ = menu.append(&i_mode);
    let _ = menu.append(&i_qr);
    let _ = menu.append(&i_copy);
    let _ = menu.append(&i_sep);
    let _ = menu.append(&i_quit);

    log_line("创建托盘图标...");
    let _tray = TrayIconBuilder::new()
        .with_icon(make_icon())
        .with_tooltip("小星星积分榜（右键菜单）")
        .with_menu(Box::new(menu))
        .build()
        .expect("创建托盘图标失败");
    log_line("托盘图标已创建");

    // 启动即打开大屏（Edge 独立窗口）
    open_display();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == id_open {
                    open_display();
                } else if e.id == id_hide {
                    minimize_display();
                } else if e.id == id_max {
                    toggle_maximize();
                } else if e.id == id_mode {
                    // 关闭当前大屏 → 切换模式 → 重新打开
                    close_display();
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    let next = match display_mode() {
                        DisplayMode::Native => DisplayMode::Edge,
                        DisplayMode::Edge => DisplayMode::Native,
                    };
                    set_display_mode(next);
                    let new_label = match next {
                        DisplayMode::Native => "切换显示模式（当前：轻量原生 → 切到 Edge）",
                        DisplayMode::Edge => "切换显示模式（当前：Edge → 切到轻量原生）",
                    };
                    i_mode.set_text(new_label);
                    open_display();
                } else if e.id == id_qr {
                    // 积分管理页用默认浏览器打开，大屏窗口不受影响
                    let url = redeem_url();
                    log_line(&format!("打开积分管理: {}", url));
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        const CREATE_NO_WINDOW: u32 = 0x08000000;
                        let _ = Command::new("cmd")
                            .args(["/C", "start", "", &url])
                            .creation_flags(CREATE_NO_WINDOW)
                            .spawn();
                    }
                } else if e.id == id_copy {
                    copy_to_clipboard(&redeem_url());
                } else if e.id == id_quit {
                    close_display();
                    log_line("退出程序");
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::ShowWindow) => {
                log_line("收到唤起信号，打开大屏");
                open_display();
            }
            _ => {}
        }
    });
}
