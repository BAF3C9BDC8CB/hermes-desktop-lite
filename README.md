<div align="center">

<img src="assets/gateway-illustration.png" width="96" alt="Hermes Lite">

# Hermes Lite

**原生 Rust 打造的轻量 [Hermes Agent](https://github.com/NousResearch/hermes-agent) 桌面客户端，启动快、占用低、界面可深度定制**

简体中文 · [English](README.en.md)

[![Release](https://img.shields.io/github/v/release/hejuntt1014/hermes-desktop-lite?label=desktop)](https://github.com/hejuntt1014/hermes-desktop-lite/releases/latest)
[![Android](https://img.shields.io/github/v/release/hejuntt1014/hermes-desktop-lite?include_prereleases&filter=android-*&label=android)](https://github.com/hejuntt1014/hermes-desktop-lite/releases)
[![Downloads](https://img.shields.io/github/downloads/hejuntt1014/hermes-desktop-lite/total)](https://github.com/hejuntt1014/hermes-desktop-lite/releases)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

</div>

<p align="center">
  <img src="docs/screenshots/themes-hero.webp" alt="冬夜、甜梦、深海、夏日四套动态主题" width="100%">
  <br><sub>动态主题：冬夜 · 甜梦 · 深海 · 夏日（实时渲染）</sub>
</p>

Hermes Lite 是连接自建 Hermes 网关的第三方客户端，提供桌面端（Rust + GPUI）和移动端（Flutter）。

> Hermes Lite 是社区项目，并非 Nous Research 官方出品。

- **性能**：冷启动 0.85 秒显示主窗口，内存占用约为官方桌面端的七分之一，详见[性能](#性能)
- **主题**：内置 13 套主题，其中 9 套带实时动画。支持由 AI 设计新主题，详见[动态主题](#动态主题)
- **桌面宠物**：内置桌面宠物「小可酱」，由独立的 Hermes 会话驱动，详见[桌面宠物养成](#桌面宠物养成)
- **[Windows 工作屏](work-screen/README.md)** 让 Hermes 在副屏操作已打开的应用，你可以继续使用主屏。
- **Linux 和 macOS 电脑使用**（预览）由内置的 [LiteCUA](https://github.com/hejuntt1014/LiteCUA/tree/main/unix) 引擎完成：主屏模式在后台操作，不抢你的鼠标和焦点，顶部面板可随时停止，也可以按 Esc 退出（macOS 需开启「输入监控」）；仅工作屏模式把程序放到独立显示上（Linux 用独立的 X 显示，macOS 用虚拟显示器），并带实时预览。Linux 已在虚拟屏上实测；macOS 版只通过了编译，还没有在真机上验证过。
- **[桌面 MCP](experiments/litecua-mcp-relay/README.md)** 在「设置 → MCP → 这台电脑」添加本机工具。开启电脑使用后，Lite 会为支持的网关档案自动配置桥接插件，包括新建的档案。
- **跨平台**：桌面端支持 Windows、macOS、Linux，移动端支持 Android、iOS

问题反馈与功能建议请提交 [Issue](https://github.com/hejuntt1014/hermes-desktop-lite/issues)。

## 开始使用

1. 安装 [Hermes Agent](https://github.com/NousResearch/hermes-agent)，或准备好一个可访问的远程网关
2. 从[最新版本](https://github.com/hejuntt1014/hermes-desktop-lite/releases/latest)下载对应系统的安装包（见下方[下载](#下载)）
3. 打开 Lite，点「连接网关」，选择本地网关或远程网关

**首次打开被系统拦截**：安装包目前没有经过代码签名和公证，第一次打开时系统可能会提示风险。

- **macOS**：先双击打开一次，再到「系统设置 → 隐私与安全性」底部点「仍要打开」。若提示“已损坏，无法打开”，在终端运行 `xattr -dr com.apple.quarantine "/Applications/Hermes Desktop Lite.app"`（按实际存放位置修改路径）
- **Windows**：SmartScreen 提示“Windows 已保护你的电脑”时，点「更多信息」，再点「仍要运行」
- 桌面端安装包都附有 `.sha256` 校验文件，可用来确认下载完整

## 下载

| 平台 | 下载 |
| --- | --- |
| Windows x64 · Linux x64 · macOS Apple Silicon | [最新桌面端](https://github.com/hejuntt1014/hermes-desktop-lite/releases/latest) |
| Android ARM64 / x86_64 | [Android 预览版](https://github.com/hejuntt1014/hermes-desktop-lite/releases) |
| iOS | 需自行构建，见[构建](#构建) |

Windows 启动时若提示缺少 `VCRUNTIME140.dll`，请安装 [Microsoft Visual C++ v14 x64 可再发行组件](https://aka.ms/vc14/vc_redist.x64.exe)。

## 动态主题

<table>
  <tr><td colspan="3" align="center"><img src="docs/screenshots/themes/cloud-post.jpg" alt="云端邮局 · 暮光来信"><br><sub>云端邮局 · 暮光来信</sub></td></tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/winter.jpg" alt="冬夜 · 飘雪主题"><br><sub>冬夜 · 飘雪</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/kawaii.jpg" alt="甜梦 · 爱心与星星主题"><br><sub>甜梦 · 爱心与星星</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/abyss.jpg" alt="深海 · 水母与鱼群主题"><br><sub>深海 · 水母与鱼群</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/summer.jpg" alt="夏日 · 泡泡主题"><br><sub>夏日 · 泡泡</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/spring.jpg" alt="春樱 · 落樱主题"><br><sub>春樱 · 落樱</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/autumn.jpg" alt="金秋 · 落叶主题"><br><sub>金秋 · 落叶</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/frost.jpg" alt="晴雪 · 飘雪主题"><br><sub>晴雪 · 飘雪</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/xiaoke.jpg" alt="小克 · 星空主题"><br><sub>小克 · 星空</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/terminal.jpg" alt="蓝调时刻主题"><br><sub>蓝调时刻</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/default.jpg" alt="默认主题"><br><sub>默认</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/pink.jpg" alt="粉色主题"><br><sub>粉色</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/paper.jpg" alt="纸黄主题"><br><sub>纸黄</sub></td>
  </tr>
</table>

- 冬夜、晴雪、春樱、夏日、金秋、甜梦、小克、深海和云端邮局支持实时动画。春樱、金秋、夏日、甜梦的粒子会响应鼠标。
- **云端邮局**可在「设置 → 外观」中切换暮光来信和晴空鲸歌两张壁纸。
- **背景图**：每套主题可单独设置背景图、图片透明度和窗口透明度；修改过的主题可通过卡片右上角的 ↺ 恢复默认
- **AI 主题设计**：在「设置 → 外观」点击「✨ 用 AI 做主题」，Hermes 会根据描述生成配色、粒子效果和背景图（需网关配置图像生成服务），并在对话中给出主题卡片，可先预览再安装
- **主题包**：主题可导出为 `.hermes-theme` 文件分享，格式说明见[主题格式](docs/theme-format.md)

## 性能

在 Windows x64 上冷启动并恢复同一会话，Lite v0.1.0 显示历史回复的耗时比官方 Hermes Desktop **缩短 84%**，进程树专用内存**减少 86%**。

| 指标 | Hermes Lite v0.1.0 | 官方 Hermes Desktop |
| --- | ---: | ---: |
| 冷启动至主窗口出现 | 0.851 秒 | 3.141 秒 |
| 冷启动至历史回复可见 | 1.270 秒 | 8.159 秒 |
| 冷启动后专用内存 | 65.0 MiB | 466.8 MiB |
| 热启动至主窗口出现 | 204 毫秒 | 358 毫秒 |
| 热启动后专用内存 | 191.0 MiB | 747.4 MiB |

两个客户端使用同一 Profile，恢复同一个仅含一问一答的会话，数据取三轮测量的中位数。官方客户端基于上游提交 `e96221fa73d2` 构建。

## 桌面宠物养成

<p align="center">
  <img src="docs/screenshots/pet-demo.gif" alt="小可酱走到窗口边上，把窗口推开" width="640">
  <br><sub>推窗口：走到窗口边上把它推开，推完掉下来。<a href="docs/screenshots/pet-demo.mp4">录屏 MP4</a>：站上窗口、爬墙、推窗口</sub>
</p>

Lite 自带一只桌面宠物「小可酱」。她不只是会动的贴图：每只宠物都有一个自己的 Hermes 会话作为「大脑」，能感知你的电脑、和你聊天、自己学会新动作，也会按你的作息养成习惯。

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/pet-settings.jpg" alt="宠物设置：状态、好感和桌面玩法"></td>
    <td width="50%"><img src="docs/screenshots/pet-habits.jpg" alt="学会的动作和动作习惯"></td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/pet-games.jpg" alt="和小可酱下五子棋：游戏开在她头顶的气泡窗口里" width="100%">
  <br><sub>小游戏：游戏开在她头顶的气泡窗口里，她边下边说话</sub>
</p>

- **开箱即用**：小可酱的形象和已学会的动作内置在 Lite 里。连到一个还没有她的网关时，打开设置里的「桌面宠物」会提示一键装上；装好后她就是网关上一只普通宠物，其他设备和客户端也能看到
- **养成**：饱腹、心情、精力和好感会随时间变化；摸头、戳她、喂零食都有反应。完成任务、陪她玩会掉落小鱼干、饭团、牛奶、蛋糕和糖果
- **大脑**：宠物的大脑是网关上的一个 Hermes 会话，放在宠物专用的 `lite-pet` profile 里（首次开启时自动创建，共用你的密钥和模型，不会读写你主 profile 的记忆和技能）。客户端把她感知到的事（任务完成或出错、有问题等你确认、你在用的应用、离开和回来，可选的屏幕截图）整理成简报发过去，大脑决定说什么、做什么。双击宠物可以直接提问，拖文件给她可以让她总结、翻译或审阅
- **自我进化**：好感升级时，大脑会用 `pet-evolution` 技能给自己画新动作；你也可以在设置里点名教她。动作用一根细辅助线标出「坐的位置」或「扒的墙」，客户端按线条把她准确放到窗口边、屏幕边上。启用自我进化后，Lite 会在网关的 `lite-pet` 配置（宠物大脑专用的 profile，首次使用时自动创建）中安装或更新这项技能，已有的更高版本会保留。
- **动作习惯**：大脑可以给每个动作定触发规则，比如「主人连续忙 90 分钟后伸懒腰」「每天 09:30 推一下窗口」「深夜主人离开 10 分钟后坐着陪你」。可用的条件包括随机、定时、离开和回来、连续忙碌、打字、放歌、切到某个应用、电量、CPU、任务完成或出错、被摸被喂，以及大脑自己定义的状态（`feel`）。规则和内置反应叠加，你可以在设置里试、关或删
- **桌面玩法**：站上窗口并坐在窗口边上、爬屏幕边、挂在屏幕顶上、躲到最前面的窗口后面从任意一边探头、推开窗口、缩到任务栏后面探头、找鼠标、陪你打字、听歌跳舞、全屏时隐身，每一项都能单独开关和预览
- **自动汇报**：在「桌面宠物 → 大脑」选择关闭或 1、2、5、15、30、60 分钟。默认 15 分钟，有新动态才汇报，紧急事件可提前。会话忙碌或等待确认时暂停发送，持续至少两分钟的主会话任务结束后再等两分钟。关闭会丢弃待汇报的动态和截图，仍可主动聊天、教动作和制作游戏。
- **小游戏**：在「桌面宠物 → 小游戏」提出创意。支持后台委派的网关可让子代理制作游戏，期间仍可与宠物聊天。开发模型和推理强度沿用 lite-pet 的 Hermes 委派配置。在「详情与控制」查看实时记录、追加要求或停止子代理。重新连接后会查询原任务，重置会话或停止网关可能中断开发。成品同步到本机后可直接开始游戏。
- **换装**：让她换衣服时，客户端会照着她现在的样子画好整套新造型；她会的动作也会批量为新造型重画
- **画图要的后端修复**：「生成新宠物」和换装由网关直接画图。网关上有多个 profile 时（开启大脑后的 `lite-pet` 就算一个），官方 Hermes（到 v1.0.0 为止）读不到绘图服务的 key，画图会失败（上游 [#130450](https://github.com/NousResearch/hermes-agent/issues/130450)，修复 [PR #130466](https://github.com/NousResearch/hermes-agent/pull/130466) 尚未合并）。Lite 发现这种情况会问你要不要修，同意后新开一个会话，让 Hermes 按指引检查并给自己打上这个补丁。宠物大脑自己画动作不受影响
- **她的小伙伴**　小可酱会自己决定想养什么，有时还会拿两张小像问你喜欢哪只。她会喂它、陪它玩，累了就一起休息。小伙伴只在这台设备上长大，关闭客户端期间成长暂停。它回窝后，需要它在场的动作也会暂停。领养、长大和小伙伴学需要新图的本领，各占主宠的一次进化额度。成年时会一起补全已学本领的动作，重播免费。
- **多设备**　每台电脑分别保存养成状态、好感和绑定的大脑会话。动作、造型和习惯通过网关共享，各台电脑上的宠物各自照顾自己的小伙伴。
- **陪伴**：番茄钟、到点提醒、每晚写一篇日记

## 移动端

<table>
  <tr>
    <td align="center"><img src="docs/screenshots/mobile-home.png" width="200" alt="新会话"><br><sub>新会话</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-chat.png" width="200" alt="聊天"><br><sub>聊天</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-sidebar.png" width="200" alt="侧栏"><br><sub>侧栏</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-menu.png" width="200" alt="附件菜单"><br><sub>附件菜单</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-voice.png" width="200" alt="语音对话"><br><sub>语音对话</sub></td>
  </tr>
</table>

- **会话**：标签页、会话列表、搜索、档案切换
- **对话**：流式回复、附件和图片、模型与推理档位、澄清与审批
- **语音**：听写和语音对话，默认使用 GPT-Live
- **其他**：定时任务、工作区文件、断线自动重连，支持简体中文和 English

## 构建

### 桌面端

需要 Rust 1.100（由 `rust-toolchain.toml` 固定）。

Windows 版包含桌面控制引擎和 Bash 工具。用 `scripts/pack-work-screen.ps1` 打包自包含的 `lite-control.exe`，用 `python scripts/pack-device-runtime.py --git-root <Git for Windows 安装目录>` 打包 Bash。两份运行包由 Rust 客户端内嵌。

在 Windows 上试界面时，在本目录运行 `cargo build-ui-windows`。它使用增量缓存和 Rust 自带的链接器，生成 `target/debug/hermes-desktop-lite.exe`。需要用调试器查看变量时，使用 `cargo build --locked`。

本地试 release 版用 `release` 配置，不开 LTO，编译较快：

```sh
cargo build --release
```

产物位于 `target/release/hermes-desktop-lite`。

正式发布的安装包用 `dist` 配置（CI 即用它），开启完整 LTO、单个代码生成单元并去掉符号表，体积更小，但编译明显更慢：

```sh
cargo build --profile dist
```

产物位于 `target/dist/hermes-desktop-lite`。Linux 需先安装 GPUI 的系统依赖，可参考 [`.github/workflows/desktop.yml`](.github/workflows/desktop.yml)。

### 移动端

需要 Flutter 3.50.1 和 rustup，构建时会为目标架构编译共享的 Rust 会话协议。

```sh
cd mobile
flutter pub get
flutter build apk --release --split-per-abi --target-platform android-arm64
```

更多说明（iOS、签名、模拟器）见 [`mobile/README.md`](mobile/README.md)。在 Windows 上构建 Android 时，项目路径需只含 ASCII 字符。

## 技术栈

| 模块 | 技术 |
| --- | --- |
| 桌面端 | Rust、[GPUI](https://www.gpui.rs/) |
| 移动端 | Dart、Flutter |
| 共享会话协议 | Rust（[`crates/hermes-client-core`](crates/hermes-client-core)） |

## 设计与许可

桌面端界面风格借鉴自官方 Hermes Desktop。源码采用 [MIT 许可证](LICENSE)，随附素材按各自的许可分发，见[第三方声明](THIRD_PARTY_NOTICES.md)。[上游项目](https://github.com/NousResearch/hermes-agent/tree/f7e2898aaefc8f967dbf7345e3999a65672fe60e/apps/desktop)
