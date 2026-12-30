# CLI 与 UI 功能对齐实施计划（AI 友好 CLI）

## Overview & Context

### 背景与目标

Mihomo Multi 桌面端 UI 与 Tauri IPC 已支持完整的代理管理、容灾、规则、住宅代理链、测速、纯净度、流媒体解锁、连接嗅探、节点可用性分析及全量配置，但外部 CLI（`mm` / `mm-dev`）目前仅覆盖基础查询、启停端口、订阅列表/更新、节点查询/延迟测速、sysproxy/tun/env/ip/copy/lang/update。

本计划将 UI 已有但 CLI 缺失的功能拆解为 11 个依赖有序的垂直切片（Tracer Bullet），核心原则：

1. **AI 友好、自描述优先**：每一级命令都提供清晰完整的中英双语 `--help`（用途、参数取值范围、互斥约束、示例），全部支持 `--json` 结构化输出，并在收尾切片提供 `mm schema` 导出完整命令树。
2. **复用单一事实来源（SSOT）**：尽量将业务逻辑下沉到 `AppState` / `core/*` 模块，由 `commands.rs`（Tauri IPC）与 `ctl_server.rs`（CLI 控制面）共用，避免双份实现漂移。
3. **保留既有命令兼容**：现有顶层快捷命令（`mm list` / `ls`、`mm enable`、`mm disable`、`mm ip <port>`、`mm test`、`mm sub`、`mm node`、`mm sysproxy`、`mm tun`、`mm env`、`mm copy`、`mm init`、`mm lang`、`mm update`、`mm start`、`mm stop`、`mm status`）全部保持兼容。
4. **控制面与 UI 实时对齐**：
   - 桌面端**运行中**：CLI 经 `ctl_server` 修改数据/配置时，必须同步运行态并向前端广播事件（目前仅存在 `app:language-changed`，本计划在 Slice 10 补齐 `app:config-changed`，端口/订阅/规则/分析等变更同理按需复用/补齐事件），确保打开的 UI 界面与实际状态一致。
   - 桌面端**未运行**：对于 `mm config`（含外观/皮肤字段 `theme`、`acrylicEffect`、`acrylicBlur`、`acrylicOpacity`、`backgroundImage`、`backgroundOpacity` 等），允许直接安全读写数据目录下的 `config.json`（走同样的校验逻辑，保护 `uwp_auto_exempt`、`env_proxy_enabled` 等受控字段），这样即使 UI 未启动也能由 Agent 直接改配置，UI 下次启动会自动加载 `config.json` 中的实际信息。
5. **每步 `mm-dev` 自验证规约**：每个 Slice 完成后，必须先执行 `pnpm dev:cli` 将最新二进制同步安装为 `mm-dev`，再使用 `mm-dev` 对本切片能力进行实跑验证（增改删类验证使用临时测试数据并负责清理还原），同时跑通对应单元测试。

### 明确不在 CLI 范围内（桌面专属交互）

- 窗口最小化/关闭到托盘、重置窗口尺寸、系统通知、拖拽换位/互换交互、系统文件选择器弹窗、文件管理器高亮定位（`open_file_in_folder`）、内嵌嗅探沙箱 WebView（`open_sniffer_webview` / `close_sniffer_webview`）、前端雷达图/时间轴图表渲染。

### 依赖关系总览

```mermaid
flowchart LR
  S01["01 地基重构与缺陷修复"] --> S02["02 内核 / 网络 / 信息"]
  S01 --> S03["03 订阅 CRUD"]
  S01 --> S04["04 端口 CRUD 与容灾"]
  S01 --> S08["08 IP / 纯净度 / 流媒体"]
  S04 --> S05["05 住宅代理与链式出口"]
  S04 --> S06["06 分流规则与共享预设"]
  S02 --> S07["07 延迟缓存与下载测速"]
  S02 --> S09["09 连接 / 嗅探 / 分析"]
  S02 --> S10["10 Config / Bypass / 规则库 / UWP / CLI"]
  S03 & S05 & S06 & S07 & S08 & S09 & S10 --> S11["11 Schema / 文档 / 全量收尾"]
```

---

## Slice 01: CLI 地基整理、既有缺陷修复与双语帮助规范

Status: done
Blocked by: None

### What to build

