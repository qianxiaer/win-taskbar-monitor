//! 更新纯逻辑（无 Windows 依赖，可在 Linux 上跑单测）：
//! - 严格数值版本号（3/4 段）解析与只升不降判定
//! - GitHub Release 更新清单 latest.json 解析与资产 URL 精确绑定 tag
//! - 逐跳重定向 URL 白名单（github.com 本仓库路径 / GitHub 资产 CDN）
//! - SHA256SUMS.txt 解析、SHA-256 摘要计算
//! - Windows PE / VS_FIXEDFILEINFO 内嵌版本校验
//!
//! 校验口径与 lite-office 更新引擎一致：SHA256SUMS 强制校验、只升不降、
//! 资产 URL 精确绑定 tag、每一跳重定向过白名单、PE 版本必须与目标版本一致。

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub const REPO_OWNER: &str = "qianxiaer";
pub const REPO_NAME: &str = "win-taskbar-monitor";
pub const ASSET_EXE_NAME: &str = "win-taskbar-monitor.exe";
pub const ASSET_SUMS_NAME: &str = "SHA256SUMS.txt";
pub const ASSET_MANIFEST_NAME: &str = "latest.json";

/// 固定更新源：GitHub 最新 Release 的 latest.json（免令牌，公开仓库）。
pub const UPDATE_LATEST_URL: &str =
    "https://github.com/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json";

#[allow(dead_code)]
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024; // 1 MiB
pub const MAX_SHA256SUMS_BYTES: u64 = 64 * 1024; // 64 KiB
pub const MAX_UPDATE_ASSET_BYTES: u64 = 32 * 1024 * 1024; // 32 MiB（本体仅数百 KB）
#[allow(dead_code)]
pub const MAX_REDIRECTS: usize = 5;

/// 兼容 3 段（X.Y.Z）与 4 段（X.Y.Z.W）纯数字版本号，禁止预发布后缀；
/// 每段上限 65535，与 PE 版本资源 u16 字段对齐。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParsedVersion(pub u64, pub u64, pub u64, pub u64);

impl ParsedVersion {
    pub fn parse_plain(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() {
            return Err("版本号为空".to_string());
        }
        let parts: Vec<&str> = s.split('.').collect();
        if parts.len() != 3 && parts.len() != 4 {
            return Err(format!("版本号格式无效（仅支持 3 或 4 段数字）: {s}"));
        }
        let mut nums = [0u64; 4];
        for (i, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("版本号包含非法字符: {s}"));
            }
            if part.len() > 1 && part.starts_with('0') {
                return Err(format!("版本号不允许前导零: {s}"));
            }
            nums[i] = part
                .parse::<u64>()
                .map_err(|_| format!("版本号数值溢出: {s}"))?;
            if nums[i] > 65535 {
                return Err(format!("版本号段超出 PE 版本字段上限 65535: {s}"));
            }
        }
        Ok(Self(nums[0], nums[1], nums[2], nums[3]))
    }

    /// 解析 `vX.Y.Z` 形式的 tag，要求 v 前缀且与规范字符串完全一致。
    pub fn parse_tag(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        let plain = s
            .strip_prefix('v')
            .ok_or_else(|| format!("Release tag 缺少 v 前缀: {s}"))?;
        let ver = Self::parse_plain(plain)?;
        if s != format!("v{}", ver.canonical_string()) {
            return Err(format!("Release tag 不是规范形式 vX.Y.Z: {s}"));
        }
        Ok(ver)
    }

    pub fn canonical_string(self) -> String {
        if self.3 == 0 {
            format!("{}.{}.{}", self.0, self.1, self.2)
        } else {
            format!("{}.{}.{}.{}", self.0, self.1, self.2, self.3)
        }
    }
}

/// 发版 workflow 生成的 latest.json（字段形状对齐 GitHub Release API 子集）。
#[derive(Debug, Deserialize)]
pub struct ReleaseManifest {
    pub tag_name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<ManifestAsset>,
}

#[derive(Debug, Deserialize)]
pub struct ManifestAsset {
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    pub browser_download_url: String,
}

