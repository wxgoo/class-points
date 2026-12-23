//! 原生轻量大屏 —— 纯 Win32 窗口 + GDI+ 绘图 + std::net 手写 HTTP
//! 不依赖任何浏览器内核（无 Edge / WebView2），内存约 30-60MB。
//!
//! 从本机服务拉取学生数据，用系统 GDI+ 绘制积分榜卡片（渐变背景、圆角卡片、
//! 圆形头像、分数、宠物、排名），每 2 秒刷新。全屏显示，Esc 退出。

#![cfg(windows)]
// GUI 子系统：启动时不弹出黑色命令行窗口
#![windows_subsystem = "windows"]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::GdiPlus::{
    GdipAddPathArc, GdipCreateFont, GdipCreateFontFamilyFromName,
    GdipCreateFromHDC, GdipCreateLineBrushFromRect, GdipCreatePath, GdipCreateSolidFill,
    GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeletePath, GdipDeleteStringFormat, GdipDisposeImage, GdipDrawImageRectRectI,
    GdipDrawString, GdipFillPath, GdipFillRectangle, GdipGetImageHeight,
    GdipGetImageWidth, GdipLoadImageFromFile, GdipResetClip, GdipSetClipPath,
    GdipSetSmoothingMode, GdipSetStringFormatAlign,
    GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, GdiplusShutdown, GdiplusStartup,
    CombineModeReplace, FillModeAlternate, GdiplusStartupInput, GpBrush, GpFont, GpFontFamily, GpGraphics, GpImage,
    GpLineGradient, GpPath, GpStringFormat, LinearGradientModeVertical, RectF, SmoothingModeAntiAlias,
    Status, StringAlignmentCenter, StringFormatFlagsNoWrap, TextRenderingHintAntiAliasGridFit,
    UnitPixel, WrapModeTile,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, InvalidateRect, SelectObject, SRCCOPY, HDC, HGDIOBJ,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, SetLastError};

#[path = "../port_config.rs"]
mod port_config;

/// 写日志到 native_display.log（GUI 程序无控制台，便于排查）
fn log_line(msg: &str) {
    let line = format!(
        "[{}] {}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        msg
    );
    let path = app_dir().join("native_display.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, GetWindowLongPtrW,
    LoadCursorW, LoadIconW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, IDC_ARROW, MSG, SW_MAXIMIZE,
    WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

// ---------------- 数据 ----------------

#[derive(Clone, Default)]
struct Pet {
    pet_type: String,
    level: i32,
    next_threshold: i32,
}

#[derive(Clone, Default)]
struct Student {
    name: String,
    student_no: String,
    group_name: String,
    points: i32,
    available_points: i32,
    avatar_url: String,
    rank_title: String,
    pet: Pet,
}

#[derive(Default)]
struct BoardData {
    class_name: String,
    students: Vec<Student>,
}

/// 服务实际端口：优先 port.txt / ip.txt，其次环境变量，最后 3000
fn port() -> u16 {
    port_config::current_port()
}

/// 手写极简 HTTP GET（Connection: close），返回响应 body
fn http_get(path: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port())).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        path
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b)?;
    Some(body.to_string())
}

