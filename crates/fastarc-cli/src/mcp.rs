//! Pure-Rust newline-delimited stdio JSON-RPC 2.0 MCP server for MetaPouch.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use fastarc_core::{
    CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EncryptionConfig,
    ExtractOptions, FastArcEngine, FormatId, NoopProgress,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::inbox;

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "metapouch";
const MIN_PREVIEW_BYTES: usize = 1;
const DEFAULT_PREVIEW_BYTES: usize = 65_536;
const MAX_PREVIEW_BYTES: usize = 1_048_576;
const MAX_HEX_DUMP_BYTES: usize = 4_096;

/// Run the MCP server over standard input and standard output.
pub fn serve_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(stdin.lock(), stdout.lock())
}

/// Run the MCP server over any buffered reader and writer.
pub fn serve<R: BufRead, W: Write>(mut reader: R, mut writer: W) -> io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(msg) => handle_message(&msg),
            Err(err) => Some(rpc_error(
                Value::Null,
                -32700,
                format!("Parse error: {err}"),
            )),
        };

        if let Some(resp) = response {
            let encoded = serde_json::to_string(&resp).map_err(io::Error::other)?;
            writeln!(writer, "{encoded}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Emit a ready-to-paste `mcpServers.metapouch` JSON configuration snippet.
#[must_use]
pub fn print_mcp_config() -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "metapouch".to_owned());
    let config = json!({
        "mcpServers": {
            "metapouch": {
                "command": exe,
                "args": ["mcp"]
            }
        }
    });
    serde_json::to_string_pretty(&config).unwrap_or_else(|_| {
        r#"{"mcpServers":{"metapouch":{"command":"metapouch","args":["mcp"]}}}"#.to_owned()
    })
}

fn handle_message(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return id.map(|req_id| rpc_error(req_id, -32600, "Invalid Request: missing method"));
    };

    // Notifications carry no `id` and must not receive a response.
    let req_id = id?;

    let resp = match method {
        "initialize" => rpc_ok(
            req_id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        ),
        "ping" => rpc_ok(req_id, json!({})),
        "tools/list" => rpc_ok(req_id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let params = msg.get("params");
            match params.and_then(|p| p.get("name")).and_then(Value::as_str) {
                Some(name) => {
                    let args = params
                        .and_then(|p| p.get("arguments"))
                        .filter(|v| v.is_object());
                    let result = dispatch_tool(name, args);
                    rpc_ok(req_id, result)
                }
                None => rpc_error(req_id, -32602, "Invalid params: missing tool name"),
            }
        }
        other => rpc_error(req_id, -32601, format!("Method not found: {other}")),
    };
    Some(resp)
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

fn tool_text_result(text: impl Into<String>, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text.into() }],
        "isError": is_error,
    })
}

