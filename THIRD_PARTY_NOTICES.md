# 第三方声明

| 组件与素材 | 来源 | 许可 |
| --- | --- | --- |
| Hermes Desktop 背景图 `assets/filler-bg0.jpg`、移动端 `mobile/assets/wallpapers/hermes.webp` 和引用的上游内容 | [Nous Research / Hermes Agent](https://github.com/NousResearch/hermes-agent/tree/f7e2898aaefc8f967dbf7345e3999a65672fe60e/apps/desktop) | [上游 MIT 许可证](https://github.com/NousResearch/hermes-agent/blob/f7e2898aaefc8f967dbf7345e3999a65672fe60e/LICENSE)，版权声明保留在 [LICENSE](LICENSE) 中 |
| 智能体 @ 点名的匹配规则和发给智能体的说明文字（`src/agents.rs`，按官方 Bot Mode 插件的逻辑用 Rust 重写） | [Nous Research / Hermes Agent `apps/desktop/src/plugins/hermes-bots`](https://github.com/NousResearch/hermes-agent/tree/1e8f3542ce6694d91e865380697552d875826086/apps/desktop/src/plugins/hermes-bots) | [MIT](https://github.com/NousResearch/hermes-agent/blob/1e8f3542ce6694d91e865380697552d875826086/apps/desktop/src/plugins/hermes-bots/LICENSE)，版权声明保留在 [LICENSE](LICENSE) 中 |
| Tabler 图标 | [Tabler Icons](https://github.com/tabler/tabler-icons) | [MIT](assets/tabler/LICENSE) |
| Codicon 图标 | [Microsoft / vscode-codicons](https://github.com/microsoft/vscode-codicons) | [CC BY 4.0](assets/codicon/LICENSE)，见 [署名声明](assets/codicon/NOTICE) |
| Phosphor 图标 | [Phosphor Icons](https://github.com/phosphor-icons/core) | [MIT](assets/phosphor/LICENSE) |
| Cua Driver | [trycua/cua](https://github.com/trycua/cua/tree/main/libs/cua-driver) | [MIT](https://github.com/trycua/cua/blob/main/LICENSE.md) |
| 宠物高清模型 `assets/pet/hd/realesr-animevideov3.onnx`（由官方权重 realesr-animevideov3.pth 导出为 ONNX） | [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN/releases/tag/v0.2.5.0) | [BSD 3-Clause](assets/pet/hd/LICENSE-realesrgan) |
| ONNX Runtime 1.31.1（Windows 版内嵌官方 `onnxruntime.dll`，取自 NuGet 包 Microsoft.ML.OnnxRuntime；macOS 和 Linux 版静态链接） | [Microsoft ONNX Runtime](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.31.1) | [MIT](assets/pet/hd/LICENSE-onnxruntime)，及其[第三方声明](assets/pet/hd/ThirdPartyNotices-onnxruntime.txt) |

Rust 依赖的具体版本记录在 [Cargo.lock](Cargo.lock) 中，各依赖适用其自身的许可证。

Windows 桌面控制引擎由 [LiteCUA](https://github.com/hejuntt1014/LiteCUA) 提供，许可与第三方声明随运行包提供。Bash、MSYS 和命令行工具来自 [Git for Windows 2.52.0.windows.1](https://github.com/git-for-windows/git/releases/tag/v2.52.0.windows.1)，相关许可、版本和源码入口随工具释放到用户缓存。

Windows GPT-Live 使用 [LiveKit Rust SDK 的 libwebrtc 绑定](https://github.com/livekit/rust-sdks)和 [WebRTC 原生库](https://github.com/livekit/rust-sdks/releases/tag/webrtc-a545de4)。许可见 [LiveKit](assets/voice/LICENSE-livekit)和 [WebRTC 及其第三方依赖](assets/voice/LICENSE-webrtc.md)。

Windows 工作屏内置 [VirtualDrivers Virtual Display Driver 26.12.3](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/26.12.3) 的 x64 驱动包。Copyright (c) 2024 Virtual Display，适用 [MIT 许可](work-screen/VirtualDrivers-LICENSE.txt)。