/// 极简 JSON 字符串取值（避免引入 serde 依赖；字段为本程序已知格式）
fn json_str(obj: &str, key: &str) -> String {
    let needle = format!("\"{}\"", key);
    let mut rest = match obj.find(&needle) {
        Some(i) => &obj[i + needle.len()..],
        None => return String::new(),
    };
    // 跳过冒号和空白
    if let Some(p) = rest.find(':') {
        rest = &rest[p + 1..];
    }
    let rest = rest.trim_start();
    if !rest.starts_with('"') {
        return String::new();
    }
    let mut out = String::new();
    let mut esc = false;
    for c in rest[1..].chars() {
        if esc {
            out.push(match c {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

fn json_i32(obj: &str, key: &str) -> i32 {
    let needle = format!("\"{}\"", key);
    let mut rest = match obj.find(&needle) {
        Some(i) => &obj[i + needle.len()..],
        None => return 0,
    };
    if let Some(p) = rest.find(':') {
        rest = &rest[p + 1..];
    }
    let rest = rest.trim_start();
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    num.parse().unwrap_or(0)
}

fn json_f32(obj: &str, key: &str) -> f32 {
    let needle = format!("\"{}\"", key);
    let mut rest = match obj.find(&needle) {
        Some(i) => &obj[i + needle.len()..],
        None => return 0.0,
    };
    if let Some(p) = rest.find(':') {
        rest = &rest[p + 1..];
    }
    let rest = rest.trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.')
        .collect();
    num.parse().unwrap_or(0.0)
}

/// 从 JSON 数组里切出每个对象（按大括号配对，忽略 svg 字符串内的括号）
fn split_objects(arr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = arr.as_bytes();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    start = i;
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    out.push(arr[start..=i].to_string());
                }
            }
            _ => {}
        }
    }
    out
}

fn fetch_data() -> BoardData {
    let mut data = BoardData {
        class_name: "小星星积分榜".to_string(),
        students: Vec::new(),
    };

    if let Some(body) = http_get("/api/settings") {
        let name = json_str(&body, "class_name");
        if !name.is_empty() && name != "班级积分" {
            data.class_name = format!("{} 积分榜", name);
        }
    }

    if let Some(body) = http_get("/api/students") {
        for obj in split_objects(&body) {
            // pet 子对象
            let pet_obj = if let Some(p) = obj.find("\"pet\"") {
                &obj[p..]
            } else {
                ""
            };
            let pet = Pet {
                pet_type: json_str(pet_obj, "pet_type"),
                level: json_i32(pet_obj, "level"),
                next_threshold: json_i32(pet_obj, "next_threshold"),
            };
            data.students.push(Student {
                name: json_str(&obj, "name"),
                student_no: json_str(&obj, "student_no"),
                group_name: json_str(&obj, "group_name"),
                points: json_i32(&obj, "points"),
                available_points: json_i32(&obj, "available_points"),
                avatar_url: json_str(&obj, "avatar_url"),
                rank_title: json_str(&obj, "rank_title"),
                pet,
            });
        }
    }
    data.students.sort_by(|a, b| b.points.cmp(&a.points));

    // 测试模式：环境变量 CLASS_DISPLAY_TEST_N=40 时复制学生到指定人数，验证多人布局
    if let Ok(n) = std::env::var("CLASS_DISPLAY_TEST_N") {
        if let Ok(target) = n.parse::<usize>() {
            if target > data.students.len() && !data.students.is_empty() {
                let base = data.students.clone();
                let names: Vec<String> = base.iter().map(|s| s.name.clone()).collect();
                while data.students.len() < target {
                    let i = data.students.len();
                    let mut s = base[i % base.len()].clone();
                    s.name = format!("{}·{}", names[i % names.len()], i / base.len() + 1);
                    s.points = (s.points - i as i32 * 1).max(0);
                    data.students.push(s);
                }
            }
        }
    }
    data
}

// ---------------- GDI+ 绘图 ----------------

fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// 宠物图标：用中文单字（微软雅黑支持），避免 emoji 显示成方框
fn pet_emoji(t: &str) -> &'static str {
    match t {
        "cat" => "猫",
        "dog" => "狗",
        "dino" => "龙",
        "unicorn" => "独角兽",
        "penguin" => "企鹅",
        "panda" => "熊猫",
        _ => "宠",
    }
}

/// 去掉服务端段位字段里的 emoji（如 🥉 / ✨），只保留中文，避免方框
fn clean_rank_title(s: &str) -> String {
    s.chars()
        .filter(|c| {
            let u = *c as u32;
            // 保留常见 CJK/ASCII/标点，过滤 emoji 区段（U+1F000 以上及 U+2600-27BF）
            !((u >= 0x1F000) || (0x2600..=0x27BF).contains(&u) || u == 0xFE0F)
        })
        .collect::<String>()
        .trim()
        .to_string()
}

