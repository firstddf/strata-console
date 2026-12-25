# router/ — Strata 路由服务端模板

本目录是控制台（本仓库主程序）所管理的**服务与配置侧**，以模板形式提供：
克隆后把本目录复制到本机任意位置作为 `router_dir`（控制台首运行设置里填），
再把下面的占位路径替换成你机器的实际路径。控制台本身可移植（不写死本目录路径）。

## 文件清单

| 文件 | 用途 |
|---|---|
| `run-strata-router.bat` | 服务入口（计划任务执行它）：同步 DSH 上下文 → 启动 Strata `server.py`（9931） |
| `strata-router.cmd` / `strata-router.ps1` | 命令行控制入口（status/start/stop/restart/load/unload/key/logs/service-on/off） |
| `install-strata-router.ps1` | 提权安装：注册计划任务 `\StrataRouter`（SYSTEM/开机）+ 防火墙 9931 |
| `sync-dsh-context.ps1` | 服务启动时把 DSH desktop profile 的 strata contextWindow 同步为当前 `--max-context` |
| `restart-once.ps1` | 一次性重启（停任务 → 释放 9931 → 起任务） |
| `monitor.html` + `dashboard_server.py` | 监控面板（9933）：代理聚合 9931 的 /health 等；`python dashboard_server.py` 启动 |
| `strata-router.example.json` | 路由配置示例（复制为 `strata-router.json` 后改路径） |
| `strata-router-ctx1m.example.json` | 1M 上下文档位示例（与上者仅 `--max-context` 不同） |
| `presets/*.json` | 参数文件预设（qwen4 五档 + nemochonk 三档；控制台「参数文件」下拉读这里） |
| `preset-visibility.json` | 预设显示/隐藏状态 |
| `api-key.example.txt` | API key 示例（复制为 `api-key.txt` 并填入密钥；真钥已 gitignore） |

## 脱敏占位符

配置与脚本中的机器路径已替换为占位符：

| 占位符 | 含义 | 对应控制台配置字段 |
|---|---|---|
| `<ROUTER_DIR>` | 本模板的部署目录（服务运行处） | `router_dir` |
| `<STRATA_DIR>` | Strata 安装根（含 `control\python`、`control\serve`） | `strata_dir` |
| `<MODELS_DIR>` | 模型库根（含 `models\`、`packs\`） | `models_dir` |
| `<USERPROFILE>` | Strata 引擎组件所在的 Windows 用户目录 | —（bat 里的 `STRATA_USER`） |

替换方法：

- **JSON 配置与预设**：全局替换上述占位符为实际路径；`api_key` 为 `CHANGE_ME`。
- **`run-strata-router.bat`**：改顶部 `STRATA_DIR` / `STRATA_USER` 两行（`ROOT` 走 `%~dp0` 自定位，不用改）。
- **`dashboard_server.py`**：读环境变量 `STRATA_DIR`（默认 `C:/Strata`）。
- **`install-strata-router.ps1`**：`$root` 自动取自脚本所在目录，不用改。

## 启动服务（Windows）

1. 按上表改路径；复制 `api-key.example.txt` → `api-key.txt` 填入密钥；复制 `strata-router.example.json` → `strata-router.json`。
2. 提权运行：`powershell -ExecutionPolicy Bypass -File install-strata-router.ps1`（注册任务 + 防火墙，写 `admin-install-result.txt`）。
3. 控制台的「启动服务」驱动同一计划任务；或直接 `strata-router.cmd start`。
4. 监控：`python dashboard_server.py`，打开 `http://127.0.0.1:9933/`。

## 未收录（本机痕迹/历史件）

`logs\`、`backups\`、`gui-settings.json`、一次性脚本（`rebuild-*`、`retire-llama-tasks-*`、
`restart-vram8g`、`upgrade-phase-b`）、`presets\archive\` 与 `qwen4-custom-*`（本机实验档），
以及旧版 PowerShell 控制台 `strata-router-gui.ps1`——本仓库的 Rust 控制台已全覆盖其功能。