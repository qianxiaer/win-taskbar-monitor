# Windows 11 任务栏系统状态栏 (win-taskbar-monitor)

## 1. 基本信息

| 项目属性 | 内容 |
| --- | --- |
| **项目名称** | `win-taskbar-monitor`（Windows 11 任务栏系统状态栏） |
| **归档日期** | `2026-12-17` |
| **技术栈** | Rust (`edition = "2021"`, `rustc 1.100.1`) · `windows 0.58` · Direct2D / DirectWrite · NVML · PDH · WMI |
| **目标系统** | Windows 11 家庭版 (`10.0.26300`)，支持 Per-Monitor DPI v2 |
| **发布产物** | `target\release\win-taskbar-monitor.exe` (`257.5 KB`) |
| **配置路径** | `%APPDATA%\WinTaskbarMonitor\config.json` |
| **自启注册表** | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` -> `WinTaskbarMonitor` |

## 2. 核心功能与技术架构

- **任务栏无缝贴合**：自动追踪 `Shell_TrayWnd` 与右下角托盘图标区 `TrayNotifyWnd`，将透明分层窗口（`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`）锚定在托盘小图标左侧并垂直居中；监听 `TaskbarCreated` 在 `explorer.exe` 重启后自动重绑定。
- **实时硬件采集**：
  - **CPU 占用**：`GetSystemTimes` 两次采样差值计算。
  - **运行内存**：`GlobalMemoryStatusEx` 获取占用率、已用/总容量（GB）。
  - **GPU 状态**：运行时动态加载系统 `nvml.dll`（`nvmlDeviceGetUtilizationRates` / `nvmlDeviceGetTemperature` / `nvmlDeviceGetMemoryInfo`）直读占用率、温度与显存；非 NVIDIA 设备自动降级为 PDH `\GPU Engine(*)\Utilization Percentage`。
  - **温度监测**：优先探测 `root\LibreHardwareMonitor` / `root\OpenHardwareMonitor` WMI CPU 温度，默认使用免内核驱动的 Windows PDH `\Thermal Zone Information(*)\Temperature`（本机实测 `\_TZ.TZ01`）。
- **Direct2D 原生渲染**：`ID2D1DCRenderTarget` + 32-bit DIB + `UpdateLayeredWindow` 合成，启用 `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` 灰度抗锯齿与 `alpha = 0.005` 命中底色；自动同步 Windows `SystemUsesLightTheme` 深浅主题，高负载（`>=85%` / `>=95%`）与高温（`>=75°C` / `>=85°C`）自动琥珀橙/警示红高亮；全屏应用或演示模式下自动隐藏。
- **交互与开机自启**：支持左键单击状态栏或通过右键菜单快捷打开 Windows 任务管理器；右键弹出原生菜单，支持切换**双行紧凑 / 单行精简**模式、刷新频率（`1s / 2s / 5s`）、水平位置微调（`±10px`）、开关**开机自启动**（首次运行自动启用并支持路径变更自愈）以及安全退出。

## 3. 目录与源码结构

```text
C:\Users\Administrator\Documents\antigravity\win-taskbar-monitor\20261217_091735\
├── Cargo.toml                  # 工程配置与 Release 体积优化 (opt-level="z", lto=true, strip=true)
├── ARCHIVE.md                  # 本归档文档
├── target\release\win-taskbar-monitor.exe
└── src\
    ├── main.rs                 # 单实例互斥锁、Per-Monitor DPI v2 初始化、入口与采集测试
    ├── config.rs               # 本地 JSON 配置持久化与 HKCU Run 开机自启读写
    ├── taskbar.rs              # Shell_TrayWnd / TrayNotifyWnd 定位、全屏检测与主题读取
    ├── renderer.rs             # Direct2D + DirectWrite 离屏透明渲染与 UpdateLayeredWindow 输出
    ├── window.rs               # 无边框透明窗口消息循环、左键单击打开任务管理器、悬停状态与右键菜单
    └── metrics\
        ├── mod.rs              # 后台采集线程与 MetricsSnapshot 快照分发
        ├── cpu_mem.rs          # GetSystemTimes + GlobalMemoryStatusEx 采集
        ├── gpu.rs              # nvml.dll 动态加载采集与 PDH GPU 降级
        └── thermal.rs          # LibreHardwareMonitor WMI 优先探测 + PDH ThermalZone 采集
```

## 4. 构建与运行命令

```powershell
# 运行单元测试（实机采集 + 任务栏坐标校验）
cargo test -- --nocapture

# 构建发布版可执行文件（无控制台黑窗）
cargo build --release

# 独立启动发布版程序
Start-Process explorer.exe -ArgumentList '"C:\Users\Administrator\Documents\antigravity\win-taskbar-monitor\20261217_091735\target\release\win-taskbar-monitor.exe"'
```

## 5. 实测验收记录（2026-12-17）

- **编译与测试**：`cargo test -- --nocapture` **2 passed, 0 failed**；`cargo build --release` 0 error / 0 warning，产物大小 `257.5 KB`。
- **实机采集数据**：`Intel Core i5-9300H`、`15.88 GB` RAM、`NVIDIA GeForce GTX 1660 Ti`（6 GB 显存，NVML 占用/温度/显存直读正常）、ACPI `ThermalZone` 温度正常。
- **坐标与视觉验收（120 DPI）**：`Shell_TrayWnd=[0, 1380, 2560, 1440]`、`TrayNotifyWnd=[2039, 1380, 2560, 1440]`，程序窗口 `WinTaskbarMonitorClass` 位于 `[1738, 1385, 2031, 1435]`，贴合右下角托盘小图标左侧且透明无黑底。
- **常驻与自启验证**：后台进程实测常驻内存 `WorkingSet 74.04 MB`，注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WinTaskbarMonitor` 已写入对应 `.exe` 绝对路径。

## 6. 维护与清理说明

- **彻底退出与关闭自启**：右键任务栏状态栏取消勾选「开机自启动」并点击「退出状态栏监控」即可；或通过 PowerShell 清理：
  ```powershell
  Get-Process -Name "win-taskbar-monitor" -ErrorAction SilentlyContinue | Stop-Process -Force
  Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "WinTaskbarMonitor" -ErrorAction SilentlyContinue
  ```
- **后续可扩展项**：
  - [ ] 如需展示 CPU 核心级细分温度，后台运行 LibreHardwareMonitor 即可自动接管 `LHM` 传感器源
  - [ ] 按需扩展右键菜单增加网络上传/下载速率或磁盘 I/O 监控项
