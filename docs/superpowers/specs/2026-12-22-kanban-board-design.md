# 任务看板（Kanban）设计

本设计把 Hermes Desktop（Electron）的看板插件能力搬进 hermes-desktop-lite：在 Lite 内以覆盖层面板展示网关看板（列、任务卡、任务详情），复用网关已有的 `/api/plugins/kanban/*` REST 接口，不新增网关后端。

## 背景

网关侧 `plugins/kanban/dashboard/plugin_api.py` 已经提供完整看板 REST：

| 接口 | 用途 |
| --- | --- |
| `GET /api/plugins/kanban/boards` | 列出全部看板（slug、名称、计数、是否当前） |
| `GET /api/plugins/kanban/board?board=<slug>` | 返回按状态分列的任务列表（列：triage / todo / scheduled / ready / running / blocked / review / done） |
| `GET /api/plugins/kanban/tasks/{id}?board=<slug>` | 返回任务详情（task、comments、events、links、link_tasks、runs、attachments） |
| `GET /api/plugins/kanban/tasks/{id}/log?board=<slug>&tail=16384` | 返回 worker 日志尾部（`exists` / `content` / `size_bytes` / `truncated`） |
| `POST /api/plugins/kanban/tasks`、`PATCH /tasks/{id}`、`POST /tasks/{id}/comments`、`DELETE /tasks/{id}` | 写操作（新建 / 编辑 / 状态流转 / 评论 / 删除） |
| `POST /api/plugins/kanban/boards`、`PATCH /boards/{slug}`、`DELETE /boards/{slug}` | 看板管理（新建 / 改名与描述与默认目录 / 归档） |
| `POST /api/plugins/kanban/dispatch` | 写操作后踢一次调度器（与官方桌面端 `nudged` 行为一致，失败忽略） |

Lite 已有 `Gateway::api(method, "api/...", params, body)`（本地网关通过 `native-http` 票据鉴权），`cron_tasks.rs` 已经用同一机制访问 `api/cron/jobs`。实测用相同票据可 `200` 拿到 `/api/plugins/kanban/boards`、`/board`、`/tasks/{id}`，写接口同样可用；写请求改走 `Gateway::api_request_builder` 以便把 400/409 的 `detail` 原文显示给用户（`Gateway::api` 的错误会把长 detail 截掉）。

Lite 目前没有看板代码（只有 `toolsets_panel.rs` 里的工具集名字 `kanban`）。

## 目标与非目标

| 类型 | 内容 |
| --- | --- |
| 目标 | Lite 内可打开看板面板：切换看板、查看各列任务卡、打开任务详情、自动刷新 |
| 目标 | 入口：侧栏「任务看板」按钮 + `/kanban` 本地命令；`Esc` 逐级退出（新建/编辑 → 详情 → 看板） |
| 目标 | 写操作：新建任务（标题/描述/负责人/优先级/初始列）、编辑、移动到其它列、添加评论、删除（二次确认） |
| 目标 | 看板管理：头部齿轮打开「看板设置」（名称/描述/默认目录/归档）、加号打开「新建看板」（名称/标识/描述/默认目录），创建后切到新看板 |
| 目标 | 运行日志：详情抽屉按需读取并展示 worker 日志尾部（最多显示末尾 400 行，支持刷新）；无日志时给出明确提示 |
| 目标 | 看板列折叠：空白列默认折叠为窄竖条（状态点/竖排列名/计数/展开箭头），有任务的列默认展开；点击列头或窄条可手动收起/展开，手动状态按「看板 + 列」记住；全部列为空时仍展示折叠列并提示「这个看板还没有任务」 |
| 目标 | 写操作后刷新看板与详情并 nudge 调度器；被后端拒绝时显示可读原因 |
| 目标 | 数据层纯函数可单测（JSON 解析、列标签/颜色、时间、优先级、优先级输入解析、看板标识校验） |
| 目标 | 失败有可读错误，不会静默空白；关闭任何抽屉后把键盘焦点还给看板根节点，保证 `Esc` 逐级退出持续可用 |
| 非目标 | 附件上传/下载、子卡分解（auto-decompose）、AI 细化（specify）、看板导入导出、拖拽改列、恢复已归档看板 |
| 非目标 | 不实现事件 WebSocket 流（先用轮询 8s） |
| 非目标 | 不改网关 `hermes-agent` 代码；不改移动端 |

## 约束

- `/data` 是 NTFS，构建/测试在本机共享 `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target`（与主工作区不共用同一检出，但复用依赖缓存）。
- 新分支 `feat/kanban-board`（基于 `583519d`），与正在进行的 slash 修复（另一工作区）隔离，不 push。
- 看板接口的 `board` 参数一律显式传当前选择的 slug，避免改服务端全局 current board 指针。
- 单二进制 GPUI：不新增依赖，沿用 `gateway.api`、`cx.spawn` 模式。

## 方案