- 将过大的 `src-tauri/src/bin/mihomo-multi-cli.rs` 按职责拆分为内聚子模块（保留全部既有 CLI 行为与测试），并为后续 `ctl_server` 路由扩展做好模块边界准备。
- 暴露 `ctl_server` 已有路由 `POST /v1/show` 为 `mm show`（唤起桌面端主窗口）。
- 修复现有 `localize_command` 中的全部 4 处已知缺陷并统一双语 `--help` 编写规范。
- 增强 `mm status` 返回与展示字段（复用已有状态字段：版本、核心运行与 PID、控制器端口、监听端口统计、系统代理/TUN/env、语言、网络连接状态等）。

### Acceptance Criteria

- [x] `mm show` 已注册并调用 `POST /v1/show`，支持 `--json` 与中英 `--help`
- [x] 修复 `localize_command` 的 4 处缺陷：
  - `copy` 的帮助匹配改为真实参数 id `print`（`--print`），并修正默认输出说明（省略 `format` 时输出全部格式而非仅 `env`）
  - `ip` 中文简介移除当前尚未支持的“或节点”表述（待 Slice 08 扩展后再恢复准确描述）
  - `test sub` 补齐 `--all` 中文帮助并与英文语义保持一致
  - 补齐 `test port`（含 `--primary`/`--backup`/`--url`/`--timeout`）、顶层 `test` 参数、`sub list`、`node list` 的中文帮助
- [x] `mm status`（表格与 `--json`）输出完整已有的应用与内核关键状态字段
- [x] 保持既有顶层命令与全部单元测试通过；无 Clippy 警告
- [x] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑验证：`mm-dev --help`、`mm-dev --lang zh-CN status --json`、`mm-dev --lang en-US copy --help`、`mm-dev copy <enabled_port> --print`、`mm-dev show`

---

## Slice 02: 内核生命周期、网络状态与基础信息（`core` / `net` / `info` / `restart-admin`）

Status: pending
Blocked by: Slice 01

### What to build

- 将 `start_core`、`stop_core`、`restart_core`、`restart_as_admin`、`get_lan_ip_addresses`、`get_system_network_status`、`check_system_network_status` 中不依赖 `AppHandle` 的逻辑下沉为 `AppState` / `core/*` 共用方法，`commands.rs` 与 `ctl_server` 共用（托盘刷新与事件广播通过可选 `app_handle` 执行）。
- 新增 `ctl_server` 路由与 CLI 子命令：`mm core status|start|stop|restart`、`mm net status|check`、`mm info`（数据目录、控制器地址、LAN IP 列表）、`mm restart-admin`。

### Acceptance Criteria

- [ ] `mm core start|stop|restart|status` 可独立启停/重启 Mihomo 内核而不退出桌面端；重复启动或未运行停止返回清晰语义与非零退出码/友好错误
- [ ] `mm net status` 与 `mm net check` 返回当前/重新检测的系统网络连接状态
- [ ] `mm info` 返回应用数据目录（`app_dir`）、版本与 LAN IP 列表，便于配置 `allowLan` / `selectedLanIp`
- [ ] `mm restart-admin` 正确触发提权重启（或在已提权/不支持平台时返回清晰提示）
- [ ] 所有子命令具备完整中英 `--help`（含参数与示例）与 `--json` 输出
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑验证：`mm-dev core status --json`、`mm-dev net status`、`mm-dev net check --json`、`mm-dev info --json`（如条件允许验证 `mm-dev core restart` 后内核恢复运行且监听端口正常）

---

## Slice 03: 订阅管理完整 CRUD 与自动更新器（`sub`）

Status: pending
Blocked by: Slice 01

### What to build

- 将 `add_remote_profile`、`add_local_profile`、`edit_profile`、`set_profile_enabled`、`delete_profile`、`get_auto_updater_status`、`trigger_auto_update_check` 下沉为共用方法（`AppHandle` 事件通知改为可选）。
- 增强 `mm sub list`（补齐 ID、类型 `remote`/`local`、更新间隔、UA 覆写摘要），新增 `mm sub show <target>`、`add-remote`、`add-local`、`edit`、`enable`、`disable`、`rm`、`auto-update status|check`。

### Acceptance Criteria

