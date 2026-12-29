//! 检查更新 + 一键重启更新（Windows 侧实现）。
//!
//! HTTP 选型：直接用系统 WinHTTP（windows crate 已在依赖里，只多开一个
//! feature），不引 ureq/minreq——TLS 走系统证书栈、零新增运行时依赖、
//! exe 体积不涨；代价是重定向要自己逐跳处理，正好满足白名单要求
//! （关掉 WinHTTP 自动重定向，每一跳 Location 先过 update_logic 白名单）。
//! SHA-256 用 sha2（纯 Rust 小依赖，Linux 单测也能跑）。
//!
//! 流程：后台线程静默检查 -> 有新版 MessageBoxW 询问 -> 确认后下载到
//! exe 同目录临时文件 -> SHA256SUMS 强制校验 + PE 内嵌版本校验 ->
//! 当前 exe 改名 .old、新 exe 就位 -> 以 --wait-pid 启动新进程 ->
//! 旧进程退出；任一步失败回滚，不动正在运行的 exe。新进程启动时清理 .old。

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK,
    MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_STYLE, WM_CLOSE,
};

use crate::update_logic::{
    self, resolve_redirect, validate_update_url, ParsedVersion, UpdateInfo, MAX_MANIFEST_BYTES,
    MAX_REDIRECTS, MAX_SHA256SUMS_BYTES, MAX_UPDATE_ASSET_BYTES, UPDATE_LATEST_URL,
};

const UPDATE_TMP_PREFIX: &str = ".win-taskbar-monitor-update-";
const AUTO_CHECK_DELAY: Duration = Duration::from_secs(8);

static CHECKING: AtomicBool = AtomicBool::new(false);

struct CheckingGuard;
impl Drop for CheckingGuard {
    fn drop(&mut self) {
        CHECKING.store(false, Ordering::SeqCst);
    }
}

fn current_version() -> ParsedVersion {
    ParsedVersion::parse_plain(env!("CARGO_PKG_VERSION")).unwrap_or(ParsedVersion(0, 0, 0, 0))
}

/// 启动后静默检查（延迟几秒避开启动高峰；无更新/失败都不打扰）。
pub fn spawn_auto_check(hwnd: isize) {
    std::thread::spawn(move || {
        std::thread::sleep(AUTO_CHECK_DELAY);
        run_check(hwnd, false);
    });
}

/// 右键菜单「检查更新」：结果都弹窗告知。
pub fn spawn_manual_check(hwnd: isize) {
    std::thread::spawn(move || run_check(hwnd, true));
}