struct Painter {
    g: *mut GpGraphics,
    family: *mut GpFontFamily,
    font_cache: Vec<(i32, bool, *mut GpFont)>,
    layout: *mut GpStringFormat,
    center: *mut GpStringFormat,
    avatar_cache: Vec<(String, *mut GpImage)>,
}

impl Painter {
    /// 只创建字体/StringFormat 等可复用资源；Graphics 每帧从内存 HDC 创建（双缓冲）
    unsafe fn new() -> Option<Self> {
        let mut family: *mut GpFontFamily = null_mut();
        GdipCreateFontFamilyFromName(w!("Microsoft YaHei"), null_mut(), &mut family);
        if family.is_null() {
            GdipCreateFontFamilyFromName(w!("SimHei"), null_mut(), &mut family);
        }
        if family.is_null() {
            GdipCreateFontFamilyFromName(w!("Arial"), null_mut(), &mut family);
        }

        let mut layout: *mut GpStringFormat = null_mut();
        GdipCreateStringFormat(0, 0, &mut layout);
        let mut center: *mut GpStringFormat = null_mut();
        GdipCreateStringFormat(StringFormatFlagsNoWrap.0, 0, &mut center);
        GdipSetStringFormatAlign(center, StringAlignmentCenter);
        GdipSetStringFormatLineAlign(center, StringAlignmentCenter);

        Some(Self {
            g: null_mut(),
            family,
            font_cache: Vec::new(),
            layout,
            center,
            avatar_cache: Vec::new(),
        })
    }

    /// 绑定一帧的内存 HDC 到 Graphics
    unsafe fn begin_frame(&mut self, hdc: HDC) {
        let mut g: *mut GpGraphics = null_mut();
        if GdipCreateFromHDC(hdc, &mut g) == Status(0) {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            self.g = g;
        }
    }

    unsafe fn end_frame(&mut self) {
        if !self.g.is_null() {
            GdipDeleteGraphics(self.g);
            self.g = null_mut();
        }
    }

    unsafe fn font(&mut self, size: i32, bold: bool) -> *mut GpFont {
        if let Some((_, _, f)) = self.font_cache.iter().find(|(s, b, _)| *s == size && *b == bold) {
            return *f;
        }
        let mut font: *mut GpFont = null_mut();
        let style = if bold { 1 } else { 0 };
        GdipCreateFont(self.family, size as f32, style, UnitPixel, &mut font);
        self.font_cache.push((size, bold, font));
        font
    }

    unsafe fn text(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, size: i32, color: u32, bold: bool, center: bool) {
        let font = self.font(size, bold);
        let mut brush: *mut windows::Win32::Graphics::GdiPlus::GpSolidFill = null_mut();
        GdipCreateSolidFill(color, &mut brush);
        let mut rf = RectF { X: x, Y: y, Width: w, Height: h };
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        wide.push(0);
        let fmt = if center { self.center } else { self.layout };
        let pw = windows::core::PCWSTR(wide.as_ptr());
        GdipDrawString(self.g, pw, (wide.len() - 1) as i32, font, &rf, fmt, brush as *mut GpBrush);
        GdipDeleteBrush(brush as *mut GpBrush);
    }

