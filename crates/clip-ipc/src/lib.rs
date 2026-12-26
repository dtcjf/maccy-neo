use anyhow::{Context, Result};
use clip_core::{
    AppConfig, CleanupReport, ClipContent, ClipItem, Pinboard, SearchQuery, SearchResult,
    StackEntry, StackMode, StackState,
};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
/// Wire protocol version verified during `Ping`/`Pong` handshake so `clip-ui` can
/// automatically restart an outdated background `clipd` after an upgrade.
pub const IPC_PROTOCOL_VERSION: u32 = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    Shutdown,
    QueryClips(SearchQuery),
    GetClipContent { id: i64 },
    TouchClip { id: i64 },
    DeleteClip { id: i64 },
    RenameClip { id: i64, title_alias: Option<String> },
    EditClipText { id: i64, text: String },
    ListPinboards,
    CreatePinboard { name: String, icon: String, color: u32 },
    UpdatePinboard { id: i64, name: String, icon: String, color: u32 },
    DeletePinboard { id: i64 },
    TogglePinboard { clip_id: i64, pinboard_id: i64 },
    ClearHistory { keep_pinned: bool },
    GetConfig,
    UpdateConfig(AppConfig),
    RunCleanup,
    RunOcr { id: i64 },
    GetStack,
    SetStackActive { active: bool, mode: StackMode },
    StackPushClips { clip_ids: Vec<i64> },
    StackSplitText { text: String },
    StackPopNext,
    StackPopAt { index: usize },
    StackRemoveAt { index: usize },
    StackClear,
    SetPaused { paused: bool },
    SeedMockData { count: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong {
        #[serde(default)]
        protocol_version: u32,
        pid: u32,
        rss_kb: u64,
        clip_count: usize,
        paused: bool,
        ignored_privacy_count: u64,
    },
    Clips(SearchResult),
    Clip {
        clip: Option<Box<ClipItem>>,
    },
    ClipContent {
        content: Option<ClipContent>,
    },
    Pinboards {
        pinboards: Vec<Pinboard>,
    },
    Pinboard(Pinboard),
    PinnedState {
        pinned: bool,
    },
    Config(AppConfig),
    Cleanup(CleanupReport),
    OcrText {
        id: i64,
        text: String,
    },
    Stack(StackState),
    StackPopped {
        entry: Option<StackEntry>,
        state: StackState,
    },
    Seeded {
        count: usize,
        elapsed_ms: f64,
    },
    Ok,
    Error {
        message: String,
    },
}

pub fn default_endpoint_path() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("io", "maccy-neo", "maccy-neo") {
        let dir = proj
            .runtime_dir()
            .unwrap_or_else(|| proj.data_local_dir());
        let _ = std::fs::create_dir_all(dir);
        dir.join("maccy-neo.sock")
    } else {
        std::env::temp_dir().join("maccy-neo.sock")
    }
}

pub async fn write_frame<W, T>(writer: &mut W, value: &T) -> Result<()>
where
    W: AsyncWriteExt + Unpin,
    T: Serialize,
{
    let payload = serde_json::to_vec(value)?;
    let len = payload.len() as u32;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R, T>(reader: &mut R) -> Result<T>
where
    R: AsyncReadExt + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        anyhow::bail!("IPC frame too large: {len} bytes");
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    let val = serde_json::from_slice(&buf)?;
    Ok(val)
}

#[cfg(unix)]
pub async fn send_request(req: &IpcRequest) -> Result<IpcResponse> {
    send_request_to(&default_endpoint_path(), req).await
}

#[cfg(unix)]
pub async fn send_request_to(path: &std::path::Path, req: &IpcRequest) -> Result<IpcResponse> {
    let mut stream = tokio::net::UnixStream::connect(path)
        .await
        .with_context(|| format!("connect to clipd at {}", path.display()))?;
    write_frame(&mut stream, req).await?;
    read_frame(&mut stream).await
}