fn tool_json_result<T: Serialize>(value: &T) -> Value {
    match serde_json::to_string_pretty(value) {
        Ok(text) => tool_text_result(text, false),
        Err(err) => tool_text_result(format!("serialization error: {err}"), true),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "metapouch_info",
            "description": "Inspect archive format, size, entry count, codec breakdown, alignment, seekability, and encryption metadata without requiring a password.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the archive file." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "metapouch_list",
            "description": "List entries inside an archive without extracting payloads.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the archive file." },
                    "password": { "type": "string", "description": "Optional decryption password." },
                    "keyfile": { "type": "string", "description": "Optional decryption keyfile path." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "metapouch_read_entry",
            "description": "Read a preview slice of a single archive entry in memory (zero-extract). Returns UTF-8 text when valid, otherwise a hex dump summary.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the archive file." },
                    "entry": { "type": "string", "description": "Entry path inside the archive." },
                    "max_bytes": {
                        "type": "integer",
                        "description": "Maximum bytes to read (clamped to 1..=1048576, default 65536).",
                        "minimum": 1,
                        "maximum": 1048576
                    },
                    "password": { "type": "string", "description": "Optional decryption password." },
                    "keyfile": { "type": "string", "description": "Optional decryption keyfile path." }
                },
                "required": ["path", "entry"]
            }
        },
        {
            "name": "metapouch_extract",
            "description": "Extract archive contents (or selected entries) into an output directory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the archive file." },
                    "out_dir": { "type": "string", "description": "Destination directory for extracted files." },
                    "only": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of entry paths or prefixes to extract."
                    },
                    "password": { "type": "string", "description": "Optional decryption password." },
                    "keyfile": { "type": "string", "description": "Optional decryption keyfile path." }
                },
                "required": ["path", "out_dir"]
            }
        },
        {
            "name": "metapouch_compress",
            "description": "Compress files or directories into an archive with optional codec, level, and encryption.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "inputs": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Input file or directory paths."
                    },
                    "output": { "type": "string", "description": "Output archive file path." },
                    "format": { "type": "string", "description": "Optional format override (zip, mpch, tar.zst, tar.gz, etc.)." },
                    "codec": { "type": "string", "description": "Optional codec override (store, deflate, zstd, lz4, brotli, bzip2, xz, lzma, snappy, lzip)." },
                    "level": { "type": "integer", "description": "Optional codec-specific compression level." },
                    "cipher": { "type": "string", "description": "Optional cipher override (aes256-gcm, xchacha20-poly1305, winzip-aes256, none)." },
                    "password": { "type": "string", "description": "Optional encryption password." },
                    "keyfile": { "type": "string", "description": "Optional encryption keyfile path." }
                },
                "required": ["inputs", "output"]
            }
        },
        {
            "name": "metapouch_verify",
            "description": "Verify archive integrity (checksums, framing, and decryption tags) without writing extracted files to disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the archive file." },
                    "password": { "type": "string", "description": "Optional decryption password." },
                    "keyfile": { "type": "string", "description": "Optional decryption keyfile path." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "metapouch_get_inbox",
            "description": "Read paths handed off from the MetaPouch GUI inbox, optionally clearing the inbox afterwards.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "clear": {
                        "type": "boolean",
                        "description": "If true, clear the inbox file after reading it."
                    }
                }
            }
        }
    ])
}

