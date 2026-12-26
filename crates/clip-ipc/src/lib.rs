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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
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
        pid: u32,
        rss_kb: u64,
        clip_count: usize,
        paused: bool,
        ignored_privacy_count: u64,
    },
    Clips(SearchResult),
    Clip(Option<Box<ClipItem>>),
    ClipContent(Option<ClipContent>),
    Pinboards(Vec<Pinboard>),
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

    #[tokio::test]
    async fn roundtrip_frame_codec() {
        let req = IpcRequest::Ping;
        let mut buf = Vec::new();
        write_frame(&mut buf, &req).await.unwrap();
        let mut slice = buf.as_slice();
        let decoded: IpcRequest = read_frame(&mut slice).await.unwrap();
        assert!(matches!(decoded, IpcRequest::Ping));
    }
}