/// 校验通过、确实比当前版本新的更新信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: ParsedVersion,
    pub tag: String,
    pub notes: String,
    pub exe_url: String,
    pub exe_size: u64,
    pub exe_sha256: Option<String>,
    pub sums_url: String,
    pub sums_size: u64,
}

fn expected_asset_url(tag: &str, asset_name: &str) -> String {
    format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/download/{tag}/{asset_name}")
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn normalize_sha256(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&trimmed) {
        return Err(format!("SHA-256 摘要格式无效: {}", raw.trim()));
    }
    Ok(trimmed)
}

/// 校验更新清单：只升不降（<= 当前版本返回 Ok(None)），资产必须齐全且
/// browser_download_url 精确绑定本仓库该 tag 的对应资产，不接受任意 URL。
pub fn validate_manifest(
    manifest: &ReleaseManifest,
    current: ParsedVersion,
) -> Result<Option<UpdateInfo>, String> {
    if manifest.draft || manifest.prerelease {
        return Err("更新清单指向草稿或预发布版本，已拒绝".to_string());
    }
    let latest = ParsedVersion::parse_tag(&manifest.tag_name)?;
    if let Some(v) = &manifest.version {
        if ParsedVersion::parse_plain(v)? != latest {
            return Err("更新清单 version 与 tag_name 不一致".to_string());
        }
    }
    if latest <= current {
        return Ok(None);
    }
    let tag = manifest.tag_name.trim().to_string();

    let mut exe: Option<&ManifestAsset> = None;
    let mut sums: Option<&ManifestAsset> = None;
    for asset in &manifest.assets {
        let slot = if asset.name == ASSET_EXE_NAME {
            &mut exe
        } else if asset.name == ASSET_SUMS_NAME {
            &mut sums
        } else {
            continue;
        };
        if slot.is_some() {
            return Err(format!("更新清单中资产 {} 重复", asset.name));
        }
        *slot = Some(asset);
    }
    let exe = exe.ok_or_else(|| format!("更新清单缺少资产 {ASSET_EXE_NAME}"))?;
    let sums = sums.ok_or_else(|| format!("更新清单缺少资产 {ASSET_SUMS_NAME}"))?;

    for asset in [exe, sums] {
        let expected = expected_asset_url(&tag, &asset.name);
        if asset.browser_download_url != expected {
            return Err(format!(
                "资产 {} 的下载地址未精确绑定 {tag}，已拒绝",
                asset.name
            ));
        }
    }
    if exe.size == 0 || exe.size > MAX_UPDATE_ASSET_BYTES {
        return Err("更新清单中 exe 大小异常".to_string());
    }
    if sums.size > MAX_SHA256SUMS_BYTES {
        return Err("更新清单中 SHA256SUMS.txt 大小异常".to_string());
    }
    let exe_sha256 = match &exe.sha256 {
        Some(raw) => Some(normalize_sha256(raw)?),
        None => None,
    };

    Ok(Some(UpdateInfo {
        version: latest,
        tag,
        notes: manifest.body.clone().unwrap_or_default(),
        exe_url: exe.browser_download_url.clone(),
        exe_size: exe.size,
        exe_sha256,
        sums_url: sums.browser_download_url.clone(),
        sums_size: sums.size,
    }))
}

pub fn parse_manifest(bytes: &[u8]) -> Result<ReleaseManifest, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("解析 latest.json 失败: {e}"))
}

/// 解析 SHA256SUMS.txt，支持 `<hash>  <name>`、`<hash> *<name>` 及 `./<name>` 前缀。
pub fn parse_sha256sums(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_ascii_whitespace());
        let Some(hash_raw) = parts.next() else {
            continue;
        };
        let Some(rest) = parts.next() else {
            continue;
        };
        let hash = hash_raw.trim().to_ascii_lowercase();
        if !is_valid_sha256_hex(&hash) {
            continue;
        }
        let mut name = rest.trim();
        if let Some(stripped) = name.strip_prefix('*') {
            name = stripped.trim();
        }
        if let Some(stripped) = name.strip_prefix("./") {
            name = stripped;
        }
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
            continue;
        }
        map.insert(name.to_string(), hash);
    }
    map
}