- [ ] `mm sub list` 表格与 `--json` 可清晰区分订阅 ID、名称、类型、启用状态、节点数、流量/到期、更新间隔、UA 覆写与最近更新时间；`mm sub show <target>` 返回单个订阅详情（含节点摘要）
- [ ] `mm sub add-remote --name <n> --url <u> [--interval-mins <m>] [--user-agent <ua>]` 与 `mm sub add-local --name <n> --file <path>` 支持按现有规则校验并热重载
- [ ] `mm sub edit <target>`、`enable <target>`、`disable <target>`、`rm <target>` 支持按订阅 ID 或名称匹配；删除不存在订阅、非法 URL、不存在本地文件时返回清晰错误
- [ ] `mm sub auto-update status|check` 可查询后台自动更新器状态与手动触发检查
- [ ] 全部子命令具备完整中英 `--help`（含示例）与 `--json` 输出
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑「创建临时本地 YAML → `sub add-local` → `sub list/show` → `sub edit` → `sub disable/enable` → `sub rm`」闭环，验证结束清理临时文件与测试订阅

---

## Slice 04: 端口监听完整 CRUD、容灾控制与诊断（`port` + `test ports`）

Status: pending
Blocked by: Slice 01

### What to build

- 下沉/复用 `save_port_mapping`、`delete_port_mapping`、`toggle_port_mapping`、`toggle_manual_fallback`、`toggle_port_auto_heal`、`swap_port_fallback`、`swap_port_mapping_ports`、`check_port_available`、`get_next_available_port`、`get_occupied_ports`、`get_drift_reports`、`get_port_fallback_statuses`、`get_port_process_history`、`clear_port_process_history`、`test_all_port_mappings_delay`。
- 新增 `mm port` 命令组（保留顶层 `mm list` / `ls` / `enable` / `disable` 完全兼容）：
  - `mm port list|show <port>`
  - `mm port add` / `edit <port>`（含固定直连端口 `fixed-direct` 的端口/协议/备注编辑）
  - `mm port rm <port>`
  - `mm port enable <port>` / `disable <port>`
  - `mm port fallback <port> auto|manual`（手动锁定备用 / 恢复自动）
  - `mm port auto-heal <port> on|off`
  - `mm port swap-fallback <port>`（互换主备节点）
  - `mm port swap <port_a> <port_b>`（互换两端口的端口号）
  - `mm port check <port>` / `next [--from <p>]` / `occupied`
  - `mm port drift`（配置漂移报告）
  - `mm port fallback-status`（主备/自愈实时状态）
  - `mm port history <port> [clear]`
- 新增 `mm test ports` 批量测试全部已启用端口映射延迟。

### Acceptance Criteria

- [ ] 遵守仓库红线：保存或启用端口前强制执行 `TcpListener::bind` 冲突探测，冲突返回友好错误；热重载优先通过 Mihomo REST API 执行，不无故重启内核
- [ ] 禁止删除固定直连端口 `fixed-direct`；停用/删除绑定了系统代理、TUN 或 env 的端口时无条件联动清理对应接管状态
- [ ] `mm port list` 与 `mm port show <port>` 清晰展示备注、协议、主节点/订阅、备用节点/订阅、链式出口标识、绕过大陆、自愈、手动锁定、规则数量与漂移状态
- [ ] `mm port add/edit` 完整校验订阅与节点存在性、主备不得冲突、端口范围合法性
- [ ] `mm port drift`、`check`、`next`、`occupied`、`history [clear]`、`test ports` 均支持 `--json` 与清晰表格输出
- [ ] 全部子命令具备完整中英 `--help`（含常用参数示例）
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑「`port next` → `port check` → `port add` → `port show` → `port edit` → `port auto-heal` → `port drift` → `port history` → `test ports` → `port rm`」闭环并清理测试端口

---

## Slice 05: 住宅代理与链式出口（`res` + 端口链式参数）

Status: pending
Blocked by: Slice 04

### What to build

- 复用 `validate_residential_proxies`、`validate_residential_proxy_removal`、`probe_residential_chain`、`test_chain_node_exit`，封装为 `ctl_server` 可调用的共用服务方法。
- 新增 `mm res list|show <target>|add|edit <target>|rm <target>|test`（支持测试“节点 → 住宅代理”链路与“节点 → 节点”双跳链路）。
- 在 `mm port add` 与 `mm port edit` 补齐链式出口参数：`--residential <id|name|none>`、`--chain-exit-sub <sub>` + `--chain-exit-node <node>`（或清除参数）。

### Acceptance Criteria

