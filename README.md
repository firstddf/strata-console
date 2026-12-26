# Strata 路由控制台（Rust）

[![version](https://img.shields.io/badge/version-0.0.4-blue)]()
[![license](https://img.shields.io/badge/license-MIT-green)](LICENSE)

Strata 路由控制台的独立 Rust 实现：单 exe（egui/eframe + 系统托盘），替代原 PowerShell WinForms 控制台
（`strata-router-gui.ps1`）。可移植配置（Strata 程序目录 / 模型目录走配置文件或命令行，不写死本机路径），
跨平台进程管理（Windows 计划任务或直接 spawn）。

> **English abstract**: Standalone Rust re-implementation of the Strata router console — a single
> portable exe (egui/eframe + system tray) replacing the PowerShell WinForms console. Portable config
> (Strata/model directories via config or CLI), cross-platform process management (Windows scheduled
> task or direct spawn), single-instance, tray/minimize-to-tray, Qwen4 parameter editing, presets,
> monitor web page (with proxy auto-start), autostart toggles.

## 功能

- **状态显示**：路由 /health、/v1/models、/v1/status、/metrics、engine 进程、GPU 显存、版本信息、实际加载参数。
- **服务控制**：启动 / 停止 / 重启（底稿备份写回才生效）/ 加载模型 / 卸载模型。
- **Qwen4 参数编辑**：思考档（off/low/high/xhigh）、上下文（128K–1M）、预填（4096/8192/16384）、MTP 开关、预留显存；底稿模型（改动只进底稿，启动/重启才备份写回）；读取任意配置 JSON 回填；另存为参数文件进下拉。
- **模型 / 参数文件下拉**按 arch 过滤（qwen4 / nemochonk）；预设显示管理（preset-visibility.json）。
- **API key 显示/复制、Base URL 复制**。
- **监控面板**：打开浏览器到监控网页 `http://<host>:9933/`；启动时与按钮点击都会探活
  `/api/ping`，9933 代理（`dashboard_server.py`）不在则自动拉起（桌面旧快捷方式/
  `strata-router-monitor.ps1` 仍作备用入口，共用同一探活判据，不会重复拉起）。
- **两个独立自启开关**：「开启服务」= 任务计划 `\StrataRouter` 开机自启开/关（不停当前实例）；「自动启动程序」= 登录后自启并缩托盘（HKCU Run）。
- **托盘**：最小化 / ✕ 收进托盘（任务栏按钮消失、托盘图标作入口）；托盘菜单「打开控制台 / 退出」。
- **单实例**：重复启动唤起已运行实例（TCP 握手）。
- **全局热键** `Ctrl+Alt+S` 唤起窗口（托盘图标不渲染时的保底）。
- **首运行设置**：目录浏览按钮 + 权限提示；响应式布局适应窗口。

## 截图

![控制台](screenshots/final.png)

![监控面板](screenshots/shot-mon.png)

## 安装与运行

1. 构建：`cargo build --release`（产物 `target\release\strata-console.exe`）。
2. **部署到普通（Medium 完整性）目录运行**——见下文「目录权限」：
   ```powershell
   Copy-Item target\release\strata-console.exe "$env:LOCALAPPDATA\StrataConsole\" -Force
   ```
3. 运行 `%LOCALAPPDATA%\StrataConsole\strata-console.exe`（或桌面快捷方式）。首次运行弹出设置对话框（目录浏览 + 保存/跳过）。

### 目录权限 / 完整性级别（重要）

若 exe 位于带 **Low Mandatory Level** ACE 的目录（如 `D:\mt-tool`，volta-forever-win 所需），进程以 Low IL
运行 → UIPI 拦截 `Shell_NotifyIcon`（`NIM_ADD` err=5）→ **托盘图标不渲染**。`icacls /setintegritylevel`
对 Low 树文件通常 Access denied。**解法：构建产物留在原目录，运行/自启/快捷方式指向部署副本**
（`%LOCALAPPDATA\StrataConsole`，Medium IL，托盘正常）。每次 `cargo build --release` 后重新拷贝部署。

## 配置

- `strata-console.json`（exe 旁，portable）：`strata_dir` / `router_dir` / `models_dir` / `host` / `port`。
- 命令行覆盖：`--config/--strata-dir/--router-dir/--models-dir/--host/--port/--api-key/--tray`。
- `gui-settings.json`：两个自启开关状态。
- 路由配置 `strata-router.json`、预设 `presets/*.json`、`preset-visibility.json`、`api-key.txt` 均在 `router_dir` 下。

## router/ 目录（服务端模板）

控制台只管 GUI；它管理的服务与配置侧在 `router/` 子目录（模板，已脱敏）：
服务入口脚本（`run-strata-router.bat`、`strata-router.ps1/.cmd`、`install-strata-router.ps1`、
`sync-dsh-context.ps1`、`restart-once.ps1`）、监控面板（`monitor.html` + `dashboard_server.py`，9933 端口）、
路由配置与预设示例（`strata-router.example.json`、`presets/*.json`）、`api-key.example.txt`。

把 `router/` 复制到本机任意位置作为 `router_dir`（首运行设置里填），按 [router/README.md](router/README.md)
替换占位路径（`<STRATA_DIR>` / `<MODELS_DIR>` / `<USERPROFILE>` / `<ROUTER_DIR>`），
复制 `api-key.example.txt` 为 `api-key.txt` 并填入密钥。旧 PowerShell 控制台（`strata-router-gui.ps1`）
未收录——本项目已全覆盖其功能。

## 已知差异（vs PowerShell 控制台）

- 监控面板改为打开网页（9933），非内嵌视图。
- 托盘图标在部分 shell 不渲染（见「目录权限」）；保底：任务栏/热键/单实例唤起。
- JSON 缩进、Base URL host、nemochonk 参数编辑范围等细节差异见提交记录。

## 开发

- `smoke-gui.ps1`：无头冒烟脚本。
- 日志：`logs/`（hotkey.log、tray-build.log 等）。
- 测试截图见 `screenshots/`。

## 许可

MIT（见 [LICENSE](LICENSE)）。

## 变更

见 [CHANGELOG.md](CHANGELOG.md)。