/// 从 SHA256SUMS 内容中取 exe 的强制校验摘要，并与清单内摘要（如有）对账。
pub fn expected_exe_sha256(
    sums_content: &str,
    manifest_sha256: Option<&str>,
) -> Result<String, String> {
    let map = parse_sha256sums(sums_content);
    let from_sums = map
        .get(ASSET_EXE_NAME)
        .ok_or_else(|| format!("SHA256SUMS.txt 中未找到资产 {ASSET_EXE_NAME} 的摘要"))?
        .clone();
    if let Some(m) = manifest_sha256 {
        if normalize_sha256(m)? != from_sums {
            return Err("latest.json 与 SHA256SUMS.txt 中的摘要不一致，已中止更新".to_string());
        }
    }
    Ok(from_sums)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

/// 白名单校验通过的 URL 拆解结果，供 WinHTTP 直接使用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedUrl {
    pub host: String,
    /// 路径 + 查询串（WinHTTP 的 object name）。
    pub path_and_query: String,
}

const GITHUB_ASSET_HOSTS: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];

fn is_allowed_github_path(path: &str) -> bool {
    // /qianxiaer/win-taskbar-monitor/releases/latest/download/<asset>
    // /qianxiaer/win-taskbar-monitor/releases/download/vX.Y.Z/<asset>
    let prefix = format!("/{REPO_OWNER}/{REPO_NAME}/releases/");
    let Some(rest) = path.strip_prefix(&prefix) else {
        return false;
    };
    let asset_ok =
        |name: &str| matches!(name, ASSET_MANIFEST_NAME | ASSET_EXE_NAME | ASSET_SUMS_NAME);
    if let Some(name) = rest.strip_prefix("latest/download/") {
        return asset_ok(name);
    }
    if let Some(rest) = rest.strip_prefix("download/") {
        if let Some((tag, name)) = rest.split_once('/') {
            return ParsedVersion::parse_tag(tag).is_ok() && asset_ok(name);
        }
    }
    false
}

/// 逐跳重定向白名单：仅 https、仅 443、无 userinfo；
/// github.com 只允许本仓库 Release 资产路径（无查询串/编码穿越）；
/// GitHub 资产 CDN 主机允许带签名查询串。
pub fn validate_update_url(raw: &str) -> Result<ValidatedUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("更新 URL 为空".to_string());
    }
    if trimmed
        .bytes()
        .any(|b| b == 0 || b == b'\\' || b < 0x20 || b == 0x7f || b == b' ')
    {
        return Err("更新 URL 包含非法字符".to_string());
    }
    let rest = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| "仅允许 HTTPS 更新地址".to_string())?;
    let (authority, path_and_query) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => return Err("更新 URL 缺少路径".to_string()),
    };
    if authority.contains('@') {
        return Err("更新 URL 不允许包含认证信息".to_string());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h,
            Some(
                p.parse::<u32>()
                    .map_err(|_| "更新 URL 端口无效".to_string())?,
            ),
        ),
        None => (authority, None),
    };
    if let Some(p) = port {
        if p != 443 {
            return Err("更新地址仅允许 443 端口".to_string());
        }
    }
    let host = host.to_ascii_lowercase();
    if path_and_query.contains('#') {
        return Err("更新 URL 不允许包含锚点".to_string());
    }
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };
    if path.split('/').any(|seg| seg == ".." || seg == ".") {
        return Err("更新 URL 不允许路径穿越".to_string());
    }

    if host == "github.com" {
        if query.is_some() {
            return Err("github.com 更新地址不允许查询参数".to_string());
        }
        if path.contains('%') {
            return Err("github.com 更新地址不允许百分号编码".to_string());
        }
        if !is_allowed_github_path(path) {
            return Err(format!("更新地址路径超出允许范围: {path}"));
        }
    } else if GITHUB_ASSET_HOSTS.contains(&host.as_str()) {
        if path.len() <= 1 {
            return Err("资产 CDN 地址路径为空".to_string());
        }
    } else {
        return Err(format!("更新地址主机不在白名单内: {host}"));
    }

    Ok(ValidatedUrl {
        host,
        path_and_query: path_and_query.to_string(),
    })
}