- [ ] `mm res list|show` 与所有报错、日志输出**严格脱敏密码**（不得明文打印 `password`；`--json` 默认脱敏或提供明确提示，编辑时省略 `--password` 保留原密码）
- [ ] 新增/编辑住宅代理时复用现有协议（`http`/`socks5`）、地址、端口、凭据配对校验
- [ ] 删除仍被任何端口引用的住宅代理时必须拒绝并返回引用的端口号
- [ ] `mm res test` 支持两类链路探测：住宅代理链（`--res` + `--sub` + `--node`）与双跳节点链（`--upstream-sub`/`--upstream-node` + `--exit-sub`/`--exit-node`）
- [ ] `mm port add/edit` 配置链式出口时遵循现有约束（如链式端口禁用 `bypassCn` / `autoHeal`，并校验出口与入口不可相同）
- [ ] 全部子命令具备完整中英 `--help` 与 `--json` 输出
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑「`res add` → `res list/show`（确认脱敏）→ `res edit` → `port add --residential` → 验证 `res rm` 被引用拒绝 → `port rm` → `res rm`」闭环并清理测试数据

---

## Slice 06: 分流规则与前后端共享预设服务（`rule`）

Status: pending
Blocked by: Slice 04

### What to build

- 将 `src/constants/presetServices.ts` 中 35 个预设服务的静态元数据（`id`、`name`、`category`、`description`、`domains`、`matchType`、`iconKey`、`color`）抽离为前后端共享 JSON 源文件（单一事实来源 SSOT），Rust 端编译期嵌入，前端 TS 直接导入消费，消除双份维护。
- 新增 `mm rule` 子命令组，覆盖全局规则（`AppConfig.global_rules`）与单端口规则（`PortMapping.rules`）：
  - `mm rule presets [--category <cat>] [--query <q>]`
  - `mm rule list (--global | --port <port>)`
  - `mm rule add (--global | --port <port>) ...`（支持自定义规则与 `--preset <preset_id>` 一键添加）
  - `mm rule edit (--global | --port <port>) <id> ...`
  - `mm rule rm (--global | --port <port>) <id>`
  - `mm rule enable|disable (--global | --port <port>) <id>`
  - `mm rule move (--global | --port <port>) <id> --to <index>`（调整优先级顺序）
  - `mm rule test (--global | --port <port>) <id>`（测试规则目标出口连通性/延迟）

### Acceptance Criteria

- [ ] 前端 `presetServices.ts` 与 Rust 端共用同一份预设服务数据，前端现有构建与测试保持通过
- [ ] 完整支持全部 5 种匹配类型（`domain-suffix`/`domain`/`domain-regex`/`domain-keyword`/`ip-cidr`）与 3 种目标类型（`node`/`port`/`direct`）
- [ ] `--global` 与 `--port <port>` 严格互斥且必选其一；规则变更后立即持久化并热重载 Mihomo
- [ ] 支持按预设服务 ID（如 `openai`、`claude`、`github` 等）添加规则，重复添加预设或非法匹配载荷时给出清晰提示
- [ ] 全部子命令具备完整中英 `--help`（含 5 类匹配类型和 3 类目标的取值说明与示例）与 `--json` 输出
- [ ] 单元测试 + 前端测试（含共享预设数据完整性检查）通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑「`rule presets --category ai` → 全局与端口 `rule add`（预设+自定义）→ `rule list` → `rule move` → `rule disable/enable` → `rule rm`」闭环并清理测试规则

---

## Slice 07: 延迟缓存、测速取消与下载测速（`test` 增强 + `speed`）

Status: pending
Blocked by: Slice 02

### What to build

- 在 `ctl_server` 与 CLI 补齐：`mm test cache`（查看延迟缓存）、`mm test cache clear`（清空缓存）、`mm test cancel`（取消正在进行的延迟测速）。
- 下沉 `test_node_download_speed`、`test_port_download_speed`、`cancel_download_speed_test`（`AppHandle` 进度事件改为可选），新增 `mm speed sources|node|port|cancel`。

### Acceptance Criteria

- [ ] `mm test cache` 支持按关键词/可用状态筛选与 `--json` 输出；`mm test cache clear` 清空缓存；`mm test cancel` 中止当前批次延迟测速
- [ ] `mm speed sources` 列出内置下载测速源（`cloudflare`/`google`/`microsoft`/`ovh` 及 `auto`）
- [ ] `mm speed node <name>` 与 `mm speed port <port>` 支持 `--source`、`--max-bytes`、`--max-duration-ms`、`--json`，遵守内核内置的上下限校验
- [ ] `mm speed cancel` 可取消正在运行的下载测速
- [ ] 全部子命令具备完整中英 `--help`（含单位与默认值说明）
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑 `mm-dev test cache --json`、`mm-dev speed sources --json` 与一次小上限（如 `--max-bytes 1048576 --max-duration-ms 5000`）的下载测速验证

