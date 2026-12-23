//! 小星星积分榜 —— 单文件自解压安装器
//!
//! 把整个程序包（4 个 exe + static + README）以 ZIP 压缩后追加到本 exe 末尾（PE overlay），
//! 生成一个可单独传输的 exe。运行时：
//!   1. 若未提权，先以 runas 自我提权；
//!   2. 从自身尾部读取 ZIP，解压到 %TEMP%\ClassPointsSetup_<pid>；
//!   3. 调用解压出的 setup.exe 完成服务注册、防火墙放行、快捷方式等安装；
//!   4. 清理临时目录并退出。
//!
//! 用法：
//!   installer.exe                              安装（交互询问路径，回车用默认 D:\ClassPoints）
//!   installer.exe /S                           静默安装到默认目录 D:\ClassPoints
//!   installer.exe /S /D=D:\ClassPoints         静默安装到指定目录（NSIS 通用格式）
//!   installer.exe --dir=D:\ClassPoints         静默指定安装目录（兼容旧参数）
//!   installer.exe uninstall /S                 静默卸载（透传给 setup.exe）
//!   installer.exe --pack <程序包目录> <输出exe>  开发打包模式，生成单文件安装包

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const FOOTER_MAGIC: &[u8; 8] = b"CPACKV1!";
const FOOTER_LEN: usize = 24; // 8 字节魔数 + u64 偏移 + u64 长度

fn is_admin() -> bool {
    #[cfg(windows)]
    {
        unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn quote_arg(s: &str) -> String {
    if s.is_empty() || s.contains(' ') || s.contains('\t') || s.contains('"') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

/// 以管理员身份重新运行自身，保留原有参数并追加 --elevated
fn relaunch_elevated(extra_args: &[OsString]) -> bool {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(_) => return false,
        };
        let mut params = String::new();
        for a in extra_args {
            params.push_str(&quote_arg(&a.to_string_lossy()));
            params.push(' ');
        }
        params.push_str("--elevated");
        let file = HSTRING::from(exe.to_string_lossy().as_ref());
        let params = HSTRING::from(params);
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
    #[cfg(not(windows))]
    {
        let _ = extra_args;
        false
    }
}

/// 递归收集待打包文件（相对路径, 绝对路径）
fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        // 跳过安装器自身与分发 zip，避免套娃
        if name == "installer.exe" || name.ends_with(".zip") {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

/// 打包模式：把 stub exe + 压缩 payload + footer 写成单文件安装器
fn pack(source_dir: &Path, out_exe: &Path) -> Result<(), String> {
    let stub_path = std::env::current_exe().map_err(|e| format!("读取自身失败: {}", e))?;
    let stub = fs::read(&stub_path).map_err(|e| format!("读取 stub 失败: {}", e))?;

    let mut files = Vec::new();
    collect_files(source_dir, source_dir, &mut files)
        .map_err(|e| format!("扫描程序包目录失败: {}", e))?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut zip_buf = Vec::new();
    {
        let mut writer = ZipWriter::new(Cursor::new(&mut zip_buf));
        let opts = FileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644);
        for (rel, abs) in &files {
            let data = fs::read(abs).map_err(|e| format!("读取 {} 失败: {}", rel, e))?;
            writer
                .start_file(rel, opts)
                .map_err(|e| format!("写入 zip 条目 {} 失败: {}", rel, e))?;
            writer
                .write_all(&data)
                .map_err(|e| format!("压缩 {} 失败: {}", rel, e))?;
            println!("  打包: {} ({} bytes)", rel, data.len());
        }
        writer.finish().map_err(|e| format!("结束压缩失败: {}", e))?;
    }

    let mut out = File::create(out_exe).map_err(|e| format!("创建 {} 失败: {}", out_exe.display(), e))?;
    out.write_all(&stub).map_err(|e| format!("写入 stub 失败: {}", e))?;
    let payload_offset = stub.len() as u64;
    out.write_all(&zip_buf).map_err(|e| format!("写入 payload 失败: {}", e))?;

    let mut footer = [0u8; FOOTER_LEN];
    footer[..8].copy_from_slice(FOOTER_MAGIC);
    footer[8..16].copy_from_slice(&payload_offset.to_le_bytes());
    footer[16..24].copy_from_slice(&(zip_buf.len() as u64).to_le_bytes());
    out.write_all(&footer).map_err(|e| format!("写入尾部索引失败: {}", e))?;
    out.flush().map_err(|e| format!("刷新输出失败: {}", e))?;

    println!(
        "\n生成完成: {} ({} bytes, {} 个文件)",
        out_exe.display(),
        payload_offset + zip_buf.len() as u64 + FOOTER_LEN as u64,
        files.len()
    );
    Ok(())
}

/// 从自身尾部读取内嵌的 ZIP 数据
fn read_payload(exe_path: &Path) -> Result<Vec<u8>, String> {
    let mut f = File::open(exe_path).map_err(|e| format!("打开安装包失败: {}", e))?;
    let total = f
        .metadata()
        .map_err(|e| format!("读取安装包信息失败: {}", e))?
        .len();
    if total < FOOTER_LEN as u64 {
        return Err("文件不是有效的小星星积分榜安装包（缺少尾部索引）".into());
    }
    f.seek(SeekFrom::End(-(FOOTER_LEN as i64)))
        .map_err(|e| format!("定位尾部索引失败: {}", e))?;
    let mut footer = [0u8; FOOTER_LEN];
    f.read_exact(&mut footer)
        .map_err(|e| format!("读取尾部索引失败: {}", e))?;
    if &footer[..8] != FOOTER_MAGIC {
        return Err("文件不是有效的小星星积分榜安装包（魔数不匹配）".into());
    }
    let offset = u64::from_le_bytes(footer[8..16].try_into().unwrap());
    let size = u64::from_le_bytes(footer[16..24].try_into().unwrap());
    if offset.checked_add(size).map(|v| v > total - FOOTER_LEN as u64).unwrap_or(true) {
        return Err("安装包数据损坏（偏移越界）".into());
    }
    f.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("定位安装包数据失败: {}", e))?;
    let mut data = vec![0u8; size as usize];
    f.read_exact(&mut data)
        .map_err(|e| format!("读取安装包数据失败: {}", e))?;
    Ok(data)
}

fn extract_zip(zip_data: &[u8], dst: &Path) -> Result<(), String> {
    let mut archive = ZipArchive::new(Cursor::new(zip_data))
        .map_err(|e| format!("解压失败（ZIP 头无效）: {}", e))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("读取条目失败: {}", e))?;
        let name = entry.name().to_string();
        if name.starts_with('/') || name.contains("..") || name.contains('\\') {
            return Err(format!("不安全的压缩包路径: {}", name));
        }
        let target = dst.join(&name);
        if entry.is_dir() {
            fs::create_dir_all(&target)
                .map_err(|e| format!("创建目录 {} 失败: {}", target.display(), e))?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("创建目录 {} 失败: {}", parent.display(), e))?;
            }
            let mut out = File::create(&target)
                .map_err(|e| format!("创建文件 {} 失败: {}", target.display(), e))?;
            io::copy(&mut entry, &mut out)
                .map_err(|e| format!("解压 {} 失败: {}", name, e))?;
        }
    }
    Ok(())
}

