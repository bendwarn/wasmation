//! One stdio MCP session owned by the worker, backed by the official macOS app.
use anyhow::{Context, Result, bail, ensure};
use rustomation::{ipc::MAX_REPLY, permissions::driver_executable, run::Cancel};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

const PROTOCOL: &str = "2025-06-18";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const REQUIRED_TOOLS: &[(&str, &[&str])] = &[
    ("check_permissions", &["prompt"]),
    ("list_apps", &[]),
    ("list_windows", &["pid", "on_screen_only"]),
    (
        "get_window_state",
        &[
            "pid",
            "window_id",
            "include_screenshot",
            "include_accessibility_tree",
            "tree_format",
            "max_elements",
            "max_image_dimension",
            "screenshot_format",
        ],
    ),
    (
        "click",
        &["target", "delivery_mode", "x", "y", "button", "count"],
    ),
    (
        "press_key",
        &["target", "delivery_mode", "key", "modifiers"],
    ),
    ("type_text", &["target", "delivery_mode", "text"]),
    (
        "scroll",
        &["target", "delivery_mode", "x", "y", "direction", "amount"],
    ),
    (
        "drag",
        &[
            "target",
            "delivery_mode",
            "from_x",
            "from_y",
            "to_x",
            "to_y",
        ],
    ),
    ("set_value", &["element_token", "value"]),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolReply {
    #[serde(default)]
    pub structured_content: Value,
    #[serde(default)]
    pub content: Vec<Content>,
    #[serde(default)]
    is_error: bool,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
    #[serde(other)]
    Other,
}

impl ToolReply {
    pub fn check_cursor_hidden(self) -> Result<()> {
        let refusal = &self.structured_content["refusal"];
        if self.is_error
            && refusal["code"] == "facility_unavailable"
            && refusal["facility"] == "macos_cursor_overlay"
            && matches!(
                refusal["reason"].as_str(),
                Some("not_enabled_by_host" | "suppressed_for_session")
            )
        {
            return Ok(());
        }
        let reply = self.checked("set_agent_cursor")?;
        ensure!(
            reply.structured_content["enabled"] == false,
            "Cua Driver 未確認已隱藏 CLI 游標"
        );
        Ok(())
    }

    pub fn checked(self, name: &str) -> Result<Self> {
        if self.is_error {
            // Driver summaries can contain the text supplied to type_text.
            let code = self
                .structured_content
                .get("code")
                .or_else(|| self.structured_content.pointer("/refusal/code"))
                .or_else(|| self.structured_content.pointer("/error/code"))
                .and_then(Value::as_str)
                .filter(|code| {
                    code.len() <= 80 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .unwrap_or("unknown");
            if code == "permissions_pending" {
                bail!(
                    "Cua Driver 正在等待授權。請完成系統提示。若未出現提示，請在終端機執行 `cua-driver permissions grant`。"
                );
            }
            bail!("Cua Driver {name} 未完成（{code}）");
        }
        ensure!(
            self.structured_content.is_object(),
            "Cua Driver {name} 回覆缺少結構化資料"
        );
        Ok(self)
    }
}

pub struct Session {
    child: Child,
    protocol: Protocol<ChildStdout, ChildStdin>,
}

struct Protocol<R, W> {
    input: W,
    output: BufReader<R>,
    sequence: u64,
    timeout: Duration,
    max_reply: usize,
}

impl Session {
    pub async fn connect() -> Result<Self> {
        let mut child = Command::new(driver_executable()?)
            .args(["mcp", "--legacy-mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("無法啟動 Cua Driver MCP")?;
        let mut protocol = Protocol::new(
            child.stdout.take().context("Cua MCP 缺少輸出串流")?,
            child.stdin.take().context("Cua MCP 缺少輸入串流")?,
        );
        protocol.initialize().await?;
        Ok(Self { child, protocol })
    }

    pub async fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: Option<&Cancel>,
    ) -> Result<ToolReply> {
        self.protocol.tool(name, arguments, cancel).await
    }

    pub async fn close(self) {
        let Self {
            mut child,
            protocol,
        } = self;
        drop(protocol);
        if timeout(Duration::from_secs(2), child.wait()).await.is_err() {
            // This is the stdio proxy we spawned, never the CuaDriver.app daemon.
            let _ = child.kill().await;
        }
    }
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Protocol<R, W> {
    fn new(output: R, input: W) -> Self {
        Self {
            input,
            output: BufReader::new(output),
            sequence: 0,
            timeout: REQUEST_TIMEOUT,
            max_reply: MAX_REPLY,
        }
    }

    async fn initialize(&mut self) -> Result<()> {
        let info = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL,
                    "capabilities": {},
                    "clientInfo": {"name": "rustomation", "version": env!("CARGO_PKG_VERSION")},
                }),
                None,
            )
            .await
            .context("無法連上 Cua Driver 背景服務")?;
        ensure!(
            info["protocolVersion"] == PROTOCOL && info["serverInfo"]["name"] == "cua-driver",
            "Cua Driver MCP 協定不相容，需要 {PROTOCOL}"
        );
        timeout(
            self.timeout,
            self.send(
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                None,
            ),
        )
        .await
        .context("Cua MCP 初始化逾時")??;
        let response = self.request("tools/list", json!({}), None).await?;
        let tools = response["tools"]
            .as_array()
            .context("Cua MCP 工具清單無效")?;
        for &(name, fields) in REQUIRED_TOOLS {
            ensure!(
                tools.iter().any(|tool| {
                    tool["name"] == name
                        && fields
                            .iter()
                            .all(|field| tool["inputSchema"]["properties"].get(field).is_some())
                }),
                "Cua Driver 版本不相容，缺少 {name} 或必要參數"
            );
        }
        Ok(())
    }

    async fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: Option<&Cancel>,
    ) -> Result<ToolReply> {
        let result = self
            .request(
                "tools/call",
                json!({"name": name, "arguments": arguments}),
                cancel,
            )
            .await?;
        serde_json::from_value(result).with_context(|| format!("Cua MCP {name} 回覆格式不相容"))
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        cancel: Option<&Cancel>,
    ) -> Result<Value> {
        self.sequence += 1;
        let id = self.sequence;
        timeout(self.timeout, async {
            self.send(
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
                cancel,
            )
            .await?;
            loop {
                let mut line = Vec::new();
                let len = (&mut self.output)
                    .take((self.max_reply + 1) as u64)
                    .read_until(b'\n', &mut line)
                    .await?;
                ensure!(len > 0, "Cua MCP 連線中斷");
                ensure!(len <= self.max_reply, "Cua MCP 回覆過大");
                ensure!(line.last() == Some(&b'\n'), "Cua MCP 回覆未完整結束");
                let mut reply: Value =
                    serde_json::from_slice(&line).context("Cua MCP 回覆不是 JSON")?;
                ensure!(reply["jsonrpc"] == "2.0", "Cua MCP 回覆版本無效");
                if reply.get("id").is_none() && reply["method"].is_string() {
                    continue;
                }
                ensure!(reply["id"] == id, "Cua MCP 回覆編號不符");
                if let Some(code) = reply.pointer("/error/code").and_then(Value::as_i64) {
                    bail!("Cua MCP 拒絕 {method}（{code}）");
                }
                return reply
                    .get_mut("result")
                    .map(Value::take)
                    .context("Cua MCP 缺少回覆結果");
            }
        })
        .await
        .with_context(|| format!("Cua MCP {method} 逾時"))?
    }

    async fn send(&mut self, message: Value, cancel: Option<&Cancel>) -> Result<()> {
        let mut line = serde_json::to_vec(&message)?;
        line.push(b'\n');
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        self.input
            .write_all(&line)
            .await
            .context("Cua MCP 連線中斷")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn cli_cursor_must_be_hidden_or_unavailable() {
        for (data, hidden) in [
            (json!({"structuredContent": {"enabled": false}}), true),
            (json!({"structuredContent": {"enabled": true}}), false),
            (
                json!({"isError": true, "structuredContent": {"refusal": {
                    "code": "facility_unavailable", "facility": "macos_cursor_overlay",
                    "reason": "not_enabled_by_host"
                }}}),
                true,
            ),
            (
                json!({"isError": true, "structuredContent": {"code": "permission_denied"}}),
                false,
            ),
        ] {
            let reply: ToolReply = serde_json::from_value(data).unwrap();
            assert_eq!(reply.check_cursor_hidden().is_ok(), hidden);
        }
    }

    fn run(f: impl std::future::Future<Output = Result<()>>) -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(f)
    }

    #[test]
    fn handshake_and_tool_call_use_framed_json_and_skip_notifications() -> Result<()> {
        run(async {
            let tools = REQUIRED_TOOLS
                .iter()
                .map(|(name, fields)| {
                    let properties: serde_json::Map<String, Value> = fields
                        .iter()
                        .map(|field| ((*field).into(), json!({})))
                        .collect();
                    json!({"name": name, "inputSchema": {"properties": properties}})
                })
                .collect::<Vec<_>>();
            let init = json!({"jsonrpc":"2.0", "id":1, "result":{
                "protocolVersion": PROTOCOL, "serverInfo": {"name": "cua-driver"}
            }});
            let notify = json!({"jsonrpc":"2.0", "method":"notifications/message"});
            let list = json!({"jsonrpc":"2.0", "id":2, "result":{"tools": &tools}});
            let reply = json!({"jsonrpc":"2.0", "id":3, "result":{
                "structuredContent": {"effect":"confirmed"}
            }});
            let mut protocol = Protocol::new(
                Cursor::new(format!("{init}\n{notify}\n{list}\n{reply}\n").into_bytes()),
                Vec::new(),
            );
            protocol.initialize().await?;
            let result = protocol
                .tool("click", json!({"delivery_mode":"background"}), None)
                .await?;
            assert_eq!(
                result.checked("click")?.structured_content["effect"],
                "confirmed"
            );
            let requests: Vec<Value> = std::io::BufRead::lines(Cursor::new(protocol.input))
                .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
                .collect();
            assert_eq!(requests.len(), 4);
            assert_eq!(requests[0]["method"], "initialize");
            assert!(requests[1].get("id").is_none());
            assert_eq!(requests[2]["method"], "tools/list");
            assert_eq!(requests[3]["id"], 3);
            assert_eq!(requests[3]["params"]["name"], "click");

            let mut protocol = Protocol::new(
                Cursor::new(
                    format!(
                        "{init}\n{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"tools\":[]}}}}\n"
                    )
                    .into_bytes(),
                ),
                Vec::new(),
            );
            assert!(
                protocol
                    .initialize()
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("check_permissions")
            );
            Ok(())
        })
    }

    #[test]
    fn bad_responses_fail_and_cancelled_actions_never_write() -> Result<()> {
        run(async {
            for (data, limit, expected) in [
                (
                    "{\"jsonrpc\":\"2.0\",\"id\":99,\"result\":{}}\n",
                    MAX_REPLY,
                    "編號不符",
                ),
                (
                    "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}",
                    MAX_REPLY,
                    "未完整結束",
                ),
                ("too large\n", 4, "回覆過大"),
                ("", MAX_REPLY, "連線中斷"),
            ] {
                let mut protocol = Protocol::new(Cursor::new(data.as_bytes()), Vec::new());
                protocol.max_reply = limit;
                let error = protocol
                    .request("tools/call", json!({}), None)
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains(expected), "{error:#}");
            }
            let mut protocol = Protocol::new(Cursor::new(&b""[..]), Vec::new());
            let cancel = Cancel::default();
            cancel.request();
            let error = protocol
                .request("tools/call", json!({}), Some(&cancel))
                .await
                .unwrap_err();
            assert!(error.to_string().contains("任務已停止"));
            assert!(protocol.input.is_empty());

            let (stream, _peer) = tokio::io::duplex(64);
            let mut protocol = Protocol::new(stream, Vec::new());
            protocol.timeout = Duration::from_millis(20);
            let error = protocol
                .request("tools/call", json!({}), None)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("逾時"));
            assert_eq!(
                protocol.input.iter().filter(|&&byte| byte == b'\n').count(),
                1
            );
            Ok(())
        })
    }
}