    unsafe fn rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, 2.0 * r, 2.0 * r, 180.0, 90.0);
        GdipAddPathArc(path, x + w - 2.0 * r, y, 2.0 * r, 2.0 * r, 270.0, 90.0);
        GdipAddPathArc(path, x + w - 2.0 * r, y + h - 2.0 * r, 2.0 * r, 2.0 * r, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - 2.0 * r, 2.0 * r, 2.0 * r, 90.0, 90.0);
        let mut brush: *mut windows::Win32::Graphics::GdiPlus::GpSolidFill = null_mut();
        GdipCreateSolidFill(color, &mut brush);
        GdipFillPath(self.g, brush as *mut GpBrush, path);
        GdipDeleteBrush(brush as *mut GpBrush);
        GdipDeletePath(path);
    }

    unsafe fn circle_image(&mut self, url: &str, cx: f32, cy: f32, radius: f32) {
        let img = self.load_avatar(url);
        if img.is_null() {
            return;
        }
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, cx - radius, cy - radius, radius * 2.0, radius * 2.0, 0.0, 360.0);
        GdipSetClipPath(self.g, path, CombineModeReplace);
        let mut iw = 0u32;
        let mut ih = 0u32;
        GdipGetImageWidth(img, &mut iw);
        GdipGetImageHeight(img, &mut ih);
        GdipDrawImageRectRectI(
            self.g, img,
            (cx - radius) as i32, (cy - radius) as i32, (radius * 2.0) as i32, (radius * 2.0) as i32,
            0, 0, iw as i32, ih as i32, UnitPixel, null_mut(), 0, null_mut(),
        );
        GdipResetClip(self.g);
        GdipDeletePath(path);
    }

    unsafe fn load_avatar(&mut self, url: &str) -> *mut GpImage {
        if let Some((_, img)) = self.avatar_cache.iter().find(|(u, _)| u == url) {
            return *img;
        }
        // 默认头像
        let fallback = "/static/avatars/default.png";
        let local = local_path(if url.is_empty() { fallback } else { url });
        let mut img: *mut GpImage = null_mut();
        let h = HSTRING::from(local.to_string_lossy().as_ref());
        if GdipLoadImageFromFile(&h, &mut img) != Status(0) || img.is_null() {
            let h2 = HSTRING::from(local_path(fallback).to_string_lossy().as_ref());
            GdipLoadImageFromFile(&h2, &mut img);
        }
        self.avatar_cache.push((url.to_string(), img));
        img
    }

    unsafe fn drop(&mut self) {
        for (_, _, f) in &self.font_cache {
            GdipDeleteFont(*f);
        }
        for (_, img) in &self.avatar_cache {
            if !img.is_null() {
                GdipDisposeImage(*img);
            }
        }
        GdipDeleteStringFormat(self.layout);
        GdipDeleteStringFormat(self.center);
        if !self.family.is_null() {
            GdipDeleteFontFamily(self.family);
        }
        GdipDeleteGraphics(self.g);
    }
}

fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn local_path(url: &str) -> PathBuf {
    let rel = url.trim_start_matches('/');
    app_dir().join(rel)
}

