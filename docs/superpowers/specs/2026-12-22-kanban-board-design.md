# 任务看板（Kanban）设计

本设计把 Hermes Desktop（Electron）的看板插件能力搬进 hermes-desktop-lite：看板作为独立标签页（每个看板一个 tab，标题为看板名）展示在顶部标签栏，侧栏底部「任务看板」是可折叠菜单，展开列出全部看板，点击看板打开或聚焦对应标签页。复用网关已有的 `/api/plugins/kanban/*` REST 接口，不新增网关后端。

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
| 目标 | 看板是独立标签页：每个看板一个 tab（标题为看板名），主区域整页显示列、任务卡、任务详情抽屉，不出现弹窗/遮罩；自动刷新只在该 tab 激活时轮询 |
| 目标 | 入口：侧栏底部「任务看板」折叠菜单（展开状态持久化）；展开后列出所有看板（名称 + 未完成/总数 + 新建任务加号），点击看板打开或聚焦其标签页，点行尾加号切到该看板并打开「新建任务」表单；标题行右侧齿轮打开当前看板设置、加号打开「新建看板」；看板页内不再有顶部工具栏；`/kanban` 本地命令打开当前看板标签；`Esc` 逐级退出看板设置/新建/编辑/任务详情，不关闭标签页本身 |
| 目标 | 写操作：新建任务（标题/描述/负责人/优先级/初始列）、编辑、移动到其它列、添加评论、删除（二次确认） |
| 目标 | 看板管理：侧栏「任务看板」标题行齿轮打开「看板设置」（名称/描述/默认目录/归档）、加号打开「新建看板」（名称/标识/描述/默认目录），创建后切到新看板；在聊天页触发时先切回当前看板标签页再显示抽屉 |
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

采用「标签页 + 侧栏折叠菜单」：`ChatTab` 增加看板类型（`id` 以 `kanban:` 开头、`board` 存看板 slug），主区域在激活看板标签时整页渲染看板；原覆盖层面板（参照 `cron_view.rs` 的 `kanban_overlay` / `kanban_sidebar`）改为 `kanban_page` + 折叠菜单。相比覆盖层，看板与会话平级、可和其它标签并存，不再遮挡聊天与侧栏。

| 方案 | 说明 | 取舍 |
| --- | --- | --- |
| A. 覆盖层面板（已弃用） | 参照 `cron_view.rs` / `cron_tasks.rs` 的浮层面板 | 早期版本采用；遮挡界面，不能和会话并存，已替换为标签页 |
| B. 标签页（采用） | `ChatTab` 增加看板类型，`select_tab` 分流渲染 `kanban_page`；侧栏折叠菜单列出看板 | 与会话平级、可持久化恢复；需改 tab 生命周期、tab_view、palette、sidebar |
| C. 设置页新增「看板」页 | 放进 `settings_view` 页面列表 | 藏得深，不像工作区功能 |

## 结构

| 文件 | 职责 |
| --- | --- |
| `src/kanban_data.rs` | API 路径常量、数据结构、JSON 解析、列/状态/时间/优先级/优先级输入解析等纯函数与单测 |
| `src/kanban.rs` | `Kanban` 状态、标签页打开/聚焦/离开与轮询、读接口、写操作（新建/编辑/移动/评论/删除）、看板管理（新建/设置/归档）、运行日志加载、焦点归还与 nudge |
| `src/kanban_view.rs` | 标签页整页 UI（`kanban_page`）：不再渲染页头工具栏，看板列直接从顶部开始；横向滚动列与任务卡（细边框 + 略亮卡片底色 + 间距形成清晰边界，hover/选中用菜单同色系高亮）；右侧抽屉（看板表单 / 新建表单 / 任务详情（含运行日志） / 编辑表单）；页面/列/卡片背景通过 `workspace_tint` 跟随壁纸与透明度设置；侧栏折叠菜单（`kanban_sidebar` + `kanban_board_row`）：标题行齿轮/加号、每个看板行尾加号 |
| `src/settings.rs` | `ChatTab` 看板类型（`board` 字段、`is_kanban`、`kanban_slug`）与 `Workspace.kanban_expanded` |
| `src/app.rs` | 模块挂载、`select_tab` 进入/离开看板标签、启动恢复、上线刷新、断开时重置 |
| `src/view.rs` | 主区域按激活标签渲染 `kanban_page`（隐藏聊天头/输入框/终端面板）、`CloseKanban` 动作、键上下文 |
| `src/tab_view.rs` / `src/palette.rs` | 看板标签图标与 tooltip/配置徽标隐藏 |
| `src/main.rs` | `CloseKanban` 动作与 `Esc` 绑定 |
| `src/slash_menu.rs` | `LOCAL_COMMANDS` 增加 `kanban`，`run_local_command` 分发到 `open_kanban` |
| `src/i18n/en.rs` | 新增文案的英文映射 |

