# Maccy-Neo 技术架构与跨平台设计文档

- **核心选型**：纯 **Rust** 后台守护进程（`clipd`）+ **GPUI**（Zed 开源 GPU 原生 UI 框架，Apache-2.0）+ **CLI**（`clip-cli`）
- **目标平台**：macOS（Apple Silicon & Intel）、Windows 10/11（x64 & ARM64）、Linux（X11 & Wayland，x64 & ARM64）

---

## 1. 为什么选择 Rust + GPUI（拒绝 Electron & 避开 WebView 陷阱）

### 1.1 方案横向对比决策依据

| 方案 | 常驻内存 | 安装体积 | 唤醒首帧 | 120fps 卡片动效与代码高亮 | 商业/开源协议 | 结论 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Electron** | 300–600 MB+ | 100–180 MB | 150–500 ms | 强 | MIT | **否决**：过于臃肿，违背轻量初衷 |
| **Tauri v2** | 隐藏常驻 80–200 MB；销毁则冷启慢 | 8–15 MB | 销毁重开 150–400 ms | 强 | MIT / Apache-2.0 | **不首选**：WebView 面临“常驻吃内存”与“销毁唤起慢”的两难 |
| **Qt 6 (C++/QML)** | 40–65 MB | 25–45 MB | < 25 ms | 强 | LGPLv3 | 备选：包体积偏大，C++ 构建与依赖分发偏重 |
| **Iced / Slint** | 15–30 MB | 6–12 MB | < 20 ms | 中等 | MIT / Slint 商用受限 | 备选：Slint 许可对商业生态不够友好；Iced 富文本/卡片排版生态较弱 |
| **Rust + GPUI（已选定）** | **守护 10–20 MB；展开 UI 30–65 MB** | **8–15 MB** | **< 15 ms** | **极强（原生 Metal / DX11 / Vulkan）** | **Apache-2.0** | **选定**：一套纯 Rust 代码实现 120fps Paste 级视觉卡片与极低内存占用 |

### 1.2 GPUI 选型的核心优势与前置风控

- **优势**：
  - 原生直调系统 GPU（macOS Metal、Windows DirectX 11、Linux Vulkan），无浏览器引擎、无 GC 停顿。
  - 为 Zed 代码编辑器打造，天然擅长**高帧率虚拟列表/横向流、代码语法高亮、复杂排版与极速键盘事件响应**，极度契合 Paste 风格卡片流。
  - 已独立开源（`zed-industries/gpui`，Apache-2.0），社区已有 `gpui-component` 等高质量组件库可供借鉴或复用。
- **前置风控（Phase 0 必验）**：
  - GPUI 绕过操作系统原生文本控件，需在 **Phase 0 PoC** 阶段实测 **Windows（微软拼音/搜狗）与 Linux（Fcitx5/IBus）下的中文 IME 预编辑与候选框定位**。
  - 需封装各平台的**无焦点悬浮抽屉窗口属性**与**系统托盘/全局快捷键**桥接层。

---

## 2. 系统总体架构（Daemon + Thin UI + CLI 分离）

采用 **后台守护进程与前端视图解耦** 架构：核心采集、隐私过滤、去重存储、全文检索、OCR 与同步全部由无 GUI 依赖的纯 Rust 守护进程 `clipd` 负责，确保极低常驻内存与 7×24 小时零丢数据。

