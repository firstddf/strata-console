# Changelog

## 0.0.4 (2026-12-26)

- 修复：点【加载】【重启】【启动】后界面卡死（锁饥饿）。根因=服务工人线程全程握着
  `state` 锁跑完整个操作（unload / UAC / 健康轮询 / 引擎加载），而 UI 每帧抢同一把锁
  渲染 → 窗口停摆。改为：工人线程短暂加锁克隆 `api`/`config` 并取出 `child`，**锁外**
  执行操作（抽出 `run_service_verb`），再短暂加锁回填结果；`RouterApi` 加 `Clone`。
- 状态刷新线程（5s）同样改为无锁采集（克隆 `api`/`config` 调 `status::collect_status`）
  + 加锁回填（新增 `apply_status`），消除每 5 秒一次的周期性顿挫。
- 效果：操作期间界面保持响应；`busy` 置位使全部操作按钮置灰、继续点击无效（沿用既有
  busy 逻辑，卡死修复后即可正常显示生效）；完成后恢复并显示结果。
- 版本 0.0.4：GitHub Release `v0.0.4` 附 exe 与 `strata-router-template.zip`。

## 0.0.3 (2026-12-25)

- 修复：「另存为参数文件」必败——包含判断拿保存对话框路径去比 `canonicalize()` 返回的
  Windows `\\?\` verbatim 前缀形式，`starts_with` 恒 false。改为目标**父目录** canonicalize 后
  与 presets 目录做组件级比较（单测 `save_as_requires_presets_dir`）；错误消息改显普通路径。
- 新增：监控代理（`dashboard_server.py`，9933）自启——控制台启动时与【监控面板】按钮点击
  探活 `/api/ping`，不活即拉起代理（取代 PS 时代 launcher 的按需拉起；桌面快捷方式/
  launcher 脚本保留作备用入口）。
- 同步 router/ 模板：监控每日/每月统计（`dashboard_server.py`、`monitor.html`）。
- 版本 0.0.3：GitHub Release `v0.0.3` 附 exe 与 `strata-router-template.zip`。

## 0.0.2 (2026-12-25)

- 新增 `router/` 服务端模板（脱敏）：服务脚本（`run-strata-router.bat`、
  `strata-router.ps1/.cmd`、`install-strata-router.ps1`、`sync-dsh-context.ps1`、
  `restart-once.ps1`）、监控页（`monitor.html` + `dashboard_server.py`）、路由配置示例
  （`strata-router.example.json`、`strata-router-ctx1m.example.json`）、标准预设（`presets/*.json`）、
  `preset-visibility.json`、`api-key.example.txt`。机器路径换占位符；`.gitignore` 覆盖运行产物；
  README 记配套关系。
- 旧 PowerShell 控制台（`strata-router-gui.ps1`）刻意不收录。
- 截图刷新到当前构建：控制台截图改显掩码 API key 与仅 Shape Engine 版本行；监控截图换当前
  暗色仪表盘（硬件行、KPI 卡、图表）；README 内嵌监控截图。
- 版本 0.0.2：GitHub Release `v0.0.2` 附 exe 与 `strata-router-template.zip`（router/ 模板）。

## 0.01 (2026-12-25)

首个 GitHub 发布：Strata 路由控制台的 Rust 重实现（替代 PowerShell WinForms 控制台）。

- 单便携 exe（egui/eframe + tray-icon）；TCP 握手单实例。
- 最小化 / ✕ 收托盘（任务栏按钮消失、托盘图标作入口）；全局热键 Ctrl+Alt+S 与重复启动亦可唤起。
- 服务控制：启动 / 停止 / 重启（底稿备份写回才生效）、加载 / 卸载模型。
- Qwen4 参数编辑与底稿模型（思考档 / 上下文 / 预填 / MTP / 预留显存）；读取任意路由 JSON 回填；
  另存为参数文件进下拉。
- 模型 + 参数文件下拉按 arch 过滤（qwen4 / nemochonk）；预设显示管理。
- API key 显示/复制、Base URL 复制。
- 监控打开网页 `http://<host>:9933/`。
- 两个独立自启开关：服务开机自启（计划任务）与控制台登录后自启缩托盘（HKCU Run）。
- 首运行设置：目录浏览按钮 + 权限提示；响应式布局。
- 托盘图标仅在 exe 以 Medium 完整性运行时渲染（部署到普通目录；见 README「目录权限」）。