/// 绘制整屏
unsafe fn paint(p: &mut Painter, w: i32, h: i32, data: &BoardData) {
    // 背景渐变（暖色糖果风）
    let mut rectf = RectF { X: 0.0, Y: 0.0, Width: w as f32, Height: h as f32 };
    let mut bg: *mut GpLineGradient = null_mut();
    GdipCreateLineBrushFromRect(
        &rectf,
        argb(255, 255, 248, 230),
        argb(255, 255, 214, 200),
        LinearGradientModeVertical,
        WrapModeTile,
        &mut bg,
    );
    if !bg.is_null() {
        GdipFillRectangle(p.g, bg as *mut GpBrush, 0.0, 0.0, w as f32, h as f32);
        GdipDeleteBrush(bg as *mut GpBrush);
    }

    let wf = w as f32;
    let hf = h as f32;

    // 标题栏
    let mut header: *mut GpLineGradient = null_mut();
    let hrect = RectF { X: 0.0, Y: 0.0, Width: wf, Height: 96.0 };
    GdipCreateLineBrushFromRect(
        &hrect,
        argb(255, 255, 170, 90),
        argb(255, 255, 130, 70),
        LinearGradientModeVertical,
        WrapModeTile,
        &mut header,
    );
    if !header.is_null() {
        GdipFillRectangle(p.g, header as *mut GpBrush, 0.0, 0.0, wf, 96.0);
        GdipDeleteBrush(header as *mut GpBrush);
    }
    p.text("★", 24.0, 18.0, 50.0, 60.0, 40, argb(255, 255, 255, 255), true, false);
    p.text(&data.class_name, 80.0, 14.0, wf - 160.0, 68.0, 38, argb(255, 255, 255, 255), true, true);

    // 卡片网格：完全自适应（列数按窗口宽度，行数按学生数，支持 6~50+ 人）
    let mut students: Vec<_> = data.students.iter().collect();
    students.sort_by(|a, b| b.points.cmp(&a.points));
    let n = students.len().max(1);

    let top = 116.0f32;
    let bottom = 20.0f32;
    let gap = 14.0f32;
    let avail_w = wf - gap;
    let avail_h = hf - top - bottom;

    // 枚举列数，选让卡片最接近"宽:高≈1.3"的方案（人少卡片大、人多自动多行），
    // 同时保证卡片宽度不低于 150px、行数不超过能放下的范围
    let mut best_cols = 1usize;
    let mut best_score = f32::MAX;
    for c in 1..=n {
        let r = (n + c - 1) / c;
        let cw = (avail_w - gap * c as f32) / c as f32;
        let ch = (avail_h - gap * (r as f32 - 1.0)) / r as f32;
        if cw < 150.0 || ch < 120.0 {
            continue;
        }
        let ratio = cw / ch;
        // 目标比例约 1.3，偏离越大分数越高；轻微惩罚过多列（卡片太小）
        let score = (ratio - 1.3).abs() + (c as f32 / n as f32) * 0.05;
        if score < best_score {
            best_score = score;
            best_cols = c;
        }
    }
    let cols = best_cols;
    let rows = (n + cols - 1) / cols;

    let card_w = (avail_w - gap * cols as f32) / cols as f32;
    let card_h = (avail_h - gap * (rows as f32 - 1.0)) / rows as f32;

    // 卡片够高用完整布局，学生多/卡片矮时用紧凑布局（只显示核心信息）
    let full = card_h >= 250.0;

    for (i, s) in students.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let x = gap + col as f32 * (card_w + gap);
        let y = top + row as f32 * (card_h + gap);

        let rank = i + 1;
        let card_color = if rank == 1 {
            argb(255, 255, 245, 210)
        } else {
            argb(245, 255, 255, 255)
        };
        p.rounded_rect(x, y, card_w, card_h, 18.0, card_color);

        let badge_color = match rank {
            1 => argb(255, 240, 170, 30),
            2 => argb(255, 170, 180, 190),
            3 => argb(255, 205, 140, 90),
            _ => argb(255, 150, 190, 230),
        };

        if full {
            // 完整布局：所有元素按卡片宽高比例排布，卡片多大都自适应
            let bw = card_w;
            let bh = card_h;

            // 排名徽章（左上）
            let badge_w = bw * 0.16;
            let badge_h = bh * 0.13;
            let badge_fs = ((bh * 0.085).max(12.0) as i32).min(30);
            p.rounded_rect(x + bw * 0.04, y + bh * 0.04, badge_w, badge_h, badge_h * 0.3, badge_color);
            p.text(&format!("{}", rank), x + bw * 0.04, y + bh * 0.04, badge_w, badge_h,
                   badge_fs, argb(255, 255, 255, 255), true, true);

            // 头像（中上）
            let avatar_r = (bh * 0.16).min(bw * 0.16).max(18.0);
            let avatar_cx = x + bw / 2.0;
            let avatar_cy = y + bh * 0.34;
            p.circle_image(&s.avatar_url, avatar_cx, avatar_cy, avatar_r);

            // 姓名
            p.text(&s.name, x + bw * 0.03, y + bh * 0.50, bw * 0.94, bh * 0.13,
                   ((bh * 0.095).max(13.0) as i32).min(34), argb(255, 60, 60, 70), true, true);
            // 学号 · 分组
            let sub = format!("{} · {}", s.student_no, s.group_name);
            p.text(&sub, x + bw * 0.03, y + bh * 0.62, bw * 0.94, bh * 0.09,
                   ((bh * 0.06).max(10.0) as i32).min(20), argb(255, 130, 130, 140), false, true);

            // 分数（大号）
            let points_color = if rank == 1 { argb(255, 230, 90, 40) } else { argb(255, 60, 110, 200) };
            p.text(&format!("{}", s.points), x + bw * 0.03, y + bh * 0.68, bw * 0.94, bh * 0.18,
                   ((bh * 0.18).max(20.0) as i32).min(60), points_color, true, true);

            // 宠物 + 等级
            let pet_line = format!("{} Lv.{}", pet_emoji(&s.pet.pet_type), s.pet.level);
            p.text(&pet_line, x + bw * 0.03, y + bh * 0.855, bw * 0.5, bh * 0.065,
                   ((bh * 0.06).max(10.0) as i32).min(20), argb(255, 90, 140, 90), false, false);

            // 进度条（右下）
            let bar_x = x + bw * 0.52;
            let bar_y = y + bh * 0.87;
            let bar_w = bw * 0.44;
            let bar_h = bh * 0.03;
            p.rounded_rect(bar_x, bar_y, bar_w, bar_h, bar_h * 0.5, argb(255, 225, 225, 230));
            let next = s.pet.next_threshold.max(1);
            let prog = (s.points.max(0) as f32 / next as f32).min(1.0);
            if prog > 0.0 {
                p.rounded_rect(bar_x, bar_y, bar_w * prog, bar_h, bar_h * 0.5, argb(255, 120, 200, 120));
            }

            // 段位称号（左下）——上移并留足空间，避免贴边被裁
            p.text(&clean_rank_title(&s.rank_title), x + bw * 0.03, y + bh * 0.915, bw * 0.5, bh * 0.055,
                   ((bh * 0.045).max(9.0) as i32).min(15), argb(255, 180, 120, 40), false, false);
        } else {
            // 紧凑布局：按卡片实际尺寸比例排布，只显示核心信息
            let bw = card_w;
            let bh = card_h;

            let badge_w = (bw * 0.24).min(48.0);
            let badge_h = (bh * 0.20).min(32.0);
            p.rounded_rect(x + bw * 0.04, y + bh * 0.04, badge_w, badge_h, 8.0, badge_color);
            p.text(&format!("{}", rank), x + bw * 0.04, y + bh * 0.04, badge_w, badge_h,
                   ((badge_h * 0.66) as i32).max(10), argb(255, 255, 255, 255), true, true);

            let avatar_r = (bh * 0.17).min(bw * 0.17).max(14.0);
            let avatar_cx = x + bw / 2.0;
            let avatar_cy = y + bh * 0.45;
            p.circle_image(&s.avatar_url, avatar_cx, avatar_cy, avatar_r);

            p.text(&s.name, x + bw * 0.03, y + bh * 0.64, bw * 0.94, bh * 0.17,
                   ((bh * 0.14).max(11.0) as i32).min(26), argb(255, 60, 60, 70), true, true);

            let points_color = if rank == 1 { argb(255, 230, 90, 40) } else { argb(255, 60, 110, 200) };
            p.text(&format!("{}", s.points), x + bw * 0.03, y + bh * 0.79, bw * 0.94, bh * 0.2,
                   ((bh * 0.19).max(15.0) as i32).min(40), points_color, true, true);
        }
    }
}

