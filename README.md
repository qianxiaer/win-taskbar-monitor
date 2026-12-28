# Windows 11 任务栏系统状态栏 (win-taskbar-monitor)

在 Windows 11 任务栏上显示系统状态的桌面工具，Rust 实现。

- 技术栈：Rust (edition 2021) · windows crate · Direct2D / DirectWrite · NVML · PDH · WMI
- 目标系统：Windows 11，支持 Per-Monitor DPI v2
- 配置路径：`%APPDATA%\WinTaskbarMonitor\config.json`
- 自启注册表：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` -> `WinTaskbarMonitor`

架构与功能细节见 [ARCHIVE.md](ARCHIVE.md)。

> 本仓库由自建 Gitea 迁移至 GitHub（快照迁移，历史未保留）。

## 检查更新

- 启动后后台静默检查 GitHub Releases 最新版，有新版弹窗询问，确认后自动下载、校验（SHA256SUMS + PE 版本）、热替换 exe 并重启；失败保持当前版本不变。
- 右键菜单可手动「检查更新」，或关掉「自动检查更新」（配置 `auto_check_update`）。
- 更新源固定为本仓库 Release 的 `latest.json`；0.1.0 无更新机制，首次升级需手动下载替换。