fn dispatch_tool(name: &str, args: Option<&Value>) -> Value {
    let empty = Value::Null;
    let a = args.unwrap_or(&empty);
    match name {
        "metapouch_info" => call_info(a),
        "metapouch_list" => call_list(a),
        "metapouch_read_entry" => call_read_entry(a),
        "metapouch_extract" => call_extract(a),
        "metapouch_compress" => call_compress(a),
        "metapouch_verify" => call_verify(a),
        "metapouch_get_inbox" => call_get_inbox(a),
        other => tool_text_result(format!("unknown tool: {other}"), true),
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing or invalid string argument '{key}'"))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn opt_str_vec(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let arr = val
        .as_array()
        .ok_or_else(|| format!("argument '{key}' must be an array of strings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| format!("argument '{key}' elements must be strings"))?;
        out.push(s.to_owned());
    }
    Ok(Some(out))
}

fn build_credentials(args: &Value) -> Option<DecryptCredentials> {
    let password = opt_str(args, "password");
    let keyfile = opt_str(args, "keyfile").map(PathBuf::from);
    if password.is_none() && keyfile.is_none() {
        None
    } else {
        Some(DecryptCredentials { password, keyfile })
    }
}

fn call_info(args: &Value) -> Value {
    let path = match req_str(args, "path") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    match FastArcEngine::info(Path::new(path)) {
        Ok(info) => tool_json_result(&info),
        Err(e) => tool_text_result(e.to_string(), true),
    }
}

fn call_list(args: &Value) -> Value {
    let path = match req_str(args, "path") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    let creds = build_credentials(args);
    match FastArcEngine::list_with_credentials(Path::new(path), creds.as_ref()) {
        Ok(entries) => tool_json_result(&entries),
        Err(e) => tool_text_result(e.to_string(), true),
    }
}

fn clamp_max_bytes(raw: Option<&Value>) -> usize {
    let Some(val) = raw else {
        return DEFAULT_PREVIEW_BYTES;
    };
    if let Some(v) = val.as_u64() {
        let clamped = v.clamp(MIN_PREVIEW_BYTES as u64, MAX_PREVIEW_BYTES as u64);
        usize::try_from(clamped).unwrap_or(MAX_PREVIEW_BYTES)
    } else if val.as_i64().is_some() {
        MIN_PREVIEW_BYTES
    } else {
        DEFAULT_PREVIEW_BYTES
    }
}

fn format_hex_dump(bytes: &[u8]) -> String {
    let shown = &bytes[..bytes.len().min(MAX_HEX_DUMP_BYTES)];
    let mut out = format!(
        "Binary data ({} bytes; showing first {} bytes as hex):\n",
        bytes.len(),
        shown.len()
    );
    for (i, chunk) in shown.chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", i * 16));
        for j in 0..16 {
            if let Some(b) = chunk.get(j) {
                out.push_str(&format!("{b:02x} "));
            } else {
                out.push_str("   ");
            }
            if j == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &b in chunk {
            let ch = if b.is_ascii_graphic() || b == b' ' {
                char::from(b)
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push_str("|\n");
    }
    if bytes.len() > shown.len() {
        out.push_str(&format!(
            "... ({} additional bytes omitted)\n",
            bytes.len() - shown.len()
        ));
    }
    out
}

fn call_read_entry(args: &Value) -> Value {
    let path = match req_str(args, "path") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    let entry = match req_str(args, "entry") {
        Ok(e) => e,
        Err(e) => return tool_text_result(e, true),
    };
    let max_bytes = clamp_max_bytes(args.get("max_bytes"));
    let creds = build_credentials(args);
    match FastArcEngine::read_entry_preview_with_credentials(
        Path::new(path),
        entry,
        max_bytes,
        creds.as_ref(),
    ) {
        Ok(bytes) => {
            let text = match std::str::from_utf8(&bytes) {
                Ok(s) => s.to_owned(),
                Err(_) => format_hex_dump(&bytes),
            };
            tool_text_result(text, false)
        }
        Err(e) => tool_text_result(e.to_string(), true),
    }
}

fn call_extract(args: &Value) -> Value {
    let path = match req_str(args, "path") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    let out_dir = match req_str(args, "out_dir") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    let filter_entries = match opt_str_vec(args, "only") {
        Ok(Some(v)) if !v.is_empty() => Some(v),
        Ok(_) => None,
        Err(e) => return tool_text_result(e, true),
    };
    let opts = ExtractOptions {
        threads: None,
        overwrite: true,
        filter_entries,
        verify_checksums: true,
        smart_extract: false,
        credentials: build_credentials(args),
    };
    let cancel = CancelToken::new();
    match FastArcEngine::extract(
        Path::new(path),
        Path::new(out_dir),
        &opts,
        &NoopProgress,
        &cancel,
    ) {
        Ok(stats) => tool_json_result(&stats),
        Err(e) => tool_text_result(e.to_string(), true),
    }
}

fn call_compress(args: &Value) -> Value {
    let inputs_raw = match opt_str_vec(args, "inputs") {
        Ok(Some(v)) if !v.is_empty() => v,
        Ok(_) => return tool_text_result("missing or empty 'inputs' array", true),
        Err(e) => return tool_text_result(e, true),
    };
    let output = match req_str(args, "output") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    let parsed_format = match opt_str(args, "format") {
        Some(name) => match FormatId::from_name(&name) {
            Some(fmt) => Some(fmt),
            None => return tool_text_result(format!("unknown format: '{name}'"), true),
        },
        None => None,
    };
    let parsed_codec = match opt_str(args, "codec") {
        Some(name) => match CodecId::from_name(&name) {
            Some(codec) => Some(codec),
            None => return tool_text_result(format!("unknown codec: '{name}'"), true),
        },
        None => None,
    };
    let parsed_cipher = match opt_str(args, "cipher") {
        Some(name) => match CipherId::from_name(&name) {
            Some(cipher) => Some(cipher),
            None => return tool_text_result(format!("unknown cipher: '{name}'"), true),
        },
        None => None,
    };
    let level = match args.get("level") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64().and_then(|n| i32::try_from(n).ok()) {
            Some(lvl) => Some(lvl),
            None => return tool_text_result("argument 'level' must be a 32-bit integer", true),
        },
    };

    let output_path = Path::new(output);
    let effective_format = parsed_format
        .or_else(|| FormatId::from_path(output_path))
        .unwrap_or(FormatId::Zip);
    let password = opt_str(args, "password");
    let keyfile = opt_str(args, "keyfile").map(PathBuf::from);
    let encryption = if password.is_some()
        || keyfile.is_some()
        || matches!(parsed_cipher, Some(c) if c != CipherId::None)
    {
        let chosen_cipher = parsed_cipher.unwrap_or(match effective_format {
            FormatId::Mpch => CipherId::Aes256Gcm,
            FormatId::Zip => CipherId::WinZipAes256,
            FormatId::SevenZ => CipherId::SevenZAes256,
            _ => CipherId::Aes256Gcm,
        });
        if chosen_cipher == CipherId::None {
            None
        } else {
            Some(EncryptionConfig {
                cipher: chosen_cipher,
                password,
                keyfile,
                ..EncryptionConfig::default()
            })
        }
    } else {
        None
    };

    let input_paths: Vec<PathBuf> = inputs_raw.into_iter().map(PathBuf::from).collect();
    let opts = CompressOptions {
        format: parsed_format,
        codec: parsed_codec,
        level,
        encryption,
        ..CompressOptions::default()
    };
    let cancel = CancelToken::new();
    match FastArcEngine::compress(&input_paths, output_path, &opts, &NoopProgress, &cancel) {
        Ok(stats) => tool_json_result(&stats),
        Err(e) => tool_text_result(e.to_string(), true),
    }
}

fn call_verify(args: &Value) -> Value {
    let path = match req_str(args, "path") {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    let creds = build_credentials(args);
    let cancel = CancelToken::new();
    match FastArcEngine::test_with_credentials(
        Path::new(path),
        None,
        creds.as_ref(),
        &NoopProgress,
        &cancel,
    ) {
        Ok(stats) => tool_json_result(&stats),
        Err(e) => tool_text_result(e.to_string(), true),
    }
}

fn call_get_inbox(args: &Value) -> Value {
    let clear = args.get("clear").and_then(Value::as_bool).unwrap_or(false);
    let payload = match inbox::read_inbox() {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    if clear && let Err(e) = inbox::clear_inbox() {
        return tool_text_result(e, true);
    }
    tool_json_result(&payload)
}

#[cfg(test)]
fn call_get_inbox_at(path: &Path, clear: bool) -> Value {
    let payload = match inbox::read_inbox_from(path) {
        Ok(p) => p,
        Err(e) => return tool_text_result(e, true),
    };
    if clear && let Err(e) = inbox::clear_inbox_at(path) {
        return tool_text_result(e, true);
    }
    tool_json_result(&payload)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use super::*;
    use crate::inbox::InboxPayload;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn run_rpc(requests: &[Value]) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
        let mut input = String::new();
        for req in requests {
            input.push_str(&serde_json::to_string(req)?);
            input.push('\n');
        }
        let mut output = Vec::new();
        serve(Cursor::new(input.into_bytes()), &mut output)?;
        let out_str = String::from_utf8(output)?;
        let mut responses = Vec::new();
        for line in out_str.lines() {
            responses.push(serde_json::from_str(line)?);
        }
        Ok(responses)
    }

    fn temp_test_dir(label: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let unique = format!(
            "metapouch_mcp_test_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn initialize_and_notification_and_unknown_method() -> TestResult {
        let resps = run_rpc(&[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "does/not_exist" }),
        ])?;

        assert_eq!(resps.len(), 3);
        assert_eq!(resps[0]["id"], 1);
        assert_eq!(resps[0]["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(resps[0]["result"]["serverInfo"]["name"], SERVER_NAME);
        assert_eq!(resps[1]["id"], 2);
        assert_eq!(resps[1]["result"], json!({}));
        assert_eq!(resps[2]["id"], 3);
        assert_eq!(resps[2]["error"]["code"], -32601);
        Ok(())
    }

    #[test]
    fn tools_list_exposes_all_seven_tools() -> TestResult {
        let resps = run_rpc(&[json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/list" })])?;
        assert_eq!(resps.len(), 1);
        let tools = resps[0]["result"]["tools"]
            .as_array()
            .ok_or("tools must be array")?;
        assert_eq!(tools.len(), 7);
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        for expected in [
            "metapouch_info",
            "metapouch_list",
            "metapouch_read_entry",
            "metapouch_extract",
            "metapouch_compress",
            "metapouch_verify",
            "metapouch_get_inbox",
        ] {
            assert!(names.contains(&expected), "missing tool {expected}");
        }
        Ok(())
    }

    #[test]
    fn info_and_read_entry_and_clamp() -> TestResult {
        let dir = temp_test_dir("archive")?;
        let sample = dir.join("hello.txt");
        let content = "MetaPouch MCP preview test content!";
        fs::write(&sample, content)?;
        let archive = dir.join("sample.zip");
        let opts = CompressOptions::default();
        FastArcEngine::compress(
            &[sample],
            &archive,
            &opts,
            &NoopProgress,
            &CancelToken::new(),
        )?;

        let archive_str = archive.to_string_lossy().into_owned();
        let resps = run_rpc(&[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "metapouch_info",
                    "arguments": { "path": archive_str }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "metapouch_read_entry",
                    "arguments": { "path": archive_str, "entry": "hello.txt", "max_bytes": 9 }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "metapouch_read_entry",
                    "arguments": { "path": archive_str, "entry": "hello.txt", "max_bytes": 99_999_999 }
                }
            }),
        ])?;

        assert_eq!(resps.len(), 3);
        assert_eq!(resps[0]["result"]["isError"], false);
        let info_text = resps[0]["result"]["content"][0]["text"]
            .as_str()
            .ok_or("info text missing")?;
        let info_json: Value = serde_json::from_str(info_text)?;
        assert_eq!(info_json["entry_count"], 1);
        assert_eq!(info_json["encrypted"], false);

        assert_eq!(resps[1]["result"]["isError"], false);
        assert_eq!(resps[1]["result"]["content"][0]["text"], "MetaPouch");

        assert_eq!(resps[2]["result"]["isError"], false);
        assert_eq!(resps[2]["result"]["content"][0]["text"], content);

        assert_eq!(clamp_max_bytes(Some(&json!(0))), MIN_PREVIEW_BYTES);
        assert_eq!(clamp_max_bytes(Some(&json!(9_999_999))), MAX_PREVIEW_BYTES);
        assert_eq!(clamp_max_bytes(None), DEFAULT_PREVIEW_BYTES);

        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn get_inbox_reads_and_clears_temp_file() -> TestResult {
        let dir = temp_test_dir("inbox")?;
        let path = dir.join("inbox.json");
        let payload = InboxPayload {
            updated_unix_secs: 1_760_000_000,
            paths: vec!["D:/archives/test.mpch".to_owned()],
            note: Some("inspect me".to_owned()),
        };
        fs::write(&path, serde_json::to_string(&payload)?)?;

        let read_only = call_get_inbox_at(&path, false);
        assert_eq!(read_only["isError"], false);
        let text = read_only["content"][0]["text"]
            .as_str()
            .ok_or("inbox text missing")?;
        let parsed: InboxPayload = serde_json::from_str(text)?;
        assert_eq!(parsed, payload);
        assert!(path.exists());

        let cleared = call_get_inbox_at(&path, true);
        assert_eq!(cleared["isError"], false);
        assert!(!path.exists());

        let missing = call_get_inbox_at(&path, false);
        assert_eq!(missing["isError"], false);
        let empty_text = missing["content"][0]["text"]
            .as_str()
            .ok_or("empty inbox text missing")?;
        let empty_payload: InboxPayload = serde_json::from_str(empty_text)?;
        assert_eq!(empty_payload, InboxPayload::default());

        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn mcp_config_is_valid_json() -> TestResult {
        let raw = print_mcp_config();
        let val: Value = serde_json::from_str(&raw)?;
        assert_eq!(val["mcpServers"]["metapouch"]["args"], json!(["mcp"]));
        assert!(val["mcpServers"]["metapouch"]["command"].is_string());
        Ok(())
    }
}