// ---------------- Win32 窗口 ----------------

struct State {
    token: usize,
    data: BoardData,
    last_fetch: Instant,
    painter: Option<Painter>,
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> windows::Win32::Foundation::LRESULT {
    match msg {
        WM_CREATE => {
            log_line("WM_CREATE: 初始化 GDI+");
            let mut token = 0usize;
            let input = GdiplusStartupInput {
                GdiplusVersion: 1,
                DebugEventCallback: 0,
                SuppressBackgroundThread: windows::core::BOOL(0),
                SuppressExternalCodecs: windows::core::BOOL(0),
            };
            GdiplusStartup(&mut token, &input, null_mut());
            let state = Box::new(State {
                token,
                data: fetch_data(),
                last_fetch: Instant::now(),
                painter: Painter::new(),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            // 2 秒刷新定时器
            SetTimer(Some(hwnd), 1, 2000, None);
            log_line("WM_CREATE: 完成，进入消息循环");
            // GDI+ 调用会污染 LastError，清零避免 windows-rs 包装层误判 CreateWindowExW 失败
            windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(0));
            windows::Win32::Foundation::LRESULT(0)
        }
        WM_TIMER => {
            let state = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State);
            state.data = fetch_data();
            state.last_fetch = Instant::now();
            InvalidateRect(Some(hwnd), None, false);
            windows::Win32::Foundation::LRESULT(0)
        }
        WM_PAINT => {
            let mut ps: windows::Win32::Graphics::Gdi::PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: windows::Win32::Foundation::RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;

            // 双缓冲：先画到内存位图，再一次性 BitBlt 到窗口，消除跳闪
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
            let old_bmp = SelectObject(mem_dc, HGDIOBJ(mem_bmp.0));

            let state = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State);
            if let Some(p) = state.painter.as_mut() {
                p.begin_frame(mem_dc);
                paint(p, w, h, &state.data);
                p.end_frame();
            }

            BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(HGDIOBJ(mem_bmp.0));
            DeleteDC(mem_dc);
            EndPaint(hwnd, &ps);
            windows::Win32::Foundation::LRESULT(0)
        }
        WM_ERASEBKGND => windows::Win32::Foundation::LRESULT(1),
        WM_KEYDOWN => {
            if wparam.0 == 0x1B {
                // Esc 退出
                PostQuitMessage(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            let state = Box::from_raw(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State);
            GdiplusShutdown(state.token);
            drop(state);
            PostQuitMessage(0);
            windows::Win32::Foundation::LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    // 单实例互斥：调用前先清零 LastError，避免遗留值误判
    let name = HSTRING::from("ClassPointsNativeDisplay_Mutex");
    unsafe { windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(0)) };
    let _mutex = unsafe { CreateMutexW(None, true, &name).ok() };
    let already = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
    if already {
        log_line("已有实例，退出");
        return;
    }

    log_line("原生大屏启动");
    unsafe {
        // 必须用真实 hInstance，否则 CreateWindowExW 返回 null
        let hinstance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
            .unwrap_or_default();
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance.into(),
            // 加载 exe 内嵌的卡通奖杯图标（资源 ID=1），避免系统默认图标（丑）
            hIcon: LoadIconW(
                Some(hinstance.into()),
                windows::core::PCWSTR::from_raw(1usize as *const u16),
            )
            .unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: windows::Win32::Graphics::Gdi::GetSysColorBrush(
                windows::Win32::Graphics::Gdi::COLOR_WINDOW,
            ),
            lpszMenuName: windows::core::PCWSTR::null(),
            lpszClassName: w!("ClassPointsNativeDisplay"),
        };
        let atom = RegisterClassW(&class);
        log_line(&format!("RegisterClassW atom={}", atom));
        // 关键：CreateWindowExW 会读 LastError，需先清零，否则误报 ERROR_ALREADY_EXISTS
        windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(0));

        // 直接调用 user32!CreateWindowExW 原始函数，绕开 windows-rs 的 Result 包装
        // （包装层在某些 LastError 状态下会把有效 HWND 误判为 Err）
        #[link(name = "user32")]
        extern "system" {
            fn CreateWindowExW(
                dwexstyle: u32,
                lpclassname: *const u16,
                lpwindowname: *const u16,
                dwstyle: u32,
                x: i32, y: i32, w: i32, h: i32,
                hwndparent: isize, hmenu: isize, hinstance: isize, lpparam: isize,
            ) -> isize;
        }
        let class_name = w!("ClassPointsNativeDisplay");
        let win_title = w!("小星星积分榜");
        let raw_hwnd = CreateWindowExW(
            0, // WS_EX_APPWINDOW
            class_name.as_ptr(),
            win_title.as_ptr(),
            (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0,
            0, 0, 1280, 800,
            0, 0, hinstance.0 as isize, 0,
        );
        if raw_hwnd == 0 {
            log_line("CreateWindowExW 返回 null，窗口创建失败");
            return;
        }
        let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
        log_line(&format!("窗口已创建 hwnd={}, 最大化显示", raw_hwnd));
        ShowWindow(hwnd, SW_MAXIMIZE);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
