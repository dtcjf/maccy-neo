# Maccy-Neo

> 极致轻量、高颜值、跨平台的开源剪贴板管理工具 —— **Rust + GPUI 原生驱动，Paste 风格视觉卡片流体验**。

[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg)](#跨平台支持)
[![Architecture](https://img.shields.io/badge/stack-Rust%20%2B%20GPUI-orange.svg)](docs/ARCHITECTURE.md)

---

## 为什么做 Maccy-Neo？

macOS 上优秀的剪贴板工具层出不穷（Paste 的高颜值卡片流、Maccy 的极速轻量、CleanClip 的粘贴队列、PastePal 的文本转换），但它们普遍存在三个痛点：
1. **生态封闭**：几乎全部绑定 macOS / Apple 生态，Windows 与 Linux 用户长期缺乏同等水准的现代工具。
2. **订阅焦虑**：部分头部应用采用高价年付订阅制，引发严重订阅疲劳。
3. **跨平台工具过于臃肿**：市面上跨平台现代工具大量基于 Electron，常驻动辄消耗 300–600 MB 内存与 100+ MB 体积。

**Maccy-Neo** 致力于用 **纯 Rust + GPUI（Zed 开源 GPU 渲染引擎）** 打破这些局限：
- **Paste 风格视觉体验**：默认底部横向视觉卡片流（Visual Card Shelf）+ 顶部 Pinboards 置顶看板，图片、代码、链接、色块一目了然，同时保持全键盘盲操效率。
- **告别 Electron 臃肿**：守护进程与 UI 分离，后台常驻内存目标 **10–20 MB**，热键唤起首帧延迟 **< 30 ms**，120fps GPU 原生渲染。
- **完全开源 & 隐私优先**：Apache-2.0 协议完全开源，Local-First 零遥测，内置密码管理器敏感内容拦截与 BYOS 端到端加密跨平台同步。

---

## 核心特性规划

- **视觉卡片流 & Pinboards（Paste 风格）**：底部/顶部横向卡片瀑布流、来源应用角标与主题色条、自定义 Pinboards 置顶分组、拖拽归档、可选紧凑列表视图。
- **毫秒级全能检索**：唤起即搜，支持中英文全文检索、模糊匹配、中文拼音/首字母检索，以及 `type:img` / `app:vscode` 等快捷过滤。
- **原生零体积图片 OCR**：后台异步索引截图文字（macOS 调用 Apple Vision、Windows 调用 WinRT OCR，零额外模型体积；Linux 支持可选插件），搜文字直接找截图。
- **高频效率工作流**：
  - **Paste Stack（粘贴队列）**：连续复制多条后按顺序 FIFO/LIFO 依次粘贴，支持多行拆分复制。
  - **文本与代码转换管道**：一键去格式纯文本粘贴、JSON 美化/压缩、Base64/URL 编解码、去链接追踪参数、敏感信息脱敏与自定义外部脚本扩展。
- **深度隐私防护**：原生识别 macOS `ConcealedType` / `TransientType`、Windows `CanIncludeInClipboardHistory` 与常见密码管理器黑名单；支持一键隐私暂停与 SQLCipher 静态加密。
- **跨平台端到端加密同步（BYOS）**：支持 WebDAV、S3 兼容存储、同步目录与局域网 P2P 直连，本地 `ChaCha20-Poly1305` 加密后再出网。
- **开发者友好 CLI（`clip-cli`）**：通过本地 IPC 与守护进程通信，轻松接入 Shell / Neovim / tmux 工作流。

---

## 性能目标（SLA）

| 指标 | Maccy-Neo 目标 | 传统 Electron 类工具 |
| :--- | :--- | :--- |
| 安装包体积 | **< 12 MB** | 80 – 180 MB |
| 后台静默常驻内存（守护进程） | **10 – 20 MB** | 150 – 350 MB |
| 展开视觉卡片面板时内存 | **30 – 65 MB** | 300 – 600 MB+ |
| 后台空闲 CPU 占用 | **< 0.1%** | 0.5% – 2% |
| 全局热键唤起首帧延迟 | **< 30 ms** | 150 – 500 ms |
| 10 万条历史模糊检索耗时 | **< 15 ms** | 明显卡顿 |

---

## 跨平台支持

| 平台 | 图形渲染后端 | 剪贴板监听机制 | 原生零体积 OCR |
| :--- | :--- | :--- | :--- |
| **macOS** | Metal (GPUI) | `NSPasteboard.changeCount` 动态退避轮询 | Apple Vision |
| **Windows** | DirectX 11 (GPUI) | `AddClipboardFormatListener` 事件驱动 | WinRT OCR |
| **Linux (X11 / Wayland)** | Vulkan (GPUI) | XFixes / `ext-data-control-v1` & `wlr-data-control` | 可选 Tesseract / 轻量插件 |

> 注：Linux 下的 GNOME (Mutter) 因合成器安全策略不提供外部 `data-control` 协议，将提供 XWayland 兜底与可选 GNOME Shell 扩展桥接，详见 [架构设计文档](docs/ARCHITECTURE.md)。

---

## 文档导航

本项目目前处于 **立项与方案沉淀阶段**，完整设计与调研文档已归档于 `docs/` 目录：

- [竞品调研报告（docs/RESEARCH.md）](docs/RESEARCH.md)：深入调研 macOS 热门付费剪贴板工具（Paste、PastePal、CleanClip、Copy ’Em、PasteNow、Maccy、Alfred、Raycast）并提炼产品机会。
- [产品需求文档（docs/PRD.md）](docs/PRD.md)：围绕 Paste 视觉卡片流风格设计的完整交互规范、快捷键体系与分阶段功能清单（P0 / P1 / P2）。
- [技术架构与选型文档（docs/ARCHITECTURE.md）](docs/ARCHITECTURE.md)：Rust + GPUI 选型论证、`clipd` + `clip-ui` + `clip-cli` 分离架构、存储引擎设计、三端底层适配避坑指南与 Phase 0 PoC 验证清单。

---

## 快速开始（Phase 0 PoC）

确保已安装 `rustup`（项目通过 `rust-toolchain.toml` 自动锁定 Rust `1.101.0`，macOS 下默认启用 `gpui_platform/runtime_shaders`，**无需安装完整 Xcode**）：

```bash
# 1. 编译 Release 版本（守护进程 + CLI + GPUI 视觉卡片抽屉）
cargo build --release -p clipd -p clip-cli -p clip-ui

# 2. 启动 Paste 风格底部卡片抽屉（会自动检测并拉起同目录的 clipd 守护进程）
# 默认全局快捷键：macOS Cmd + Shift + V / Windows & Linux Alt + V
./target/release/clip-ui

# 3. 使用 CLI 查看守护进程状态与实时内存占用
./target/release/clip-cli ping
./target/release/clip-cli list
./target/release/clip-cli search jtb

# 4. 运行核心单测与 10 万条数据检索压测（实测 P50 0.69ms / P95 1.02ms）
cargo test -p clip-core -p clip-store -p clip-ipc
cargo test -p clip-store --release -- --ignored bench_100k_search --nocapture
```

---

## 研发路线图

- [x] **立项调研与架构方案沉淀**（竞品分析、PRD、Rust + GPUI 架构设计）
- [x] **Phase 0（技术验证 PoC）**：Cargo Workspace 骨架、macOS 原生剪贴板监听与隐私拦截、负序 FTS5 + 拼音 + `nucleo` 10 万条毫秒级检索（P95 1.02 ms）、GPUI 0.3.0 Paste 风格底部无焦点抽屉与中文 IME 搜索框
- [ ] **Phase 1（MVP 极速版）**：Windows/Linux 原生事件监听与自动回贴、自定义 Pinboards 增删改与拖拽归档、完整设置面板、多显示器光标所在屏弹出
- [ ] **Phase 2（进阶提效版）**：Paste Stack 粘贴队列、文本转换管道、智能列表、原生零体积图片 OCR、卡片内联编辑与大图预览
- [ ] **Phase 3（跨端同步与生态版）**：BYOS 端到端加密同步（WebDAV / S3 / 局域网 P2P）、SQLCipher 加密、`clip-cli` 与脚本扩展、三端安装包自动发布

---

## 开源协议

本项目基于 [Apache License 2.0](LICENSE) 协议开源。
