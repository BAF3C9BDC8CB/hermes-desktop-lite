# Hermes Desktop Lite 斜杠命令补全设计

本设计把 Lite 的 `/` 命令菜单从写死的白名单改为以网关 `commands.catalog` 的元数据为权威，并补齐桌面端应展示的命令。实施分三期：M1（数据驱动菜单与可远程执行的命令）、M2（客户端本地动作）、M3（提示与移动端同步）。本文件覆盖全部三期，M1 进入本次实施。

## 背景

Lite 每次输入 `/` 都会拉取网关的 `commands.catalog`（`slash_menu.rs` 的 `request_slash`），响应里已经带有每条命令的 `desktop`、`slash_exec`、`argument_mode`、`desktop_subcommands`、`sub`、`canon`、`retired` 字段。当前客户端只保留了 3 类内容：

| 来源 | 处理 |
| --- | --- |
| `LOCAL_COMMANDS`（18 条） | 直接进菜单并本地处理 |
| `REMOTE_COMMANDS`（11 条） | 仅这些名字允许 `slash.exec`，其余全部丢弃 |
| `skills` / `User commands` / `Plugin commands` | 原样展示 |

因此网关实测的 31 条 `desktop=null` 命令（14 条 `slash_exec=true`、17 条 `slash_exec=false`）没有进入菜单；`slash_result` 不处理 `type: send` 等指令；别名只映射 5 条；`retired` 提示完全没有展示。

## 目标与非目标

| 类型 | 内容 |
| --- | --- |
| 目标 | `desktop=null` 的命令全部出现在 `/` 菜单并可执行或给出明确结果 |
| 目标 | 命令执行路由由 `slash_exec` 元数据决定；`slash.exec` 的 `type` 指令全部被正确消费 |
| 目标 | 参数补全按 `argument_mode` 与 `desktop_subcommands`/`sub` 生成 |
| 目标 | `canon` 别名与 `retired` 改名前提示生效；未知命令不再被当作普通消息发给模型 |
| 非目标 | 网关侧任何改动（`hermes-agent` 独立仓库） |
| 非目标 | 移动端（`mobile/lib/slash_commands.dart`）同步，放到 M3 |
| 非目标 | 官方 Electron 桌面端的全部本地能力（如 backup/journey）一次做完，按 M2 逐条落 |

## 约束

- 兼容旧网关：响应缺少 `desktop`、`slash_exec`、`canon`、`retired` 时退回当前白名单行为，不得崩溃或空白。
- 客户端是 Rust + GPUI 单二进制，菜单代码在 `src/slash_menu.rs`、`src/app.rs`；不新增依赖。
- `/data` 是 NTFS（fuseblk），所有构建测试必须带 `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target`。
- 不把 `desktop` 非空的命令放进主菜单（`advanced` 只在前缀匹配时出现）。
- 运行 `exec` 前不改变现有 `LOCAL_COMMANDS` 的本地处理语义。

## 数据流设计

| catalog 字段 | 用途 |
| --- | --- |
| `categories[].pairs` | 生成菜单行与分组（沿用现有的 6 个中文分组映射，未知分组跳过） |
| `commands["/x"].desktop` | `null` 进主菜单；`advanced` 仅前缀匹配可见；其它字符串不进菜单且输入时给提示 |
| `commands["/x"].slash_exec` | `true` 走 `slash.exec`；`false` 走本地动作表，没有本地动作时给不可用提示 |
| `commands["/x"].desktop_subcommands` | 若存在，首参必须命中该列表（优先于 `sub`） |
| `sub["/x"]` | 参数补全候选 |
| `commands["/x"].argument_mode` | `options` / `text` / `mixed` 决定参数形态与是否接受自由文本 |
| `canon` | 别名归一（`/compact` → `/compress` 等），取代手写别名映射 |
| `retired` | 输入旧名显示改名提示，不执行、不发送 |
| `skills` | 保持现有技能分组与排序逻辑 |

## 菜单生成规则

1. `LOCAL_COMMANDS` 里的名字仍走本地处理，并跳过 catalog 行（保持现有行为）。
2. 非技能的 registry 命令：读 `commands[name]`。
   - `desktop` 为 `null` 或缺失 → `Choice` 进主菜单，`route` 按 `slash_exec` 分别为 `Exec` 或 `LocalOrUnavailable`。
   - `desktop == "advanced"` → `Choice` 加入目录但 `browse = false`（空查询不显示，输入前缀时出现）。
   - 其它 `desktop` 值 → 不加入菜单。