fn main() {
    let all_args: Vec<OsString> = std::env::args_os().collect();
    let args: Vec<String> = all_args
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().to_string())
        .collect();

    // 打包模式：installer.exe --pack <程序包目录> <输出exe>
    if args.iter().any(|a| a == "--pack") {
        let src = args
            .iter()
            .position(|a| a == "--pack")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        let dst = args
            .iter()
            .position(|a| a == "--pack")
            .and_then(|i| args.get(i + 2))
            .map(PathBuf::from);
        let (src, dst) = match (src, dst) {
            (Some(s), Some(d)) => (s, d),
            _ => {
                eprintln!("用法: installer.exe --pack <程序包目录> <输出exe>");
                std::process::exit(2);
            }
        };
        if let Err(e) = pack(&src, &dst) {
            eprintln!("打包失败: {}", e);
            std::process::exit(1);
        }
        return;
    }

    let is_elevated = args.iter().any(|a| a == "--elevated");
    let silent = args.iter().any(|a| matches!(a.as_str(), "/S" | "/s" | "-S" | "-s" | "--silent"));
    let mut forwarded: Vec<OsString> = all_args
        .iter()
        .skip(1)
        .filter(|a| a.to_string_lossy() != "--elevated")
        .cloned()
        .collect();
    // /S 静默安装：透传全部参数并禁掉结尾 pause
    if silent && !args.iter().any(|a| a == "--no-pause") {
        forwarded.push(OsString::from("--no-pause"));
    }

    // 先提权，再用管理员身份解压和运行 setup.exe，避免临时目录权限问题
    if !is_elevated && !is_admin() {
        if !silent {
            println!("需要管理员权限，正在请求提权...");
            io::stdout().flush().ok();
        }
        if relaunch_elevated(&forwarded) {
            return;
        }
        eprintln!("提权失败，请右键安装包选择「以管理员身份运行」。");
        std::process::exit(1);
    }

    let self_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("无法定位安装包: {}", e);
            std::process::exit(1);
        }
    };
    let payload = match read_payload(&self_exe) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    let tmp = std::env::temp_dir().join(format!("ClassPointsSetup_{}", std::process::id()));
    if tmp.exists() {
        let _ = fs::remove_dir_all(&tmp);
    }
    if let Err(e) = fs::create_dir_all(&tmp) {
        eprintln!("创建临时目录失败: {}", e);
        std::process::exit(1);
    }

    if !silent {
        println!("========================================");
        println!("      小星星积分榜  一键安装包");
        println!("========================================");
        println!("正在解压程序文件...");
    }
    if let Err(e) = extract_zip(&payload, &tmp) {
        eprintln!("解压失败: {}", e);
        let _ = fs::remove_dir_all(&tmp);
        std::process::exit(1);
    }

    let setup_exe = tmp.join("setup.exe");
    if !setup_exe.is_file() {
        eprintln!("安装包内容不完整：缺少 setup.exe");
        let _ = fs::remove_dir_all(&tmp);
        std::process::exit(1);
    }

    if !silent {
        println!("开始安装...\n");
    }
    let status = Command::new(&setup_exe)
        .args(&forwarded)
        .arg("--elevated")
        .current_dir(&tmp)
        .status();

    let _ = fs::remove_dir_all(&tmp);
    match status {
        Ok(s) if s.success() => {
            if !silent {
                println!("\n安装流程已结束。");
            }
        }
        Ok(s) => {
            eprintln!("\n安装程序返回失败: {}", s);
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("\n无法启动安装程序: {}", e);
            std::process::exit(1);
        }
    }
}