---

## Slice 08: 出口 IP 扩展、IP 纯净度与流媒体解锁（`ip` / `quality` / `unlock`）

Status: pending
Blocked by: Slice 01

### What to build

- 扩展 `mm ip`：保持 `mm ip <port>` 兼容，同时支持 `mm ip direct [--timeout]` 与 `mm ip node <name> [--sub <sub>] [--timeout]`（并同步更新 `ip` 的中英文帮助描述）。
- 新增 `mm quality port <port>` / `mm quality node <name>`（支持 `--retry <source>` 单源重试与 `--timeout`），返回 CleanIP / IPPure 报告及交叉验证结果。
- 新增 `mm unlock port <port>` / `mm unlock node <name>`（支持 `--timeout`），返回流媒体及服务解锁报告。

### Acceptance Criteria

- [ ] 既有 `mm ip <port> [-c] [--timeout]` 调用形式完全向后兼容，新增 `direct` 与 `node` 子模式
- [ ] `mm quality` 支持查看完整纯净度报告以及指定来源重试；端口未启用或核心未运行时返回清晰错误
- [ ] `mm unlock` 输出各项服务的解锁状态与地区摘要（以及 `--json` 完整结构）
- [ ] 全部子命令具备完整中英 `--help` 与 `--json` 输出
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑 `mm-dev ip direct --json` 及已启用端口的 `mm-dev ip <port>`、`mm-dev quality port <port> --json`、`mm-dev unlock port <port> --json` 验证

---

## Slice 09: 活跃连接、嗅探访问日志与节点可用性分析（`conn` / `sniff` / `analytics`）

Status: pending
Blocked by: Slice 02

### What to build

- 新增 `mm conn list [--port <p>] [--query <q>]`、`mm conn close <id>`、`mm conn close-all`（对应 `get_connections` / `close_connection` / `close_all_connections`）。
- 新增 `mm sniff logs [--since-ms <ms>] [--port <p>] [--limit <n>]`（对应 `get_sniffed_access_logs`），方便 AI 从近期访问域名提取候选项并结合 `mm rule add` 生成分流规则。
- 新增 `mm analytics show [--hours <h>]`、`mm analytics weights get|set|reset`、`mm analytics clear`（对应 `get_node_analytics_dashboard` / `get_node_analytics_weights` / `set_node_analytics_weights` / `clear_node_analytics`）。

### Acceptance Criteria

- [ ] `mm conn list` 支持按端口/关键词过滤，清晰展示连接 ID、目标域名/IP、入站端口、匹配规则、代理链、进程名与上下行流量/速度
- [ ] `mm conn close <id>` 与 `mm conn close-all` 正常关闭连接并返回结果
- [ ] `mm sniff logs` 支持时间戳、端口过滤与条数限制，输出结构化域名/目标记录（含 `--json`）
- [ ] `mm analytics show` 展示时间窗内的节点排行、维度得分与异常统计；`weights set` 支持 7 项权重参数并校验合法范围；`weights reset` 恢复默认权重；`clear` 清空分析记录
- [ ] 全部子命令具备完整中英 `--help` 与 `--json` 输出
- [ ] 单元测试 + `ctl_server` 路由测试通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑 `mm-dev conn list --json`、`mm-dev sniff logs --limit 10 --json`、`mm-dev analytics show --hours 24 --json`、`mm-dev analytics weights get --json` 验证

---

## Slice 10: 全局配置（含皮肤字段）、Bypass、规则库、内核升级、UWP 与 CLI 管理

Status: pending
Blocked by: Slice 02

### What to build

- 下沉 `save_config` 完整校验与副作用逻辑为共用方法；引入统一的前后端同步事件 `app:config-changed`（前端 `src/App.tsx` 监听并在收到事件后执行 `fetchConfig()`，实时对齐包括皮肤字段在内的全部配置）。
- 新增 `mm config list|get [key]|set <key> <value>`：
  - 覆盖 `AppConfig` 全部标量与可选字段，**包含外观/皮肤字段**：`theme`、`acrylicEffect`、`acrylicBlur`、`acrylicOpacity`、`backgroundImage`、`backgroundOpacity`，以及 `controllerPort`、`logLevel`、`allowLan`、`selectedLanIp`、`testUrl`、`timeoutMs`、`fallbackInterval`、`fallbackLazy`、`networkCheckIntervalSecs`、`subscriptionUserAgent`、`closeToTray`、`autoLaunch`、`silentStart`、`lightweightMode`、`checkUpdateOnStart`、`systemProxySyncEnv`、`cliAlias` 等。
  - 敏感字段（如 `controllerSecret`）默认脱敏显示，或提供明确控制开关。
  - **支持桌面端未运行时离线读写 `config.json`**：沿用相同校验规则与受控字段保护（不覆盖 `uwp_auto_exempt`、`env_proxy_enabled`、`env_proxy_port` 等由专用命令托管的状态），UI 下次启动时自然加载最新配置。