#[cfg(windows)]
pub async fn send_request(req: &IpcRequest) -> Result<IpcResponse> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let mut client = ClientOptions::new()
        .open(r"\\.\pipe\maccy-neo")
        .context("connect to clipd named pipe")?;
    write_frame(&mut client, req).await?;
    read_frame(&mut client).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use clip_core::{ClipKind, ClipMeta};

    async fn assert_frame_roundtrip<T>(value: &T) -> T
    where
        T: Serialize + for<'de> Deserialize<'de>,
    {
        let mut buf = Vec::new();
        write_frame(&mut buf, value)
            .await
            .expect("write_frame must succeed for all IPC variants");
        let mut slice = buf.as_slice();
        read_frame(&mut slice)
            .await
            .expect("read_frame must succeed for all IPC variants")
    }

    #[tokio::test]
    async fn roundtrip_all_ipc_request_and_response_variants() {
        let sample_item = ClipItem {
            id: 42,
            content_hash: "abc123".into(),
            kind: ClipKind::Text,
            preview_text: "hello".into(),
            title_alias: Some("Greeting".into()),
            source_app_id: "com.apple.Terminal".into(),
            source_app_name: "Terminal".into(),
            source_app_icon: None,
            accent_color: 0x3B82F6,
            thumb_path: None,
            byte_size: 5,
            use_count: 1,
            created_at_ms: 1_700_000_000_000,
            updated_at_ms: 1_700_000_000_000,
            meta: ClipMeta::default(),
            pinboard_ids: vec![1],
            ocr_text: Some("ocr".into()),
        };
        let sample_content = ClipContent {
            id: 42,
            kind: ClipKind::Text,
            text: Some("hello world".into()),
            html: Some("<b>hello</b>".into()),
            rtf: Some(b"{\\rtf1 hello}".to_vec()),
            image_path: None,
            files: vec!["/tmp/a.txt".into()],
            ocr_text: Some("ocr".into()),
        };
        let sample_pinboard = Pinboard {
            id: 1,
            name: "常用".into(),
            icon: "★".into(),
            color: 0xF59E0B,
            sort_order: 0,
        };
        let sample_entry = StackEntry {
            entry_id: 1,
            clip_id: Some(42),
            inline_text: None,
            preview: "hello".into(),
            kind: ClipKind::Text,
        };

        let requests = vec![
            IpcRequest::Ping,
            IpcRequest::Shutdown,
            IpcRequest::QueryClips(SearchQuery::default()),
            IpcRequest::GetClipContent { id: 42 },
            IpcRequest::TouchClip { id: 42 },
            IpcRequest::DeleteClip { id: 42 },
            IpcRequest::RenameClip {
                id: 42,
                title_alias: Some("alias".into()),
            },
            IpcRequest::EditClipText {
                id: 42,
                text: "edited".into(),
            },
            IpcRequest::ListPinboards,
            IpcRequest::CreatePinboard {
                name: "Dev".into(),
                icon: "💻".into(),
                color: 0x3B82F6,
            },
            IpcRequest::UpdatePinboard {
                id: 1,
                name: "Dev".into(),
                icon: "💻".into(),
                color: 0x3B82F6,
            },
            IpcRequest::DeletePinboard { id: 1 },
            IpcRequest::TogglePinboard {
                clip_id: 42,
                pinboard_id: 1,
            },
            IpcRequest::ClearHistory { keep_pinned: true },
            IpcRequest::GetConfig,
            IpcRequest::UpdateConfig(AppConfig::default()),
            IpcRequest::RunCleanup,
            IpcRequest::RunOcr { id: 42 },
            IpcRequest::GetStack,
            IpcRequest::SetStackActive {
                active: true,
                mode: StackMode::Fifo,
            },
            IpcRequest::StackPushClips { clip_ids: vec![42] },
            IpcRequest::StackSplitText {
                text: "a\nb".into(),
            },
            IpcRequest::StackPopNext,
            IpcRequest::StackPopAt { index: 0 },
            IpcRequest::StackRemoveAt { index: 0 },
            IpcRequest::StackClear,
            IpcRequest::SetPaused { paused: true },
            IpcRequest::SeedMockData { count: 10 },
        ];
        for req in &requests {
            let decoded: IpcRequest = assert_frame_roundtrip(req).await;
            // Exhaustive match forces compile-time coverage when new request variants are added.
            match decoded {
                IpcRequest::Ping
                | IpcRequest::Shutdown
                | IpcRequest::QueryClips(_)
                | IpcRequest::GetClipContent { .. }
                | IpcRequest::TouchClip { .. }
                | IpcRequest::DeleteClip { .. }
                | IpcRequest::RenameClip { .. }
                | IpcRequest::EditClipText { .. }
                | IpcRequest::ListPinboards
                | IpcRequest::CreatePinboard { .. }
                | IpcRequest::UpdatePinboard { .. }
                | IpcRequest::DeletePinboard { .. }
                | IpcRequest::TogglePinboard { .. }
                | IpcRequest::ClearHistory { .. }
                | IpcRequest::GetConfig
                | IpcRequest::UpdateConfig(_)
                | IpcRequest::RunCleanup
                | IpcRequest::RunOcr { .. }
                | IpcRequest::GetStack
                | IpcRequest::SetStackActive { .. }
                | IpcRequest::StackPushClips { .. }
                | IpcRequest::StackSplitText { .. }
                | IpcRequest::StackPopNext
                | IpcRequest::StackPopAt { .. }
                | IpcRequest::StackRemoveAt { .. }
                | IpcRequest::StackClear
                | IpcRequest::SetPaused { .. }
                | IpcRequest::SeedMockData { .. } => {}
            }
        }

        let responses = vec![
            IpcResponse::Pong {
                protocol_version: IPC_PROTOCOL_VERSION,
                pid: 1234,
                rss_kb: 16384,
                clip_count: 61,
                paused: false,
                ignored_privacy_count: 2,
            },
            IpcResponse::Clips(SearchResult {
                items: vec![sample_item.clone()],
                total_count: 1,
                query_ms: 0.42,
            }),
            IpcResponse::Clip {
                clip: Some(Box::new(sample_item)),
            },
            IpcResponse::Clip { clip: None },
            IpcResponse::ClipContent {
                content: Some(sample_content),
            },
            IpcResponse::ClipContent { content: None },
            IpcResponse::Pinboards {
                pinboards: vec![sample_pinboard.clone()],
            },
            IpcResponse::Pinboards { pinboards: vec![] },
            IpcResponse::Pinboard(sample_pinboard),
            IpcResponse::PinnedState { pinned: true },
            IpcResponse::Config(AppConfig::default()),
            IpcResponse::Cleanup(CleanupReport::default()),
            IpcResponse::OcrText {
                id: 42,
                text: "hello".into(),
            },
            IpcResponse::Stack(StackState {
                active: true,
                mode: StackMode::Fifo,
                items: vec![sample_entry.clone()],
            }),
            IpcResponse::StackPopped {
                entry: Some(sample_entry),
                state: StackState::default(),
            },
            IpcResponse::StackPopped {
                entry: None,
                state: StackState::default(),
            },
            IpcResponse::Seeded {
                count: 10,
                elapsed_ms: 1.5,
            },
            IpcResponse::Ok,
            IpcResponse::Error {
                message: "boom".into(),
            },
        ];
        for resp in &responses {
            let decoded: IpcResponse = assert_frame_roundtrip(resp).await;
            // Exhaustive match forces compile-time coverage when new response variants are added.
            match decoded {
                IpcResponse::Pong { .. }
                | IpcResponse::Clips(_)
                | IpcResponse::Clip { .. }
                | IpcResponse::ClipContent { .. }
                | IpcResponse::Pinboards { .. }
                | IpcResponse::Pinboard(_)
                | IpcResponse::PinnedState { .. }
                | IpcResponse::Config(_)
                | IpcResponse::Cleanup(_)
                | IpcResponse::OcrText { .. }
                | IpcResponse::Stack(_)
                | IpcResponse::StackPopped { .. }
                | IpcResponse::Seeded { .. }
                | IpcResponse::Ok
                | IpcResponse::Error { .. } => {}
            }
        }

        // Legacy Pong JSON without `protocol_version` must still deserialize as version 0
        // so `clip-ui` can cleanly detect and replace older background `clipd` instances.
        let legacy_pong = br#"{"type":"pong","pid":98541,"rss_kb":18000,"clip_count":61,"paused":false,"ignored_privacy_count":0}"#;
        let parsed: IpcResponse = serde_json::from_slice(legacy_pong).unwrap();
        match parsed {
            IpcResponse::Pong {
                protocol_version,
                pid,
                ..
            } => {
                assert_eq!(protocol_version, 0);
                assert_eq!(pid, 98541);
            }
            other => panic!("unexpected legacy pong parse: {other:?}"),
        }
    }
}