## 界面

```
顶部标签栏：[会话…] [Default ●] [恋爱话术提示词工程 ●]
┌──────────────────────────────────────────────────┐
│ ┌────────┐ ┌────────┐              ┌ 任务详情 ┐ │
│ │ 待办 6  │ │ 受阻 40 │              │ 标题      │ │
│ │┌──────┐│ │┌──────┐│              │ 状态/负责人│ │
│ ││卡片  ││ ││卡片  ││              │ 正文…     │ │
│ └────────┘ └────────┘              └──────────┘ │
└──────────────────────────────────────────────────┘
侧栏底部：
  任务看板 ▾
   ├ Default 239
   ├ 恋爱话术提示词工程 53
   ├ Chat AI Service 13
   └ Soul Cli 368
```

列名与官方桌面端 `zh` 保持一致：分诊（triage）、待办（todo）、已排期（scheduled）、就绪（ready）、运行中（running）、受阻（blocked）、审查（review）、完成（done）。优先级与官方一致：`> 0` 显示 `↑ 数字`，`0` 不占位。

## 验收

1. `CARGO_TARGET_DIR=... cargo test --locked --release` 全绿（`kanban_data` 解析/格式化/输入校验单测 + `/kanban` 本地命令单测）。
2. `cargo build --release --locked` 通过。
3. 实机（读）：侧栏折叠菜单中的看板打开标签页，能看到 `default` 看板的 8 个列与 `done` 列 239 张卡；点击卡片能打开详情；关闭重开（或点另一看板）切换到 `love-prompts` 能看到 `blocked=40` 等任务；侧栏看板行尾加号切到该看板并打开「新建任务」表单、`Esc` 逐级退出抽屉。
4. 实机（写，在临时看板上验证后清理）：新建任务成功并选中详情；编辑保存后标题/事件更新；移动状态后状态标签与事件更新；发送评论后出现在评论区且输入框清空；删除二次确认后任务移除；后端 400/409 的 `detail` 显示在表单/详情顶部。
5. 实机（看板管理 + 日志，在临时看板/任务上验证后清理）：侧栏标题行加号新建看板后出现新标签并切到空看板，非法标识在表单内显示校验错误；看板设置齿轮改名称后标签同步更新；归档看板后标签消失并回落到 `default`；空标识/不存在的看板返回可读错误；详情「读取日志」能显示 worker 日志行与字节/行数统计，无日志任务给出「还没有运行日志」；临时看板测试后硬删除，归档与任务数据不残留。
6. 实机（键盘）：新建看板校验失败后第一次 `Esc` 只关抽屉、看板标签仍保留；关闭表单/详情/编辑后焦点回到看板根节点，`Esc` 逐级退出始终可用；`Esc` 不关闭标签页（由 `Ctrl+W` 或标签关闭按钮负责）。
7. 实机（列折叠）：`default` 看板 7 个空列默认折叠为 40px 窄条，`完成` 列展开且无需横向滚动可见卡片；点击折叠的空列可展开为完整列，再点列头折回；点击 `完成` 列头可折叠为显示 `239` 的窄条，点击窄条可重新展开；切换看板后各自的手动折叠状态独立记忆。
8. 实机（标签页 + 折叠菜单）：侧栏底部「任务看板」折叠时只显示标题与箭头，展开后列出 4 个看板及计数；点击某看板在顶部标签栏新建/聚焦同名标签，主区域为整页看板、无遮罩无聊天输入框；再点同一看板不重复建标签；看板切换只走侧栏折叠菜单，看板页内不再有任何顶部工具栏或空白横条（列直接从标签栏下方开始）；`Ctrl+W` 关闭看板标签回到聊天标签；重启后激活的看板标签能恢复并加载；关闭最后一个看板标签后回到聊天，刷新与轮询停止。
9. 实机（侧栏操作 + 卡片边界 + 透明度）：侧栏「任务看板」标题行右侧显示齿轮（看板设置）与加号（新建看板），每个看板行尾显示计数与加号；点某看板行尾加号会打开/切到该看板标签页并直接弹出「新建任务」表单（对非当前看板同样生效）；任务卡有 1px 细边框、略亮底色和 `gap_2` 间距，卡片之间边界清晰；有壁纸/主题背景时看板页背景透明、列与卡片半透明且跟随窗口透明度设置，无壁纸时铺画布色；选中卡片用 `SELECTED` 底色 + `ACCENT` 边框。