- 扩展 `mm sysproxy`：新增 `bypass list|add <item>|rm <item>|clear|defaults`、`sync-env on|off`。
- 新增 `mm ruleset info|update`（MRS 规则库信息与更新）。
- 扩展 `mm core`：新增 `check-update`、`upgrade`（下沉 `check_kernel_update` / `upgrade_kernel`）。
- 新增 `mm uwp status|list [--filter all|exempted|unexempted] [--query <q>]|refresh|exempt-all|clear-all`（仅 Windows，其他平台返回清晰不支持提示）。
- 新增 `mm cli status|alias <name>|install|uninstall|shell-install`。

### Acceptance Criteria

- [ ] `mm config list|get|set` 覆盖 `AppConfig` 全部可直接配置的字段（含皮肤字段 `theme`/`acrylic*`/`background*`）；非法值（端口越界、非法枚举、超时超范围、非法 UA 等）返回清晰错误且不破坏原配置
- [ ] **UI 运行中对齐**：桌面端运行期间通过 `mm config set` 修改任意配置（包括主题/亚克力/壁纸/透明度），后端广播 `app:config-changed`，前端监听后立即刷新并呈现最新配置
- [ ] **UI 离线可用**：桌面端未运行时，`mm config list|get|set` 可直接读写目标数据目录（尊重 `--data-dir` / `MIHOMO_MULTI_DATA_DIR`）的 `config.json`，并保护受控字段不被误改
- [ ] `mm sysproxy bypass` 支持默认列表查看及用户自定义项增删清空（复用现有清洗、去重、排序规则）
- [ ] `mm ruleset info|update`、`mm core check-update|upgrade`、`mm uwp ...`、`mm cli ...` 均支持 `--json` 与中英 `--help`
- [ ] 单元测试（含离线 `config.json` 读写与受控字段保护测试）+ 前端事件监听单测/类型检查通过
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev` 实跑验证只读查询与安全往返修改（如 `config get timeoutMs` → `set` → 恢复原值、皮肤字段读取与恢复、`sysproxy bypass defaults`、`ruleset info`、`uwp status`、`cli status`），以及设置 `MIHOMO_MULTI_DATA_DIR` 临时目录验证离线 `mm-dev config` 读写

---

## Slice 11: AI 自描述 Schema、活文档同步与全量质量门禁收尾

Status: pending
Blocked by: Slice 03, Slice 04, Slice 05, Slice 06, Slice 07, Slice 08, Slice 09, Slice 10

### What to build

- 新增只读自描述命令 `mm schema`，从真实 `clap::Command` 命令树动态导出完整结构化 JSON（所有层级子命令、别名、中英描述、参数类型/默认值/取值范围/互斥约束/示例），确保永不与真实命令漂移（SSOT）。
- 同步更新仓库活文档以反映完整 CLI 能力与架构变更。
- 完成全量质量门禁与 `mm-dev` 端到端回归抽检。

### Acceptance Criteria

- [ ] `mm schema`（支持 `--lang zh-CN|en-US`）动态遍历 `clap::Command` 输出完整 JSON，覆盖所有已实现的一级/二级/三级命令与全局参数；新增单测校验关键子命令均存在于 schema 且描述非空
- [ ] 同步更新 `README.md`、`README.zh-CN.md`（CLI 能力与 AI 配置/schema 介绍）与 `docs/architecture/system-design.md`（控制面路由与 `app:config-changed` 同步机制）
- [ ] 如有新增/拆分核心模块且影响仓库约定，核对 `AGENTS.md` 是否需要同步
- [ ] 执行 `pnpm dev:cli` 后，用 `mm-dev schema --json` 抽检各业务域命令树完整性，确认中英文帮助均无遗漏或错位
- [ ] 完整运行 `pnpm quality` 全阶段通过（格式化、ESLint、TypeScript、Clippy、前后端测试等零警告零错误）
