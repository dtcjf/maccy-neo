# Maccy-Neo 技术架构与跨平台设计文档

- **核心选型**：纯 **Rust** 后台守护进程（`clipd`）+ **GPUI 0.3**（Zed 开源 GPU 原生 UI 框架，Apache-2.0）+ **CLI / MCP Server**（`clip-cli`）
- **目标平台**：macOS（Apple Silicon & Intel，已完整实现原生层）、Windows 10/11（x64 & ARM64）、Linux（X11 & Wayland，x64 & ARM64）

---

## 1. 为什么选择 Rust + GPUI（拒绝 Electron & 避开 WebView 陷阱）

### 1.1 方案横向对比决策依据

| 方案 | 常驻内存 | 安装体积 | 唤醒首帧 | 120fps 卡片动效与代码高亮 | 商业/开源协议 | 结论 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Electron** | 300–600 MB+ | 100–180 MB | 150–500 ms | 强 | MIT | **否决**：过于臃肿，违背轻量初衷 |
| **Tauri v2** | 隐藏常驻 80–200 MB；销毁则冷启慢 | 8–15 MB | 销毁重开 150–400 ms | 强 | MIT / Apache-2.0 | **不首选**：WebView 面临“常驻吃内存”与“销毁唤起慢”的两难 |
| **Qt 6 (C++/QML)** | 40–65 MB | 25–45 MB | < 25 ms | 强 | LGPLv3 | 备选：包体积偏大，C++ 构建与依赖分发偏重 |
| **Iced / Slint** | 15–30 MB | 6–12 MB | < 20 ms | 中等 | MIT / Slint 商用受限 | 备选：Slint 许可对商业生态不够友好；Iced 富文本/卡片排版生态较弱 |
| **Rust + GPUI（已选定）** | **实测守护 `clipd` 12–19 MB** | **`clip-ui` 12 MB / `clipd` 8.4 MB** | **< 15 ms** | **极强（原生 Metal / DX11 / Vulkan）** | **Apache-2.0** | **选定**：纯 Rust 原生 GPU 渲染，兼顾视觉美学与极低占用 |

### 1.2 GPUI 工程实践要点

- **原生 GPU 渲染**：macOS 走 Metal（开启 `gpui_platform/runtime_shaders` 无需安装完整 Xcode 即可编译），Windows 走 DX11，Linux 走 Vulkan。
- **中文 IME 支持**：自研单行 `SearchInput` 与多行 `EditClipView` 均完整实现 GPUI `EntityInputHandler`（预编辑 marked text、选区与候选框坐标回传），已验证 macOS 中文拼音输入法选词与 `Enter` 确认无冲突。
- **零依赖代码语法高亮**：基于 GPUI `StyledText` + 高亮区间 (`HighlightStyle`) 实现轻量化多语言分词高亮（Rust/JS/TS/Python/SQL/JSON/Shell/YAML/Go/C/HTML），无 `tree-sitter` C 编译与体积开销。

---

## 2. 系统总体架构（Daemon + Thin UI + CLI/MCP 分离）

采用 **后台守护进程与前端视图解耦** 架构：核心采集、隐私过滤、去重存储、全文检索、链接标题抓取、离线 OCR 与 Paste Stack 状态机全部由无 GUI 依赖的纯 Rust 守护进程 `clipd` 负责，确保极低常驻内存与 7×24 小时零丢数据。

