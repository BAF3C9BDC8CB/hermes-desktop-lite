# Hermes Lite 桌面 MCP（实验版）

Hermes 通过当前网关连接调用发起会话的电脑。每个档案可独立配置工具，不需要给电脑开放入站端口。

## 安装

在「设置 → 网关连接 → 电脑使用」允许访问后，Lite 会检查当前网关的普通档案。连接、重连和新建档案时会自动配置。通过其他客户端或命令行新建的档案通常在一分钟内发现。内置宠物的专用档案不参与自动安装。

在「设置 → MCP → 这台电脑」选择档案，查看连接状态或关闭该档案的自动安装和更新。关闭自动配置会保留已安装的插件。网关已禁用的插件不会被自动启用。插件加载后，新会话可使用桌面工具。

首次发送消息时，如果 Lite 还在准备桌面工具，会等配置结束再创建会话。选择「不等桌面工具，直接发送」可立即开始聊天，安装会在后台继续。已有会话保留创建时的工具列表。各档案的本机 MCP 服务和凭据分别保存。

- 本地和 SSH 网关使用随 Lite 打包的插件。需要 Python 3、Hermes CLI 和可写的插件目录。自动更新只替换内容完整且已启用的托管副本。
- HTTP 和 HTTPS 网关使用当前登录和网关的 `plugins.manage` 接口。网关需要能从 GitHub 获取指定提交的插件目录。网关要求审核、禁止安装或锁定旧版本时，Lite 保留现有配置。无法访问 GitHub 时也可以使用下方的命令行安装包。

网关需支持 `plugin.request`，官方稳定版从 v1.0.3 开始提供。旧网关仍可通过 `computer_use` 使用桌面。

### 网关命令行

在仓库的桌面端目录执行 `python scripts/pack-desktop-mcp.py` 生成安装工具。把 `target/release/hermes-lite-mcp.pyz` 放到网关主机，使用运行 Hermes 的系统账号执行。将 `default` 换成要管理的档案名。

```sh
python3 hermes-lite-mcp.pyz install --profile default
```

用 `update` 更新托管副本，`remove` 卸载。更新和卸载会检查目录归属及文件内容，保留被手动编辑的副本。

### 手动安装

1. 把 `litecua_relay` 文件夹放入目标档案的 `plugins/` 目录。使用压缩包时直接解压到 `plugins/litecua_relay/`。插件需要 Python 包 `cryptography>=44,<51`。
2. 在该档案依次执行 `hermes config set plugins.entries.litecua_relay.settings.enabled false`、`hermes plugins enable litecua_relay` 和 `hermes config set plugins.entries.litecua_relay.settings.enabled true`。只连接 Linux 和 macOS 的档案可以把 `plugins.entries.litecua_relay.settings.windows` 设为 `false`。混用多种系统时保留默认值，由发起会话的设备声明能力。重新加载插件后新建会话。如已自定义工具集，选择 `desktop_mcp` 和所需的 `litecua`。
3. Lite 的「设置 → 网关连接 → 电脑使用」可设置本机权限。「设置 → MCP → 这台电脑」显示当前档案的插件状态，支持本地命令和 Streamable HTTP。保存后可点「测试与工具」查看工具或逐项关闭，再启用服务。测试会实际启动程序或连接目标地址。命令参数用 JSON 字符串数组，环境变量用 JSON 对象。支持从剪贴板导入 `mcpServers` 或 `mcp_servers`。导入的服务默认关闭。服务配置加密保存在本机 `desktop-mcp` 目录中，密钥由系统凭据库管理。
4. 新会话可以用 `desktop_mcp_servers` 列出服务，`desktop_mcp_tools` 查询可用工具和参数，`desktop_mcp_call` 调用。Windows 的 `litecua_*` 工具使用 Lite 内置引擎，免配单独的 MCP 服务。网关自身桌面仍用 `computer_use(device="agent")`。

本地网关和远程网关使用相同的插件。仅供网关主机自己使用的 MCP 服务可以直接在「网关端」配置。不要在两个位置重复启用同一个服务。

## 使用范围

在线设备列表显示同一档案最近 110 秒内报告的客户端。每次调用仅向发起当前回合的设备投递，断线后不会转给另一台电脑。当前档案和设备的连接状态可在「这台电脑」查看。外部服务按需启动，工具列表支持 `query` 和 `start`。进程退出后，下一次独立调用可重建连接，已发出的操作不自动重试。

## 验证转发

### 在 Windows 运行