fn run_check(hwnd: isize, manual: bool) {
    if CHECKING.swap(true, Ordering::SeqCst) {
        if manual {
            message_box(hwnd, "正在检查更新，请稍候。", MB_OK | MB_ICONINFORMATION);
        }
        return;
    }
    let _guard = CheckingGuard;

    let result = check_for_update();
    match result {
        Ok(None) => {
            if manual {
                message_box(
                    hwnd,
                    &format!(
                        "当前已是最新版本 v{}。",
                        current_version().canonical_string()
                    ),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        Ok(Some(info)) => {
            let notes = truncate_notes(&info.notes, 500);
            let mut text = format!(
                "发现新版本 v{}（当前 v{}）。\n",
                info.version.canonical_string(),
                current_version().canonical_string()
            );
            if !notes.is_empty() {
                text.push_str(&format!("\n{notes}\n"));
            }
            text.push_str("\n是否现在下载并重启更新？");
            if message_box(hwnd, &text, MB_YESNO | MB_ICONQUESTION) != IDYES.0 {
                return;
            }
            match download_and_swap(&info) {
                Ok(()) => {
                    // 新进程已带 --wait-pid 启动；通知主窗口退出。
                    let posted = unsafe {
                        PostMessageW(HWND(hwnd as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0))
                    };
                    if posted.is_err() {
                        std::process::exit(0);
                    }
                }
                Err(e) => {
                    message_box(
                        hwnd,
                        &format!("更新失败，已保持当前版本不变。\n\n{e}"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        Err(e) => {
            if manual {
                message_box(
                    hwnd,
                    &format!("检查更新失败。\n\n{e}"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }
}

fn truncate_notes(notes: &str, max_chars: usize) -> String {
    let trimmed = notes.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(max_chars).collect();
    format!("{cut}…")
}

fn check_for_update() -> Result<Option<UpdateInfo>, String> {
    let bytes = fetch_limited(UPDATE_LATEST_URL, MAX_MANIFEST_BYTES)?;
    let manifest = update_logic::parse_manifest(&bytes)?;
    update_logic::validate_manifest(&manifest, current_version())
}

/// 下载、校验、热替换并启动新进程。失败时保证当前 exe 原样可用。
fn download_and_swap(info: &UpdateInfo) -> Result<(), String> {
    // 1. 先拉 SHA256SUMS.txt 拿到强制校验摘要（与清单内摘要对账）。
    let sums_bytes = fetch_limited(&info.sums_url, MAX_SHA256SUMS_BYTES)?;
    if info.sums_size > 0 && sums_bytes.len() as u64 != info.sums_size {
        return Err("SHA256SUMS.txt 大小与更新清单不一致".to_string());
    }
    let sums_text = String::from_utf8(sums_bytes)
        .map_err(|_| "SHA256SUMS.txt 不是有效的 UTF-8 文本".to_string())?;
    let expected_sha = update_logic::expected_exe_sha256(&sums_text, info.exe_sha256.as_deref())?;

    // 2. 下载到 exe 同目录临时文件（同卷改名才是原子的）。
    let current_exe = std::env::current_exe().map_err(|e| format!("定位当前程序失败: {e}"))?;
    let dir = current_exe
        .parent()
        .ok_or_else(|| "当前程序所在目录无效".to_string())?
        .to_path_buf();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = dir.join(format!(
        "{UPDATE_TMP_PREFIX}{}-{stamp}.tmp",
        std::process::id()
    ));
    let staged = StagedFileGuard::new(tmp_path.clone());
    let downloaded = download_to_file(&info.exe_url, &tmp_path, MAX_UPDATE_ASSET_BYTES)?;
    if downloaded != info.exe_size {
        return Err(format!(
            "下载大小与更新清单不一致（期望 {} 字节，实际 {} 字节）",
            info.exe_size, downloaded
        ));
    }

    // 3. SHA-256 + PE 内嵌版本双校验，任一不过都不碰当前 exe。
    let bytes = fs::read(&tmp_path).map_err(|e| format!("读取下载文件失败: {e}"))?;
    if update_logic::sha256_hex(&bytes) != expected_sha {
        return Err("下载文件 SHA-256 校验不通过，已中止更新".to_string());
    }
    update_logic::verify_pe_bytes_version(&bytes, info.version)?;
    drop(bytes);

    // 4. 热替换：当前 exe -> .old，临时文件 -> 当前 exe；失败回滚。
    let old_path = old_backup_path(&current_exe);
    if old_path.exists() {
        fs::remove_file(&old_path)
            .map_err(|e| format!("清理旧备份 {} 失败: {e}", old_path.display()))?;
    }
    fs::rename(&current_exe, &old_path)
        .map_err(|e| format!("备份当前程序失败（目录可能不可写）: {e}"))?;
    if let Err(e) = fs::rename(&tmp_path, &current_exe) {
        let _ = fs::rename(&old_path, &current_exe);
        return Err(format!("新版本就位失败，已回滚: {e}"));
    }
    staged.disarm();

    // 5. 启动新进程（--wait-pid 等本进程退出后接管单实例锁并清理 .old）。
    let spawn_result = std::process::Command::new(&current_exe)
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .current_dir(&dir)
        .spawn();
    if let Err(e) = spawn_result {
        // 新进程没起来：把旧版换回来，当前进程继续跑。
        let _ = fs::remove_file(&current_exe);
        let _ = fs::rename(&old_path, &current_exe);
        return Err(format!("启动新版本失败，已回滚: {e}"));
    }
    Ok(())
}

struct StagedFileGuard {
    path: PathBuf,
    armed: bool,
}

impl StagedFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for StagedFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn old_backup_path(current_exe: &Path) -> PathBuf {
    let mut name = current_exe
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".old");
    current_exe.with_file_name(name)
}

/// 新进程启动时清理上次更新残留（.old 备份与临时下载文件），尽力而为。
pub fn cleanup_leftovers() {
    let Ok(current_exe) = std::env::current_exe() else {
        return;
    };
    let _ = fs::remove_file(old_backup_path(&current_exe));
    if let Some(dir) = current_exe.parent() {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with(UPDATE_TMP_PREFIX) && name.ends_with(".tmp") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

/// 等待旧进程退出（最多 15 秒），再去抢单实例互斥锁。
pub fn wait_for_pid(pid: u32) {
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, 15_000);
            let _ = CloseHandle(handle);
        }
    }
}

fn message_box(hwnd: isize, text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    let text_w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let owner = HWND(hwnd as *mut c_void);
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(text_w.as_ptr()),
            w!("任务栏状态栏更新"),
            style | MB_SETFOREGROUND,
        )
        .0
    }
}

// ---------- WinHTTP ----------

struct WinHttpHandle(*mut c_void);
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 单跳 GET（不自动重定向）：返回 (状态码, Location, 响应体流式回调)。
/// 响应体通过 sink 分块交付，sink 返回 Err 即中止。
fn http_get_once(
    url: &str,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(u32, Option<String>), String> {
    let validated = validate_update_url(url)?;
    unsafe {
        let agent = wide(concat!("win-taskbar-monitor/", env!("CARGO_PKG_VERSION")));
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("初始化 WinHTTP 失败".to_string());
        }
        // 解析/连接/发送/接收超时（毫秒）；接收是单次读超时，下载大文件不误杀。
        let _ = WinHttpSetTimeouts(session.0, 10_000, 15_000, 15_000, 30_000);

        let host_w = wide(&validated.host);
        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), 443, 0));
        if connect.0.is_null() {
            return Err(format!("连接 {} 失败", validated.host));
        }

        let path_w = wide(&validated.path_and_query);
        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err("创建 HTTP 请求失败".to_string());
        }
        // 关掉自动重定向：每一跳手动过白名单。
        let disable: u32 = WINHTTP_DISABLE_REDIRECTS;
        let _ = WinHttpSetOption(
            Some(request.0 as *const c_void),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable.to_ne_bytes()),
        );

        WinHttpSendRequest(request.0, None, None, 0, 0, 0)
            .map_err(|e| format!("发送更新请求失败: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("接收更新响应失败: {e}"))?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("读取响应状态失败: {e}"))?;

        let location = query_header_string(request.0, WINHTTP_QUERY_LOCATION);

        if status == 200 {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let mut read: u32 = 0;
                WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                )
                .map_err(|e| format!("下载更新数据失败: {e}"))?;
                if read == 0 {
                    break;
                }
                sink(&buf[..read as usize])?;
            }
        }
        Ok((status, location))
    }
}

unsafe fn query_header_string(request: *mut c_void, info_level: u32) -> Option<String> {
    let mut len: u32 = 0;
    let _ = WinHttpQueryHeaders(
        request,
        info_level,
        PCWSTR::null(),
        None,
        &mut len,
        std::ptr::null_mut(),
    );
    if len == 0 || len > 64 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize).div_ceil(2) + 1];
    WinHttpQueryHeaders(
        request,
        info_level,
        PCWSTR::null(),
        Some(buf.as_mut_ptr() as *mut c_void),
        &mut len,
        std::ptr::null_mut(),
    )
    .ok()?;
    let chars = (len as usize) / 2;
    let slice = &buf[..chars.min(buf.len())];
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    Some(String::from_utf16_lossy(&slice[..end]))
}

/// 跟随重定向（逐跳白名单）拉取小文件到内存，超限即中止。
fn fetch_limited(url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut current = url.to_string();
    for hop in 0..=MAX_REDIRECTS {
        let mut body: Vec<u8> = Vec::new();
        let mut total: u64 = 0;
        let (status, location) = http_get_once(&current, &mut |chunk| {
            total += chunk.len() as u64;
            if total > max_bytes {
                return Err("更新响应超出大小上限".to_string());
            }
            body.extend_from_slice(chunk);
            Ok(())
        })?;
        match status {
            200 => return Ok(body),
            301 | 302 | 303 | 307 | 308 => {
                if hop == MAX_REDIRECTS {
                    return Err("更新地址重定向次数过多".to_string());
                }
                let loc = location.ok_or_else(|| "重定向响应缺少 Location".to_string())?;
                current = resolve_redirect(&current, &loc)?;
            }
            _ => return Err(format!("更新服务器返回 HTTP {status}")),
        }
    }
    Err("更新地址重定向次数过多".to_string())
}

/// 跟随重定向（逐跳白名单）流式下载到文件，超限即中止并删文件。
fn download_to_file(url: &str, path: &Path, max_bytes: u64) -> Result<u64, String> {
    let mut current = url.to_string();
    for hop in 0..=MAX_REDIRECTS {
        // 每一跳都从头写：重定向跳的响应体不落盘，只有 200 才写。
        let mut file: Option<File> = None;
        let mut total: u64 = 0;
        let result = http_get_once(&current, &mut |chunk| {
            if file.is_none() {
                file = Some(File::create(path).map_err(|e| format!("创建临时下载文件失败: {e}"))?);
            }
            total += chunk.len() as u64;
            if total > max_bytes {
                return Err("下载文件超出大小上限".to_string());
            }
            file.as_mut()
                .unwrap()
                .write_all(chunk)
                .map_err(|e| format!("写入临时下载文件失败: {e}"))
        });
        match result {
            Ok((200, _)) => {
                if let Some(f) = file.as_ref() {
                    let _ = f.sync_all();
                }
                return Ok(total);
            }
            Ok((301 | 302 | 303 | 307 | 308, location)) => {
                if hop == MAX_REDIRECTS {
                    return Err("更新地址重定向次数过多".to_string());
                }
                let loc = location.ok_or_else(|| "重定向响应缺少 Location".to_string())?;
                current = resolve_redirect(&current, &loc)?;
            }
            Ok((status, _)) => return Err(format!("更新服务器返回 HTTP {status}")),
            Err(e) => return Err(e),
        }
    }
    Err("更新地址重定向次数过多".to_string())
}