| 方案 | 说明 | 取舍 |
| --- | --- | --- |
| A. 覆盖层面板（推荐） | 参照 `cron_view.rs` / `cron_tasks.rs`：`kanban.rs` 状态与请求、`kanban_view.rs` 渲染、`kanban_data.rs` 数据解析；覆盖层在 `view.rs` 的 `lower` 数组里挂载 | 侵入小，与现有定时任务/智能体面板一致 |
| B. 新标签页类型（像 room tab） | `ChatTab` 加 `kanban:` 前缀，主区域渲染看板 | 体验更原生，但要改 tab 生命周期、选中、快捷键等多处 |
| C. 设置页新增「看板」页 | 放进 `settings_view` 页面列表 | 藏得深，不像工作区功能 |

采用 A。后续若看板成为高频入口，再升级为标签页（B）。

## 结构

| 文件 | 职责 |
| --- | --- |
| `src/kanban_data.rs` | API 路径常量、数据结构、JSON 解析、列/状态/时间/优先级/优先级输入解析等纯函数与单测 |
| `src/kanban.rs` | `Kanban` 状态、打开/关闭、读接口轮询、写操作（新建/编辑/移动/评论/删除）、看板管理（新建/设置/归档）、运行日志加载、焦点归还与 nudge |
| `src/kanban_view.rs` | 覆盖层 UI：头部（标题、看板切换、看板设置、新建看板、新建任务、刷新、关闭）、横向滚动列与卡片、右侧抽屉（看板表单 / 新建表单 / 任务详情（含运行日志） / 编辑表单）与操作区 |
| `src/app.rs` | 挂载模块、`kanban` 字段、断开时重置 |
| `src/view.rs` | `kanban_overlay` 加入 `lower`、`CloseKanban` 动作、键上下文 |
| `src/main.rs` | `CloseKanban` 动作与 `Esc` 绑定 |
| `src/slash_menu.rs` | `LOCAL_COMMANDS` 增加 `kanban`，`run_local_command` 分发到 `open_kanban` |
| `src/i18n/en.rs` | 新增文案的英文映射 |

## 界面

```
┌ 任务看板  [Default] [恋爱话术]     ⟳  ✕ ┐
│ [分诊 0] [待办 0] [就绪 0] [运行中 1] ... │
│ ┌────────┐ ┌────────┐        ┌ 任务详情 ┐ │
│ │ 运行中 1│ │ 受阻 3  │        │ 标题      │ │
│ │┌──────┐│ │┌──────┐│        │ 状态/负责人│ │
│ ││卡片  ││ ││卡片  ││        │ 正文…     │ │
│ │└──────┘│ │└──────┘│        │ 评论/事件 │ │
│ └────────┘ └────────┘        └──────────┘ │
└──────────────────────────────────────────┘
```

列名与官方桌面端 `zh` 保持一致：分诊（triage）、待办（todo）、已排期（scheduled）、就绪（ready）、运行中（running）、受阻（blocked）、审查（review）、完成（done）。优先级与官方一致：`> 0` 显示 `↑ 数字`，`0` 不占位。

## 验收

1. `CARGO_TARGET_DIR=... cargo test --locked --release` 全绿（`kanban_data` 解析/格式化/输入校验单测 + `/kanban` 本地命令单测）。
2. `cargo build --release --locked` 通过。
3. 实机（读）：侧栏入口打开看板，能看到 `default` 看板的 8 个列与 `done` 列 239 张卡；点击卡片能打开详情；切换看板到 `love-prompts` 能看到 `blocked=40` 等任务；`新建任务` 打开表单、`Esc` 逐级退出。
4. 实机（写，在临时看板上验证后清理）：新建任务成功并选中详情；编辑保存后标题/事件更新；移动状态后状态标签与事件更新；发送评论后出现在评论区且输入框清空；删除二次确认后任务移除；后端 400/409 的 `detail` 显示在表单/详情顶部。
5. 实机（看板管理 + 日志，在临时看板/任务上验证后清理）：加号新建看板后出现新标签并切到空看板，非法标识在表单内显示校验错误；齿轮改名称后标签同步更新；归档看板后标签消失并回落到 `default`；空标识/不存在的看板返回可读错误；详情「读取日志」能显示 worker 日志行与字节/行数统计，无日志任务给出「还没有运行日志」；临时看板测试后硬删除，归档与任务数据不残留。
6. 实机（键盘）：新建看板校验失败后第一次 `Esc` 只关抽屉、第二次 `Esc` 关闭看板；关闭表单/详情/编辑后焦点回到看板根节点，`Esc` 逐级退出始终可用。
7. 实机（列折叠）：`default` 看板 7 个空列默认折叠为 40px 窄条，`完成` 列展开且无需横向滚动可见卡片；点击折叠的空列可展开为完整列，再点列头折回；点击 `完成` 列头可折叠为显示 `239` 的窄条，点击窄条可重新展开；切换看板后各自的手动折叠状态独立记忆。