在本目录执行以下命令。需要 Git、uv、Python 3.11 以上版本、包含官方提交 `002cf073f727b58a77ca8cf8959ea88270508f2f` 的本地 Hermes 源码库和已编译的 LiteCUA。uv 按脚本元数据准备隔离环境，首次运行可能下载依赖。

```powershell
uv run --no-project probe.py
```

默认按当前工程布局查找外层 Hermes 和相邻的 LiteCUA。也可以显式指定路径。

```powershell
uv run --no-project probe.py --hermes 'C:\src\hermes-agent' --exe 'C:\src\LiteCUA\dist\LiteCUA.exe'
```

成功时输出六行 `PASS`。脚本需在独立进程中运行。它不读取 Hermes 用户配置，不连接实际网关，不打开工作屏，也不截取桌面。

在 Windows 上可选用 `uv run --no-project probe.py --fixture-window` 验证真实的窗口图像和输入。先在 LiteCUA 仓库执行 `dotnet build work-screen/tests/Fixture -c Release`。脚本会新开一个测试窗，核对该窗口的 PNG、执行一次后台点击并验证按下和松开次数，再次截图后退出。此模式只截取测试窗，网关仍在内存中运行。

- 真实的 LiteCUA 调用仅有初始化、`tools/list` 和 `tools/call status`。脚本核对工具目录中的名称、说明和参数，输出不包含设备信息。
- `fixture_mcp.py` 用子进程返回合成的 1×1 PNG，验证从 MCP 图像块到 Hermes `_multimodal` 的回传。另一个阻塞请求只有在收到匹配的 `notifications/cancelled` 后才正常退出。
- `loopback.py` 在内存中加载固定提交的官方 `request_client`、`ask_session_client`、`ask_transport` 和 `resolve`，对 WebSocket 帧双向编解码。Profile、会话、发起端、授权与中断信号由实验提供。测试覆盖同一会话的两个窗口、不同 Profile 下同名会话、重放、错端、停用、断开与取消。未启动完整 Hermes 服务，也未验证网络鉴权、模型视觉能力或实际窗口操作。

## Python 验证程序的行为

1. `litecua_relay/` 是独立的 Hermes 插件目录。插件使用公开的 `ctx` 方法。仅在插件已启用且 `plugins.entries.litecua_relay.settings.enabled` 为布尔值 `true` 时注册 `litecua` 工具集。工具名带 `litecua_` 前缀，定义固定为 `tools.json`。每次拉起 MCP 进程都核对发现结果，版本不符时拒绝调用。已有会话不热换工具定义。
2. `client.py` 提供异步适配器。每条专用于某个 Profile 和当前会话的已认证连接新建一个 `Bridge(profile, session, NativeMCP(exe_path), send, authorized)`。以 `bridge.capabilities()` 作为该连接的 `client.capabilities` 参数，确认支持 `plugin.request` 和 `declines_not_shown` 后，从**同一个连接**提交回合。将入站 JSON 对象传给 `await bridge.feed(profile, frame)`，返回 `False` 时沿用宿主分发。异步 `send(frame)` 通过这条连接回写 JSON 对象。
3. `authorized(profile, session, tool)` 由客户端读取现有的本地授权和当前发起回合状态，缺省拒绝。外部参数不能选择客户端、可执行文件或授权。切换会话或 Profile、撤销授权、停用、回合结束、断线时宿主应调用 `await bridge.close()` 并丢弃实例。重连需重新声明身份。Python 验证程序使用独立授权数据。
4. 插件通过 `ctx.turn_client()` 和 `ctx.session_viewers()` 筛选唯一发起端，缺失或重复时拒绝。每条连接以临时 X25519 公钥编码为名称。每次调用用独立密钥和 AES-GCM 封装参数与结果，绑定会话和双方公钥。其他窗口只收到路由信息与密文，返回 `4404` 后网关继续询问。错误、超时、断线不重试。客户端名称可自报，不能证明回合身份。仍需信任已认证的网关，并在本地核验当前回合和设备权限。共享会话中的最终工具输出遵循 Hermes 自身的可见性规则。

Windows 客户端按顺序执行输入。执行期间可以用 `litecua_windows`、`litecua_status`、`litecua_capture` 查看进度。带有 `preview_only` 的截图只能用于观察。输入前请先获取新的 revision。

长批次可在 `litecua_act_sequence` 设置 `background: true`。收到 `task_id` 后用 `litecua_task` 查询、等待、暂停、继续或取消。同一轮对话内可用 `notify_on_complete: true` 接收完成提醒。结束会话或主动停止会释放控制权。取消不会撤销已完成的操作。