```mermaid
flowchart TD
    subgraph OS["平台抽象层 (crates/clip-platform)"]
        Watch["剪贴板监听<br/>macOS NSPasteboard / Win WM_CLIPBOARDUPDATE<br/>Linux XFixes & Wayland ext-data-control"]
        Paste["焦点恢复与自动回贴<br/>CGEvent / SendInput / XTest & Wayland"]
        Window["无焦点底部抽屉与全屏置顶<br/>NSPanel / WS_EX_NOACTIVATE / layer-shell"]
        OCR["原生零体积 OCR<br/>Apple Vision / WinRT OCR / Linux 可选插件"]
    end

    subgraph Daemon["clipd 后台守护进程 (纯 Rust, 常驻 ~10-20MB)"]
        Privacy["隐私拦截与黑名单<br/>Concealed/Transient + 密码管理器过滤"]
        Ingest["异步采集流水线<br/>BLAKE3 去重 -> 语义识别 -> WebP 缩略图 -> 异步 OCR"]
        Query["混合检索引擎<br/>SQLite FTS5 + 拼音索引 + nucleo SIMD 模糊重排"]
        Stack["Paste Stack 状态机<br/>FIFO / LIFO 队列与多行拆分"]
        Transform["文本转换引擎<br/>内置 30+ 动作 + 外部脚本管道"]
        Sync["E2EE 加密同步引擎<br/>Argon2id + ChaCha20-Poly1305 / WebDAV / S3 / LAN P2P"]
        IPC["本地低延迟 IPC<br/>Unix Domain Socket / Windows Named Pipe"]
    end

    subgraph Store["本地持久化层 (crates/clip-store)"]
        DB["SQLite 3 (WAL 模式)<br/>卡片元数据 / 文本 / FTS5 / Pinboards / 规则"]
        CAS["内容寻址存储 (CAS Blob Store)<br/>原图 / 大富文本 (zstd) / WebP 缩略图"]
    end

    subgraph Clients["客户端层"]
        UI["clip-ui (GPUI 120fps 视觉卡片抽屉)<br/>顶部搜索 & Pinboards + 底部横向虚拟卡片流 + 系统托盘"]
        CLI["clip-cli (命令行工具)<br/>Shell / Neovim / tmux 集成"]
    end

    Watch --> Privacy
    Privacy --> Ingest
    Ingest --> OCR
    Ingest --> DB
    Ingest --> CAS
    DB <--> Query
    DB <--> Sync
    CAS <--> Sync
    Query <--> IPC
    Stack <--> IPC
    Transform <--> IPC
    Ingest --> IPC
    IPC <--> UI
    IPC <--> CLI
    UI --> Window
    UI --> Paste
```

---

## 3. Cargo Workspace 工程目录规划

```text
maccy-neo/
├── Cargo.toml                  # Rust Workspace 根配置
├── docs/                       # 调研、PRD 与架构设计文档
├── crates/
│   ├── clip-core/              # 领域模型、内容语义识别、BLAKE3 哈希、文本转换管道、Paste Stack
│   ├── clip-store/             # SQLite WAL + FTS5 + 拼音索引 + CAS Blob 存储 + 缩略图压缩
│   ├── clip-platform/          # 三端 OS 底层适配（剪贴板监听、回贴、热键、前台 App、原生 OCR）
│   │   ├── src/macos/          # objc2 / Cocoa / NSPasteboard / NSPanel / CGEvent / Vision
│   │   ├── src/windows/        # windows-rs / Win32 Clipboard / SendInput / WinRT OCR
│   │   └── src/linux/          # x11rb (XFixes/XTest) + wayland-client (ext-data-control)
│   ├── clip-ipc/               # 守护进程与 UI/CLI 间的轻量化二进制协议（rkyv / bincode + UDS/NamedPipe）
│   ├── clip-sync/              # P2: E2EE 加密同步抽象（WebDAV / S3 / Folder / mDNS LAN P2P）
│   ├── clipd/                  # 独立后台守护进程可执行文件
│   ├── clip-ui/                # GPUI 主应用（Paste 风格横向卡片流、Pinboards、Quick Look、托盘）
│   └── clip-cli/               # 命令行客户端工具
└── packaging/                  # 三端打包脚本（macOS DMG / Windows MSI / Linux AppImage & Flatpak）
```

> **部署形态优化**：开发与架构上保持 `clipd` 与 `clip-ui` 职责解耦，但在最终分发给普通用户时，可将 `clipd` 内嵌为统一可执行文件的 `--daemon` 子命令（或按需拉起的伴生守护进程），保证单二进制/极简安装包体验。

---

## 4. 数据存储与检索引擎设计

### 4.1 元数据与大对象分离（SQLite + CAS）

避免将数 MB 的高清截图直接塞进 SQLite 导致数据库膨胀和查询退化：

