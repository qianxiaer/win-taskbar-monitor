# Windows 11 任务栏系统状态栏 (win-taskbar-monitor)

在 Windows 11 任务栏上显示系统状态的桌面工具，Rust 实现。

- 技术栈：Rust (edition 2021) · windows crate · Direct2D / DirectWrite · NVML · PDH · WMI
- 目标系统：Windows 11，支持 Per-Monitor DPI v2
- 配置路径：`%APPDATA%\WinTaskbarMonitor\config.json`
- 自启注册表：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` -> `WinTaskbarMonitor`

架构与功能细节见 [ARCHIVE.md](ARCHIVE.md)。

> 本仓库由自建 Gitea 迁移至 GitHub（快照迁移，历史未保留）。
