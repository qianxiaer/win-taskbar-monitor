# 更新日志

## 0.2.0 - 2026-12-28

- 新增检查更新 + 一键重启更新（GitHub Releases 发版）：
  - 启动后后台静默检查（延迟 8 秒，不阻塞渲染），有新版弹窗询问，确认后自动下载、校验、热替换自身 exe 并重启；
  - 右键菜单新增「检查更新（当前 v0.2.0）」与「自动检查更新」开关（配置 `auto_check_update`，默认开）；
  - 校验口径：`latest.json` 清单、资产 URL 精确绑定 tag、逐跳重定向白名单、SHA256SUMS 强制校验、只升不降、PE 内嵌版本校验；任一步失败回滚、不动正在运行的程序；
  - HTTP 走系统 WinHTTP（自动跟随 Windows 系统代理/PAC），零新增运行时依赖（仅加 sha2 做摘要）。
- exe 开始嵌入 Windows 版本资源（build.rs + winresource），文件属性可看版本号。
- GitHub Releases 提供双产物发版：便携单文件（`win-taskbar-monitor.exe`）与免 UAC 标准安装包（`win-taskbar-monitor-v0.2.0-windows-x64-setup.exe`）。
- 纯逻辑（版本比较 / URL 白名单 / SHA256SUMS 解析 / PE 版本校验）抽到 `src/update_logic.rs`，可在 Linux 跑单测；windows 依赖改为目标限定。

## 0.1.0

- 首个版本：Windows 11 任务栏系统状态栏（CPU / 内存 / GPU / 温度 / 网络速度，Direct2D 原生渲染，右键菜单、开机自启）。无更新机制，升级需手动替换 exe。