- **SQLite（WAL 模式）**：
  - `clips` 表：`id`、`content_hash`（BLAKE3 唯一键）、`kind`（text / rtf / html / image / files / color / link / code）、`preview_text`、`text_content`（≤ 64 KB 直接内联）、`blob_hash`（> 64 KB 或原图指向 CAS）、`thumb_hash`（WebP 缩略图）、`ocr_text`、`source_app_id`、`source_app_name`、`accent_color`、`title_alias`（用户备注）、`use_count`、`created_at`、`updated_at`、`byte_size`、`meta_json`（宽高、语言、行数、URL 标题等）。
  - `pinboards` 表：`id`、`name`、`icon`、`color`、`sort_order`。
  - `pinboard_items` 表：`pinboard_id`、`clip_id`、`sort_order`、`pinned_at`。
  - `clips_fts`（FTS5 虚拟表）：索引 `preview_text`、`text_content`、`ocr_text`、`title_alias`、`pinyin_full`、`pinyin_initials`、`source_app_name`。
- **CAS Blob Store（内容寻址目录）**：
  - 路径格式：`<data_dir>/blobs/<hash[0..2]>/<hash>.zst`（文本/富文本大对象 zstd 压缩）与 `<data_dir>/thumbs/<hash[0..2]>/<hash>.webp`（卡片展示用缩略图，默认最大边 480px，单张仅 ~10–30 KB）。
  - 引用计数/定时 GC：删除卡片或触发容量上限清理时，异步回收无引用的 Blob 文件。

### 4.2 毫秒级混合检索流水线

1. **查询解析**：提取结构化过滤词（`type:img`、`app:vscode`、`pin:work`）与自由关键词。
2. **快速召回**：利用 SQLite 索引与 FTS5（配合轻量中文分词与拼音索引字段）在 < 5 ms 内召回 Top 500 候选集。
3. **精准重排**：使用 `nucleo`（SIMD 加速模糊匹配器）计算匹配得分，结合时间衰减、置顶加权、历史使用频次排序，流式返回 Top 50 给 GPUI 渲染。

---

## 5. GPUI 横向卡片流性能与内存优化策略

Paste 风格卡片流最容易出现的问题是“图片卡片过多导致显存与内存暴涨”。GPUI 层采用以下关键约束：

1. **严格虚拟滚动（Horizontal Virtualized List）**：仅实例化当前视口内可见的 5–8 张卡片及左右各 2 张缓冲卡片，哪怕历史有 10 万条，DOM/元素树节点始终恒定。
2. **二级缩略图 LRU 纹理缓存**：卡片默认仅加载小尺寸 WebP 缩略图，GPU 纹理缓存设置硬上限（如最多 64 张）；仅当用户按 `Space` 打开 Quick Look 时按需异步解码原图，关闭预览立即释放。
3. **窗口隐藏自动内存瘦身**：当卡片抽屉隐藏超过 N 秒（如 30 秒），自动触发 GPU 纹理缓存裁剪与非必要视图状态回收，确保后台静默总内存回落至极低水位。
4. **语法高亮轻量异步化**：采用 `tree-sitter` 或轻量高亮表仅对卡片前 12 行执行增量高亮，并缓存高亮区间结果，杜绝主线程卡顿。

---

## 6. 三端操作系统底层适配细节