```mermaid
flowchart TD
    subgraph OS["平台抽象层 (crates/clip-platform)"]
        Watch["剪贴板监听<br/>macOS NSPasteboard + CFRunLoop / 跨平台 arboard"]
        Paste["焦点恢复与多格式无损回贴<br/>file-url / RTF / HTML / Image + CGEvent"]
        Window["浮层窗口与多屏适配<br/>NSStatusWindowLevel(25) / GCD 异步调用"]
        Icon["应用图标与主色提取<br/>NSWorkspace + NSBitmapImageRep"]
        OCR["原生零体积离线 OCR<br/>Apple Vision VNRecognizeTextRequest"]
    end

    subgraph Daemon["clipd 后台守护进程 (纯 Rust, 实测 12-19 MB RSS)"]
        Privacy["隐私拦截与黑名单<br/>Concealed/Transient + 密码管理器过滤"]
        Ingest["采集流水线<br/>BLAKE3 去重 -> 语义识别 -> WebP 缩略图 -> 异步标题/OCR"]
        Query["混合检索引擎<br/>负序 SQLite FTS5 + 拼音索引 + nucleo SIMD 模糊重排"]
        Stack["Paste Stack 状态机<br/>FIFO / LIFO 队列与 Split Copy"]
        GC["定时保留策略与 CAS 垃圾回收<br/>免疫置顶卡片"]
        IPC["IPC v4 服务端<br/>Unix Domain Socket / Named Pipe + 协议握手"]
    end

    subgraph Store["本地持久化层 (crates/clip-store)"]
        DB["SQLite 3 (WAL 模式)<br/>clips / pinboards / pinboard_items / clips_fts"]
        CAS["内容寻址存储 (CAS)<br/>zstd 压缩大对象 / WebP 缩略图 / 应用图标缓存"]
    end

    subgraph Clients["客户端与生态层"]
        UI["clip-ui (GPUI 0.3 视觉卡片抽屉)<br/>抽屉 / Quick Look / 编辑器 / 设置 / Stack HUD / 转换面板"]
        CLI["clip-cli (CLI & 只读 MCP Server)<br/>Shell 集成 + stdio JSON-RPC 2.0 接入 AI 工具"]
    end

    Watch --> Privacy
    Privacy --> Ingest
    Ingest --> Icon
    Ingest --> OCR
    Ingest --> DB
    Ingest --> CAS
    DB <--> Query
    GC --> DB
    GC --> CAS
    Query <--> IPC
    Stack <--> IPC
    IPC <--> UI
    IPC <--> CLI
    UI --> Window
    UI --> Paste
```

---

## 3. Cargo Workspace 实际目录结构

```text
maccy-neo/
├── Cargo.toml                  # Rust Workspace 根配置（Edition 2024）
├── rust-toolchain.toml         # 锁定 Rust 1.101.0
├── docs/                       # 调研、PRD 与架构设计文档
└── crates/
    ├── clip-core/              # 领域模型、语义识别 (HEX/RGB/HSL/Code/Link)、BLAKE3 哈希、
    │                           # 隐私过滤、config.toml 配置、Paste Stack 状态机、20 项文本转换引擎
    ├── clip-store/             # SQLite WAL + 自动 Schema 迁移 + 负序 FTS5 + 拼音索引 +
    │                           # nucleo 重排 + CAS zstd Blob / WebP 缩略图 + 保留策略与 GC
    ├── clip-platform/          # OS 底层适配：
    │   ├── src/macos/          # clipboard / paste / window / app_icon / launch_agent / ocr
    │   └── src/fallback.rs     # Windows / Linux 通用基础实现（arboard + 回退适配器）
    ├── clip-ipc/               # 长度前缀 JSON 帧协议（IPC v4）、协议版本握手、全变体穷举测试
    ├── clipd/                  # 独立后台守护进程（主线程 CFRunLoop 监听 + 后台 Tokio IPC/OCR/标题抓取/GC）
    ├── clip-ui/                # GPUI 0.3 主应用：
    │   └── src/                # main / drawer / card / search_input / quick_look / text_editor /
    │                           # settings / stack_panel / syntax / theme / tray_hotkey / window_ctrl
    └── clip-cli/               # CLI 客户端 + 只读 MCP stdio JSON-RPC 2.0 服务端 (mcp.rs)
```

---

## 4. 数据存储与毫秒级检索引擎

### 4.1 元数据与大对象分离（SQLite WAL + CAS）

- **SQLite（WAL 模式，自动向后兼容迁移 `migrate_schema`）**：
  - `clips` 表：`id`、`content_hash`（BLAKE3 唯一键）、`kind`（`text` / `rtf` / `html` / `image` / `files` / `color` / `link` / `code`）、`preview_text`、`text_content`（≤ 64 KB 内联）、`html_content`、`blob_hash`（超长文本 / 原图指向 CAS）、`rtf_blob_hash`（RTF 富文本 CAS 哈希）、`thumb_path`（WebP 缩略图路径）、`ocr_text`、`source_app_id`、`source_app_name`、`accent_color`、`title_alias`、`use_count`、`created_at_ms`、`updated_at_ms`、`fts_seq`、`byte_size`、`meta_json`、`pinyin_full`、`pinyin_initials`。
  - `pinboards` / `pinboard_items` 表：支持自定义名称、图标、主题色与多对多归档。
  - `clips_fts`（FTS5 虚拟表）：采用**负 `fts_seq` 作为 `rowid`**（最新记录自然排在 B-tree 最前），索引高达 24,576 字符的完整正文（中文按字切分）、卡片别名、网页标题、图片 OCR 文本、来源应用名与拼音全拼/首字母。