/// 把重定向 Location 解析为绝对 URL（仅支持绝对 https 与根相对路径），
/// 结果仍须过 validate_update_url 白名单。
pub fn resolve_redirect(current_url: &str, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err("重定向 Location 为空".to_string());
    }
    let absolute = if loc.starts_with("https://") {
        loc.to_string()
    } else if loc.starts_with('/') && !loc.starts_with("//") {
        let current = validate_update_url(current_url)?;
        format!("https://{}{}", current.host, loc)
    } else {
        return Err(format!("不支持的重定向地址形式: {loc}"));
    };
    validate_update_url(&absolute)?;
    Ok(absolute)
}

/// 解析 `--wait-pid <pid>` / `--wait-pid=<pid>`（热替换后新进程等旧进程退出，
/// 避免单实例互斥锁把新进程挡在门外）。
pub fn parse_wait_pid<I, S>(args: I) -> Option<u32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let arg = arg.as_ref();
        if arg == "--wait-pid" {
            if let Some(next) = iter.next() {
                if let Ok(pid) = next.as_ref().parse::<u32>() {
                    if pid > 0 {
                        return Some(pid);
                    }
                }
            }
            return None;
        }
        if let Some(v) = arg.strip_prefix("--wait-pid=") {
            if let Ok(pid) = v.parse::<u32>() {
                if pid > 0 {
                    return Some(pid);
                }
            }
            return None;
        }
    }
    None
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let b = data.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

struct PeSection {
    virtual_address: u32,
    virtual_size: u32,
    raw_offset: u32,
    raw_size: u32,
}

fn rva_to_offset(rva: u32, sections: &[PeSection]) -> Option<usize> {
    for s in sections {
        let span = s.virtual_size.max(s.raw_size);
        if rva >= s.virtual_address {
            let delta = rva - s.virtual_address;
            if delta < span && delta < s.raw_size {
                return s.raw_offset.checked_add(delta).map(|v| v as usize);
            }
        }
    }
    None
}

