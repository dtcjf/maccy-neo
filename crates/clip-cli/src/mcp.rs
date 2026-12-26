use anyhow::Result;
use clip_core::SearchQuery;
use clip_ipc::{IpcRequest, IpcResponse};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

/// Lightweight Model Context Protocol (MCP) stdio JSON-RPC 2.0 server for AI coding tools
/// (Claude Desktop, Cursor, Zed, VS Code, Antigravity). Read-only by design for safety.
pub async fn run_mcp_stdio(socket_path: &Path) -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                write_json_line(&stdout, &resp)?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        // Notifications have no `id` and expect no response.
        let Some(req_id) = id else {
            continue;
        };

        let response = handle_rpc(socket_path, req_id, method, params).await;
        write_json_line(&stdout, &response)?;
    }
    Ok(())
}

fn write_json_line(stdout: &std::io::Stdout, value: &Value) -> Result<()> {
    let serialized = serde_json::to_string(value)?;
    let mut lock = stdout.lock();
    lock.write_all(serialized.as_bytes())?;
    lock.write_all(b"\n")?;
    lock.flush()?;
    Ok(())
}

async fn send_ipc(socket_path: &Path, req: &IpcRequest) -> Result<IpcResponse> {
    #[cfg(unix)]
    {
        clip_ipc::send_request_to(socket_path, req).await
    }
    #[cfg(windows)]
    {
        let _ = socket_path;
        clip_ipc::send_request(req).await
    }
}

async fn handle_rpc(socket_path: &Path, id: Value, method: &str, params: Value) -> Value {
    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "maccy-neo",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match dispatch_tool(socket_path, name, args).await {
                Ok(text) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }]
                    }
                }),
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{ "type": "text", "text": format!("Error: {err}") }]
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        }),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "clipboard_recent",
            "description": "List recent clipboard history items from Maccy-Neo (excluding sensitive passwords blocked by privacy rules).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "default": 15, "minimum": 1, "maximum": 100 },
                    "pinboard_id": { "type": "integer", "description": "Optional pinboard ID to filter by." }
                }
            }
        },
        {
            "name": "clipboard_search",
            "description": "Search clipboard history with full-text, Chinese pinyin, OCR screenshot text, and structured filters (type:code, type:img, type:link, app:vscode).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search query string." },
                    "limit": { "type": "integer", "default": 15, "minimum": 1, "maximum": 100 },
                    "pinboard_id": { "type": "integer" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "clipboard_get",
            "description": "Retrieve the full text, OCR text, HTML, or file list of a specific clipboard item by its numeric ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer", "description": "Clip ID returned by clipboard_recent or clipboard_search." }
                },
                "required": ["id"]
            }
        },
        {
            "name": "clipboard_list_pinboards",
            "description": "List all user-defined Pinboards (permanent snippet collections).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "clipboard_stack_get",
            "description": "Inspect the current Maccy-Neo Paste Stack (sequential paste queue).",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

async fn dispatch_tool(socket_path: &Path, name: &str, args: Value) -> Result<String> {
    match name {
        "clipboard_recent" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15) as usize;
            let pinboard_id = args.get("pinboard_id").and_then(Value::as_i64);
            let resp = send_ipc(
                socket_path,
                &IpcRequest::QueryClips(SearchQuery {
                    query: String::new(),
                    pinboard_id,
                    limit: limit.clamp(1, 100),
                    offset: 0,
                }),
            )
            .await?;
            Ok(serde_json::to_string_pretty(&resp)?)
        }
        "clipboard_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15) as usize;
            let pinboard_id = args.get("pinboard_id").and_then(Value::as_i64);
            let resp = send_ipc(
                socket_path,
                &IpcRequest::QueryClips(SearchQuery {
                    query,
                    pinboard_id,
                    limit: limit.clamp(1, 100),
                    offset: 0,
                }),
            )
            .await?;
            Ok(serde_json::to_string_pretty(&resp)?)
        }
        "clipboard_get" => {
            let id = args
                .get("id")
                .and_then(Value::as_i64)
                .ok_or_else(|| anyhow::anyhow!("missing integer parameter `id`"))?;
            let resp = send_ipc(socket_path, &IpcRequest::GetClipContent { id }).await?;
            Ok(serde_json::to_string_pretty(&resp)?)
        }
        "clipboard_list_pinboards" => {
            let resp = send_ipc(socket_path, &IpcRequest::ListPinboards).await?;
            Ok(serde_json::to_string_pretty(&resp)?)
        }
        "clipboard_stack_get" => {
            let resp = send_ipc(socket_path, &IpcRequest::GetStack).await?;
            Ok(serde_json::to_string_pretty(&resp)?)
        }
        other => anyhow::bail!("unknown tool: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mcp_initialize_and_tools_list() {
        let dummy = Path::new("/tmp/nonexistent-maccy-neo.sock");
        let init = handle_rpc(dummy, json!(1), "initialize", json!({})).await;
        assert_eq!(init["result"]["serverInfo"]["name"], "maccy-neo");

        let tools = handle_rpc(dummy, json!(2), "tools/list", json!({})).await;
        let arr = tools["result"]["tools"].as_array().unwrap();
        assert_eq!(arr.len(), 5);
        assert!(arr.iter().any(|t| t["name"] == "clipboard_search"));
    }
}