- **CAS 内容寻址目录**：
  - `<data_dir>/blobs/<hash[0..2]>/<hash>.zst`（zstd 压缩大文本/RTF/原图）
  - `<data_dir>/thumbs/<hash[0..2]>/<hash>.webp`（卡片展示缩略图）
  - `<data_dir>/app_icons/<hash>.png`（48×48 原生提取的应用图标缓存）
  - 删除单条记录或触发保留策略（每 30 分钟运行一次，永远豁免置顶卡片）时即时回收未引用的 Blob 与缩略图文件。

### 4.2 混合检索流水线（实测 10 万条 P50 0.67 ms / P95 1.10 ms）

1. **结构化解析**：抽取 `type:`（`img`/`code`/`link`/`color`/`file`/`text`/`rtf`）与 `app:` 过滤词，保留自由搜索词。
2. **FTS5 快速召回**：按负序 `rowid` 快速召回最近的高相关候选集；支持 `offset` 无限分页加载。
3. **非丢弃式 `nucleo` SIMD 重排**：对 FTS5 命中的候选使用 `nucleo` 计算模糊匹配分并结合时间衰减重排，同时保留所有已由 FTS5/拼音/OCR 命中的结果不误丢。

---

## 5. 本地 IPC v4 协议与进程协同

- **传输层**：Unix Domain Socket（macOS/Linux）与 Windows Named Pipe（`\\.\pipe\maccy-neo`），采用 `4 字节大端长度 + UTF-8 JSON` 帧格式（上限 32 MB）。
- **协议安全约束**：
  - `IpcRequest` / `IpcResponse` 使用 `#[serde(tag = "type", rename_all = "snake_case")]`，所有携带 `Option` / `Vec` 的响应变体均采用显式 struct 变体（避免 serde 内部标签无法序列化非 map 类型的问题），并由 `clip-ipc` 单元测试对全部 28 个请求变体与 19 个响应变体执行穷举往返校验。
  - `IPC_PROTOCOL_VERSION = 4` 通过 `Ping` / `Pong` 握手校验：`clip-ui` 启动时若发现后台运行旧版本 `clipd`（包括 `protocol_version = 0` 的早期进程），自动通过 `IpcRequest::Shutdown`（必要时回退 `SIGTERM`）平滑替换并拉起同目录新版 `clipd`。

---

## 6. macOS AppKit & GPUI 0.3 关键工程实践

1. **杜绝 GPUI `App` `RefCell` 重入崩溃**：
   - GPUI 0.3 在 `cx.update(...)` 期间持有 `App` 的可变 `RefCell` 借用；若在此栈内同步调用 `NSWindow.setFrame_display`、`orderOut`、`NSApp.activateIgnoringOtherApps` 或 `NSApp.hide`，AppKit 可能同步触发 `windowDidMove:` / `windowDidBecomeKey:` / `windowDidResignKey:` 委托回调导致 `RefCell already borrowed`。
   - 解决方案：在 [crates/clip-platform/src/macos/window.rs](../crates/clip-platform/src/macos/window.rs) 统一通过 GCD 主队列（`dispatch_async_f(&_dispatch_main_q, ...)`）以 FIFO 顺序异步执行窗口定位、配置、激活与隐藏，彻底脱离 GPUI 借用栈。
2. **全屏覆盖 + 截图工具 100% 兼容**：
   - GPUI `WindowKind::PopUp` 默认创建 `NSPanel`，其默认 `level = 101`（`NSPopUpWindowLevel`）且 `hidesOnDeactivate = YES`，会导致触发截图时抽屉 0ms 隐身或被截图层级跳过。
   - 解决方案：所有浮层窗口（主抽屉、Quick Look、编辑器、设置窗、Paste Stack HUD）统一在创建后异步配置为 `NSStatusWindowLevel (25)`（高于 Dock `20` 与全屏应用，低于截图遮罩层）+ `hidesOnDeactivate = false` + `NSWindowSharingType::ReadOnly`；同时失焦回调自动识别系统与第三方截图/录屏进程并豁免自动收起，并配合顶栏 `📌 固定`（`⌘L`）开关。
3. **主线程 `CFRunLoop` 刷新前台应用**：
   - `clipd` 将剪贴板监听留在主线程并通过 `CFRunLoopRunInMode` 泵送事件循环，保证 `NSWorkspace.sharedWorkspace.frontmostApplication` 始终实时准确（而非缓存过期值）；Tokio IPC、定时 GC、异步网页标题抓取与 Apple Vision OCR 均运行在独立工作线程。