3. `btw` / `bg` / `background` 继续走 `SidePrompt` 特殊路径。
4. 扩展命令（`User commands`、`Plugin commands`）与技能逻辑不变。
5. 选项列表：`desktop_subcommands` 有值就用它过滤 `sub`，否则用 `sub`；`argument_mode == "options"` 时只允许命中选项的参数，`mixed`/`text` 允许任意文本。

## 执行路由

新增命令路由枚举，由 `Choice` 携带：

```rust
enum Route {
    Local,                       // LOCAL_COMMANDS 本地处理
    Side(SidePrompt),            // btw / bg / background
    Exec,                        // slash.exec
    LocalOrUnavailable(&'static str), // slash_exec=false：本地动作表或原因
    Skill,                       // 技能命令（走 command.dispatch）
}
```

判定顺序：

| 顺序 | 条件 | 动作 |
| --- | --- | --- |
| 1 | 名字在 `LOCAL_COMMANDS` | 现有本地逻辑 |
| 2 | `SidePrompt::parse(name)` | `prompt.btw` / `prompt.background` |
| 3 | `slash_exec == true` | `slash.exec`，响应按指令类型处理 |
| 4 | `slash_exec == false` | 查本地动作表；没有则显示不可用原因（来自 `REFUSAL_HINTS` 等价文案或「此命令需要桌面端本地能力」） |
| 5 | 名字在 `retired` | 显示改名提示 |
| 6 | 名字未知 | 显示「未知命令」提示，不发送给模型 |
| 7 | `desktop` 非空（terminal 等） | 显示「此命令在桌面端不可用」提示 |

## `slash.exec` 响应处理

当前 `slash_result` 只读 `output` / `warning` / `notice`。改为先看 `type`：

| `type` | 处理 |
| --- | --- |
| `exec` / `plugin` 或缺省 | 拼 `output` / `warning` / `notice` 进命令回执（现有行为） |
| `send` | 把 `message` 作为下一条 prompt 提交（走现有提交路径与 request id），并保留 `notice` 显示 |
| `skill` / `alias` / `prefill` | 复用 `finish_skill` 已有分支 |
| `status == "pending"` | 显示 `output` 并标记为异步，后续轮询（M2） |

## 别名与 retired

- `run_local_command` 的别名映射改为优先查当前 catalog 的 `canon`（小写去斜杠比较），查不到再走原有静态映射；覆盖 `bp`、`compact`、`compose`、`exit`、`learning`、`memory-graph`、`q`、`s`、`sb`、`suggest`、`ts`。
- 输入以 `/` 开头且名字在 `retired` 中时，把提示文本作为 banner 或命令回执显示，并清空输入，不发起提交。

## 旧网关兜底

- `catalog` 缺失 `commands` 字段 → 恢复现有 `REMOTE_COMMANDS` 白名单与 `remote_argument` 的静态规则。
- 缺失 `canon` → 只保留现有静态别名映射。
- 缺失 `retired` → 不显示改名提示。
- 缺失 `desktop` → 视为 `null`（进菜单）。

## 分期

| 期 | 范围 | 完成标准 |
| --- | --- | --- |
| M1 | 数据驱动菜单、执行路由、`type` 指令、参数补全、别名、retired、未知/不可用提示 | 菜单内置命令由 27 条变为 58 条（含 31 条新增）；14 条 `slash_exec=true` 命令可执行；`cargo test --locked --release` 通过 |
| M2 | 17 条 `slash_exec=false` 的本地动作/RPC（`compress`、`undo`、`retry`、`steer`、`queue` 等） | 每条要么可执行，要么给出不可用原因 |
| M3 | 统一不可用提示文案、i18n、移动端 `slash_commands.dart` 同步 | 输入 `/quit` 等不再变成普通消息；移动端菜单一致 |

## 验收

- `cargo test --locked --release` 全部通过，新增单测覆盖：desktop 过滤、`slash_exec` 路由、`desktop_subcommands`、`argument_mode`、别名、retired、`type: send`。
- 在 `DISPLAY=:0` 启动客户端，输入 `/` 检查菜单：出现 31 条新增命令及分组。
- 逐条执行 14 条 `slash_exec=true` 命令，确认回执或 `send` 行为正确。
- 输入 `/compact`、`/sessions` 等确认显示对应提示而非发送普通消息。