/// 纯 Rust 校验 Windows PE 文件头及内嵌 RT_VERSION (VS_FIXEDFILEINFO) 文件版本号，
/// 必须与目标版本完全一致（防发版捡到旧版 exe 改名发布）。
pub fn verify_pe_bytes_version(data: &[u8], expected: ParsedVersion) -> Result<(), String> {
    if data.len() < 64 || &data[0..2] != b"MZ" {
        return Err("更新包不是有效的 Windows 可执行文件（缺少 MZ 头）".to_string());
    }
    let pe_offset = read_u32_le(data, 0x3C).ok_or_else(|| "PE 头偏移无效".to_string())? as usize;
    if pe_offset < 64 || data.get(pe_offset..pe_offset.saturating_add(4)) != Some(b"PE\0\0") {
        return Err("更新包不是有效的 Windows PE 文件（缺少 PE 签名）".to_string());
    }

    let coff_off = pe_offset + 4;
    let machine = read_u16_le(data, coff_off).ok_or_else(|| "COFF 头不完整".to_string())?;
    if machine != 0x8664 {
        return Err(format!("不支持的 PE 目标架构: 0x{machine:04x}（仅 x64）"));
    }
    let num_sections =
        read_u16_le(data, coff_off + 2).ok_or_else(|| "COFF 节数量缺失".to_string())? as usize;
    if num_sections == 0 || num_sections > 96 {
        return Err("PE 节数量异常".to_string());
    }
    let opt_hdr_size =
        read_u16_le(data, coff_off + 16).ok_or_else(|| "COFF 可选头大小缺失".to_string())? as usize;

    let opt_off = coff_off + 20;
    let opt_end = opt_off
        .checked_add(opt_hdr_size)
        .ok_or_else(|| "PE 可选头溢出".to_string())?;
    if opt_end > data.len() {
        return Err("PE 可选头超出文件边界".to_string());
    }

    let opt_magic = read_u16_le(data, opt_off).ok_or_else(|| "PE 可选头魔数缺失".to_string())?;
    let (data_dir_off, num_rva_off) = match opt_magic {
        0x20B => (opt_off + 112, opt_off + 108), // PE32+
        _ => {
            return Err(format!(
                "不支持的 PE Optional Header 魔数: 0x{opt_magic:04x}"
            ))
        }
    };
    if num_rva_off + 4 > opt_end {
        return Err("PE DataDirectory 计数越界".to_string());
    }
    let num_rva = read_u32_le(data, num_rva_off).unwrap_or(0) as usize;
    if num_rva <= 2 {
        return Err("PE 文件缺少资源表（无法校验版本号）".to_string());
    }
    let rsrc_dir_entry_off = data_dir_off + 2 * 8;
    if rsrc_dir_entry_off + 8 > opt_end {
        return Err("PE 资源表目录项越界".to_string());
    }
    let rsrc_rva = read_u32_le(data, rsrc_dir_entry_off).unwrap_or(0);
    let rsrc_size = read_u32_le(data, rsrc_dir_entry_off + 4).unwrap_or(0);
    if rsrc_rva == 0 || rsrc_size == 0 {
        return Err("PE 文件不包含资源表（缺少版本信息）".to_string());
    }

    let mut sections = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let s_off = opt_end + i * 40;
        if s_off + 40 > data.len() {
            return Err("PE 节表越界".to_string());
        }
        sections.push(PeSection {
            virtual_size: read_u32_le(data, s_off + 8).unwrap_or(0),
            virtual_address: read_u32_le(data, s_off + 12).unwrap_or(0),
            raw_size: read_u32_le(data, s_off + 16).unwrap_or(0),
            raw_offset: read_u32_le(data, s_off + 20).unwrap_or(0),
        });
    }

    let rsrc_base = rva_to_offset(rsrc_rva, &sections)
        .ok_or_else(|| "无法映射 PE 资源表文件偏移".to_string())?;

    let dir_entries = |dir_rel: usize| -> Result<Vec<(u32, u32)>, String> {
        let abs = rsrc_base
            .checked_add(dir_rel)
            .ok_or_else(|| "资源目录偏移溢出".to_string())?;
        let named = read_u16_le(data, abs + 12).ok_or_else(|| "资源目录越界".to_string())? as usize;
        let ids = read_u16_le(data, abs + 14).ok_or_else(|| "资源目录越界".to_string())? as usize;
        let total = named.saturating_add(ids).min(256);
        let mut out = Vec::with_capacity(total);
        for i in 0..total {
            let e_off = abs + 16 + i * 8;
            let name_or_id = read_u32_le(data, e_off).ok_or_else(|| "资源项越界".to_string())?;
            let off_to_data =
                read_u32_le(data, e_off + 4).ok_or_else(|| "资源项越界".to_string())?;
            out.push((name_or_id, off_to_data));
        }
        Ok(out)
    };

    const RT_VERSION: u32 = 16;
    let type_entries = dir_entries(0)?;
    let (_, ver_sub_raw) = type_entries
        .into_iter()
        .find(|(id, off)| *id == RT_VERSION && (*off & 0x8000_0000) != 0)
        .ok_or_else(|| "PE 文件缺少 RT_VERSION 版本资源".to_string())?;

    let name_entries = dir_entries((ver_sub_raw & 0x7FFF_FFFF) as usize)?;
    let (_, lang_sub_raw) = name_entries
        .into_iter()
        .find(|(_, off)| (*off & 0x8000_0000) != 0)
        .ok_or_else(|| "RT_VERSION 资源条目缺失".to_string())?;

    let lang_entries = dir_entries((lang_sub_raw & 0x7FFF_FFFF) as usize)?;
    let (_, data_entry_rel) = lang_entries
        .into_iter()
        .find(|(_, off)| (*off & 0x8000_0000) == 0)
        .ok_or_else(|| "RT_VERSION 语言条目缺失".to_string())?;

    let de_abs = rsrc_base
        .checked_add(data_entry_rel as usize)
        .ok_or_else(|| "资源数据项偏移溢出".to_string())?;
    let ver_data_rva = read_u32_le(data, de_abs).ok_or_else(|| "版本资源 RVA 缺失".to_string())?;
    let ver_data_size =
        read_u32_le(data, de_abs + 4).ok_or_else(|| "版本资源长度缺失".to_string())? as usize;
    if !(52..=1024 * 1024).contains(&ver_data_size) {
        return Err("版本资源长度异常".to_string());
    }
    let ver_data_off = rva_to_offset(ver_data_rva, &sections)
        .ok_or_else(|| "无法映射版本资源文件偏移".to_string())?;
    let ver_end = ver_data_off
        .checked_add(ver_data_size)
        .ok_or_else(|| "版本资源范围溢出".to_string())?;
    let ver_slice = data
        .get(ver_data_off..ver_end)
        .ok_or_else(|| "版本资源超出文件边界".to_string())?;

    const VS_FFI_SIGNATURE: u32 = 0xFEEF_04BD;
    let mut found_ver = None;
    let mut off = 0usize;
    while off + 52 <= ver_slice.len() {
        if read_u32_le(ver_slice, off) == Some(VS_FFI_SIGNATURE) {
            let file_ver_ms = read_u32_le(ver_slice, off + 8).unwrap_or(0);
            let file_ver_ls = read_u32_le(ver_slice, off + 12).unwrap_or(0);
            found_ver = Some(ParsedVersion(
                (file_ver_ms >> 16) as u64,
                (file_ver_ms & 0xFFFF) as u64,
                (file_ver_ls >> 16) as u64,
                (file_ver_ls & 0xFFFF) as u64,
            ));
            break;
        }
        off += 4;
    }

    let actual = found_ver.ok_or_else(|| "PE 版本资源中未找到 VS_FIXEDFILEINFO".to_string())?;
    if actual != expected {
        return Err(format!(
            "下载的可执行文件版本不匹配：期望 {}，实际嵌入 {}",
            expected.canonical_string(),
            actual.canonical_string()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_json(tag: &str, exe_url: &str) -> ReleaseManifest {
        let json = format!(
            r#"{{
                "tag_name": "{tag}",
                "version": "{}",
                "body": "notes",
                "draft": false,
                "prerelease": false,
                "assets": [
                    {{"name": "win-taskbar-monitor.exe", "size": 300000,
                      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                      "browser_download_url": "{exe_url}"}},
                    {{"name": "SHA256SUMS.txt", "size": 90,
                      "browser_download_url": "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/{tag}/SHA256SUMS.txt"}}
                ]
            }}"#,
            tag.trim_start_matches('v')
        );
        parse_manifest(json.as_bytes()).unwrap()
    }

    #[test]
    fn version_parsing_and_ordering() {
        assert_eq!(
            ParsedVersion::parse_plain("0.2.0").unwrap(),
            ParsedVersion(0, 2, 0, 0)
        );
        assert_eq!(
            ParsedVersion::parse_tag("v1.10.3").unwrap(),
            ParsedVersion(1, 10, 3, 0)
        );
        assert!(ParsedVersion(0, 2, 0, 0) > ParsedVersion(0, 1, 9, 0));
        assert!(ParsedVersion::parse_plain("0.2").is_err());
        assert!(ParsedVersion::parse_plain("0.2.0-beta").is_err());
        assert!(ParsedVersion::parse_plain("01.2.0").is_err());
        assert!(ParsedVersion::parse_plain("0.2.70000").is_err());
        assert!(ParsedVersion::parse_tag("0.2.0").is_err());
        assert!(ParsedVersion::parse_tag("v0.2").is_err());
    }

    #[test]
    fn manifest_only_upgrades_and_binds_urls() {
        let current = ParsedVersion(0, 2, 0, 0);
        let good = manifest_json(
            "v0.3.0",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.3.0/win-taskbar-monitor.exe",
        );
        let info = validate_manifest(&good, current).unwrap().unwrap();
        assert_eq!(info.version, ParsedVersion(0, 3, 0, 0));
        assert_eq!(info.exe_size, 300000);

        // 同版本 / 降级：无更新
        let same = manifest_json(
            "v0.2.0",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.2.0/win-taskbar-monitor.exe",
        );
        assert!(validate_manifest(&same, current).unwrap().is_none());
        let older = manifest_json(
            "v0.1.0",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.1.0/win-taskbar-monitor.exe",
        );
        assert!(validate_manifest(&older, current).unwrap().is_none());

        // URL 未绑定 tag（指向旧 tag / 外站）：拒绝
        let wrong_tag = manifest_json(
            "v0.3.0",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.1.0/win-taskbar-monitor.exe",
        );
        assert!(validate_manifest(&wrong_tag, current).is_err());
        let evil = manifest_json("v0.3.0", "https://evil.example/win-taskbar-monitor.exe");
        assert!(validate_manifest(&evil, current).is_err());
    }

    #[test]
    fn url_whitelist_allows_github_release_chain() {
        for url in [
            UPDATE_LATEST_URL,
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.3.0/win-taskbar-monitor.exe",
            "https://github.com:443/qianxiaer/win-taskbar-monitor/releases/download/v0.3.0/SHA256SUMS.txt",
            "https://release-assets.githubusercontent.com/github-production-release-asset/123/abc?sp=r&sig=xyz",
            "https://objects.githubusercontent.com/github-production-release-asset/123/abc?sig=xyz",
        ] {
            assert!(validate_update_url(url).is_ok(), "should allow {url}");
        }
        let v = validate_update_url(UPDATE_LATEST_URL).unwrap();
        assert_eq!(v.host, "github.com");
        assert_eq!(
            v.path_and_query,
            "/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json"
        );
    }

    #[test]
    fn url_whitelist_rejects_unsafe_urls() {
        for url in [
            "http://github.com/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json",
            "https://evil.example/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json",
            "https://github.com:8443/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json",
            "https://user:pass@github.com/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json",
            "https://github.com/qianxiaer/other-repo/releases/latest/download/latest.json",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/latest/download/latest.json?token=x",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.3.0/evil.exe",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/notatag/win-taskbar-monitor.exe",
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/latest/download/%2e%2e/latest.json",
            "https://release-assets.githubusercontent.com.evil.example/abc",
            "https://github.com\\@evil.example/x",
        ] {
            assert!(validate_update_url(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn redirect_resolution_stays_in_whitelist() {
        let next = resolve_redirect(
            UPDATE_LATEST_URL,
            "https://github.com/qianxiaer/win-taskbar-monitor/releases/download/v0.3.0/latest.json",
        )
        .unwrap();
        assert!(next.contains("/v0.3.0/"));
        let cdn = resolve_redirect(
            &next,
            "https://release-assets.githubusercontent.com/abc?sig=1",
        )
        .unwrap();
        assert!(cdn.starts_with("https://release-assets.githubusercontent.com/"));
        assert!(resolve_redirect(UPDATE_LATEST_URL, "https://evil.example/x").is_err());
        assert!(resolve_redirect(UPDATE_LATEST_URL, "http://github.com/x").is_err());
        assert!(resolve_redirect(UPDATE_LATEST_URL, "//evil.example/x").is_err());
        let root_rel = resolve_redirect(
            UPDATE_LATEST_URL,
            "/qianxiaer/win-taskbar-monitor/releases/download/v0.3.0/latest.json",
        )
        .unwrap();
        assert!(root_rel.starts_with("https://github.com/"));
    }

    #[test]
    fn sha256sums_parser_and_cross_check() {
        let h = "a".repeat(64);
        let content = format!("{h}  win-taskbar-monitor.exe\n# comment\nbad line\n");
        assert_eq!(expected_exe_sha256(&content, Some(&h)).unwrap(), h);
        assert!(expected_exe_sha256(&content, Some(&"b".repeat(64))).is_err());
        assert!(expected_exe_sha256("no entries", None).is_err());

        let star = format!("{} *./win-taskbar-monitor.exe\n", "C".repeat(64));
        assert_eq!(
            parse_sha256sums(&star)
                .get("win-taskbar-monitor.exe")
                .unwrap(),
            &"c".repeat(64)
        );
        let traversal = format!("{}  ../win-taskbar-monitor.exe\n", "d".repeat(64));
        assert!(parse_sha256sums(&traversal).is_empty());
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn wait_pid_parsing() {
        assert_eq!(parse_wait_pid(["exe", "--wait-pid", "1234"]), Some(1234));
        assert_eq!(parse_wait_pid(["exe", "--wait-pid=42"]), Some(42));
        assert_eq!(parse_wait_pid(["exe"]), None);
        assert_eq!(parse_wait_pid(["exe", "--wait-pid", "0"]), None);
        assert_eq!(parse_wait_pid(["exe", "--wait-pid", "abc"]), None);
    }

    fn build_minimal_pe_with_version(major: u16, minor: u16, patch: u16, build: u16) -> Vec<u8> {
        let mut pe = vec![0u8; 0x600];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
        pe[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes());
        let opt = 0x98;
        pe[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
        pe[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        pe[opt + 112 + 16..opt + 112 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        pe[opt + 112 + 20..opt + 112 + 24].copy_from_slice(&0x200u32.to_le_bytes());
        let sec = 0x188;
        pe[sec..sec + 5].copy_from_slice(b".rsrc");
        pe[sec + 8..sec + 12].copy_from_slice(&0x200u32.to_le_bytes());
        pe[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        pe[sec + 16..sec + 20].copy_from_slice(&0x200u32.to_le_bytes());
        pe[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes());
        let r = 0x200;
        pe[r + 14..r + 16].copy_from_slice(&1u16.to_le_bytes());
        pe[r + 16..r + 20].copy_from_slice(&16u32.to_le_bytes());
        pe[r + 20..r + 24].copy_from_slice(&0x8000_0020u32.to_le_bytes());
        pe[r + 0x20 + 14..r + 0x20 + 16].copy_from_slice(&1u16.to_le_bytes());
        pe[r + 0x20 + 16..r + 0x20 + 20].copy_from_slice(&1u32.to_le_bytes());
        pe[r + 0x20 + 20..r + 0x20 + 24].copy_from_slice(&0x8000_0040u32.to_le_bytes());
        pe[r + 0x40 + 14..r + 0x40 + 16].copy_from_slice(&1u16.to_le_bytes());
        pe[r + 0x40 + 16..r + 0x40 + 20].copy_from_slice(&0x0409u32.to_le_bytes());
        pe[r + 0x40 + 20..r + 0x40 + 24].copy_from_slice(&0x60u32.to_le_bytes());
        pe[r + 0x60..r + 0x64].copy_from_slice(&0x1080u32.to_le_bytes());
        pe[r + 0x64..r + 0x68].copy_from_slice(&0x80u32.to_le_bytes());
        let ffi = r + 0xA8;
        let ms = ((major as u32) << 16) | (minor as u32);
        let ls = ((patch as u32) << 16) | (build as u32);
        pe[ffi..ffi + 4].copy_from_slice(&0xFEEF_04BDu32.to_le_bytes());
        pe[ffi + 8..ffi + 12].copy_from_slice(&ms.to_le_bytes());
        pe[ffi + 12..ffi + 16].copy_from_slice(&ls.to_le_bytes());
        pe
    }

    #[test]
    fn pe_version_verification_works() {
        let pe = build_minimal_pe_with_version(0, 3, 0, 0);
        assert!(verify_pe_bytes_version(&pe, ParsedVersion(0, 3, 0, 0)).is_ok());
        assert!(verify_pe_bytes_version(&pe, ParsedVersion(0, 3, 1, 0)).is_err());
        assert!(
            verify_pe_bytes_version(b"<html>not found</html>", ParsedVersion(0, 3, 0, 0)).is_err()
        );
    }
}