| 核心能力 | macOS | Windows | Linux (X11 & Wayland) |
| :--- | :--- | :--- | :--- |
| **剪贴板变化监听** | `NSPasteboard.general.changeCount` 动态退避轮询（活跃 200ms，空闲/锁屏降频至 1s，CPU < 0.1%） | `AddClipboardFormatListener` 监听 `WM_CLIPBOARDUPDATE`（纯事件驱动，零轮询） | **X11**：`XFixesSelectSelectionInput` 事件驱动；**Wayland**：优先 `ext-data-control-v1`，兼容 `wlr-data-control-unstable-v1`（Sway/Hyprland/KDE）；**GNOME (Mutter)** 提供 XWayland 兜底与可选轻量 GNOME Shell 扩展桥接 |
| **源窗口关闭保活** | 系统原生保活 | 系统原生保活 | X11 / Wayland 源应用退出后会清空剪贴板，`clipd` 监听到变更落盘后主动接管/持久化数据 |
| **密码器隐私过滤** | 严格检查 `org.nspasteboard.ConcealedType` / `TransientType` / `AutoGeneratedType` / `com.agilebits.onepassword` | 严格检查 `ExcludeClipboardContentFromMonitorProcessing` 与 `CanIncludeInClipboardHistory == 0` | 检查 `x-kde-passwordManagerHint` MIME + 常见密码器进程黑名单 |
| **无焦点底部抽屉** | `NSPanel` 设置 `nonactivatingPanel`、`canJoinAllSpaces`、`fullScreenAuxiliary`，不打断全屏 App | `WS_EX_NOACTIVATE \| WS_EX_TOPMOST \| WS_EX_TOOLWINDOW`，弹出前记录 `GetForegroundWindow()` | X11：`_NET_WM_STATE_ABOVE` + 无任务栏提示；Wayland：`wlr-layer-shell` 锚定屏幕底部覆盖层 |
| **自动回贴机制** | 隐藏面板 -> 激活原应用 -> `CGEvent` 发送 `Cmd+V`（引导授予辅助功能权限，无权限优雅降级为仅写入） | 恢复原前台句柄 -> `SendInput` 发送 `Ctrl+V`（自动识别终端类窗口改发 `Ctrl+Shift+V`，支持自定义规则） | X11：`XTest` 发送快捷键（区分终端）；Wayland：支持配置 `wtype`/`ydotool` 或安全降级为“写入剪贴板 + 轻量提示” |
| **来源 App 与图标提取** | `NSWorkspace.shared.frontmostApplication` 提取 Bundle ID、名称与图标主色 | `GetForegroundWindow` -> `GetWindowThreadProcessId` -> 可执行路径与图标提取 | X11：`_NET_ACTIVE_WINDOW` + `_NET_WM_PID` / `WM_CLASS`；Wayland：按合成器支持获取或回退通用标签 |
| **零体积离线 OCR** | 调用系统原生 **Apple Vision** (`VNRecognizeTextRequest`) | 调用系统原生 **WinRT `Windows.Media.Ocr`** | 检测系统 `tesseract` 或按需下载轻量离线 OCR 插件 |

---

## 7. 跨平台端到端加密同步设计（P2）

坚持 **BYOS（Bring Your Own Storage）** 与 **零知识加密（Zero-Knowledge E2EE）**：

1. **密钥体系**：用户输入主口令（Sync Passphrase）-> 本地 `Argon2id` 派生主密钥（Master Key）-> 存入各平台系统安全钥匙串（macOS Keychain / Windows Credential Manager / Linux Secret Service）。
2. **同步数据模型**：采用轻量 **Append-Only 操作日志（OpLog / CRDT-lite）+ 加密 Blob**：
   - 元数据变更（新增、置顶、移入 Pinboard、编辑备注、删除墓碑）序列化后用 `ChaCha20-Poly1305` 加密上传。
   - 大对象 Blob 按内容哈希去重，加密后仅上传一次，避免重复带宽消耗。
3. **后端驱动抽象（`SyncBackend` Trait）**：
   - `WebDavBackend`（坚果云 / Nextcloud / 群晖 NAS）
   - `S3Backend`（Cloudflare R2 / MinIO / 阿里云 OSS / AWS S3）
   - `DirectoryBackend`（直接同步至 Syncthing / Dropbox / iCloud Drive 本地目录）
   - `LanP2PBackend`（局域网 mDNS 发现 + Noise/TLS 双向认证直连）

---

## 8. Phase 0 技术验证（PoC）准出清单

在进入正式业务编码前，计划用 1–2 周完成以下核心风险验证，全部通过即冻结基础底座：

- [ ] **PoC-1（GPUI 三端构建与中文 IME 验证）**：在 macOS、Windows、Linux（X11 & Wayland）分别编译运行 GPUI 最小搜索框窗口，验证中文拼音输入法预编辑、选词、退格与候选框定位无严重阻断缺陷。
- [ ] **PoC-2（Paste 风格底部无焦点抽屉验证）**：验证全屏应用下热键呼出底部横向卡片窗口不抢占 Spaces、关闭后焦点秒回原应用并成功自动粘贴。
- [ ] **PoC-3（三端剪贴板监听与隐私拦截验证）**：验证文本/图片/富文本采集、密码管理器敏感标记拦截、以及后台空闲 1 小时内存稳定在 **< 20 MB**、CPU **< 0.1%**。
- [ ] **PoC-4（10 万条模拟数据压测）**：验证 SQLite WAL + FTS5 + `nucleo` 混合拼音模糊检索耗时 **< 15 ms**，横向卡片虚拟滚动帧率稳定 60–120fps。