4. **防回贴循环采集标记**：
   - `MacAutoPaster::write_clipboard` 写入剪贴板时附加自定义 UTI `io.maccy-neo.self-paste`，`clipd` 监听到含该标记的剪贴板变更时跳过重入库，保护原始 `source_app_name` 与使用统计不被污染。
5. **零额外依赖调用 Apple Vision OCR 与 App Icon 提取**：
   - 直接通过 `objc2::msg_send!` 动态链接系统 `Vision.framework`（`VNRecognizeTextRequest` + `VNImageRequestHandler`，支持 `zh-Hans`/`zh-Hant`/`en-US` Accurate 模式），零第三方模型与体积膨胀。
   - 应用图标通过 `NSImage::TIFFRepresentation` -> `NSBitmapImageRep` 转原生 PNG（避免多页 TIFF 兼容问题），再用 24 色相桶算法提取饱和主色调。

---

## 7. 三端底层适配规划对比

| 核心能力 | macOS（已实现） | Windows（规划中） | Linux X11 & Wayland（规划中） |
| :--- | :--- | :--- | :--- |
| **剪贴板监听** | `NSPasteboard.changeCount` 动态退避轮询 + 主线程 `CFRunLoop` | `AddClipboardFormatListener` (`WM_CLIPBOARDUPDATE`) 事件驱动 | X11 `XFixes` / Wayland `ext-data-control-v1` & `wlr-data-control` |
| **隐私标记拦截** | `ConcealedType` / `TransientType` / `AutoGeneratedType` / 1Password + 黑名单 | `ExcludeClipboardContentFromMonitorProcessing` & `CanIncludeInClipboardHistory == 0` | `x-kde-passwordManagerHint` + 进程黑名单 |
| **浮层抽屉** | `NSPanel` (`NSStatusWindowLevel = 25`, `hidesOnDeactivate = false`, `FullScreenAuxiliary`) | `WS_EX_NOACTIVATE \| WS_EX_TOPMOST \| WS_EX_TOOLWINDOW` | X11 `_NET_WM_STATE_ABOVE` / Wayland `wlr-layer-shell` |
| **自动回贴** | 写入多格式 + `SELF_PASTE_MARKER` + 激活前应用 + `CGEvent` `⌘V` | 恢复前句柄 + `SendInput` `Ctrl+V`（终端改发 `Ctrl+Shift+V`） | X11 `XTest` / Wayland `wtype` 或安全降级为仅复制 |
| **零体积离线 OCR** | **Apple Vision**（已实现） | WinRT `Windows.Media.Ocr` | 可选 `tesseract` / 轻量离线插件 |

---

## 8. 跨平台端到端加密同步规划（Phase 4）

坚持 **BYOS（Bring Your Own Storage）** 与 **零知识加密（Zero-Knowledge E2EE）**：

1. **密钥体系**：用户主口令 -> 本地 `Argon2id` 派生主密钥 -> 存入系统钥匙串（macOS Keychain / Windows Credential Manager / Linux Secret Service）。
2. **数据模型**：Append-Only 增量操作日志（OpLog）+ 内容寻址加密 Blob（`ChaCha20-Poly1305`），相同大对象仅加密上传一次。
3. **后端抽象（`SyncBackend` Trait）**：支持 WebDAV（坚果云 / Nextcloud / NAS）、S3 兼容存储（R2 / MinIO / OSS）、同步目录（Syncthing / iCloud Drive）与局域网 mDNS P2P 直连。

---

## 9. Phase 0 / macOS 里程碑验收记录

- [x] **PoC-1（GPUI 构建与中文 IME 验证）**：macOS Apple Silicon 免 Xcode 编译通过，自研单行/多行输入组件支持中文拼音预编辑与候选词上屏。
- [x] **PoC-2（Paste 风格无焦点底部/顶部抽屉验证）**：支持多显示器光标跟随、全屏 Space 上方弹出、截屏工具兼容与自动回贴。
- [x] **PoC-3（剪贴板监听、隐私拦截与常驻内存验证）**：文本/HTML/RTF/图片/文件采集、密码器隐私标记拦截通过，`clipd` 实测常驻 **12–19 MB RSS**。
- [x] **PoC-4（10 万条数据检索压测）**：`bench_100k_search` 实测 **P50 0.67 ms / P95 1.10 ms / Max 1.25 ms**（远低于 15 ms SLA 红线）。
- [ ] **Windows & Linux 原生事件层验证**：待在 Windows 11 与 Linux (X11/Wayland) 真机环境完成原生监听、回贴与中文 IME 实测。
