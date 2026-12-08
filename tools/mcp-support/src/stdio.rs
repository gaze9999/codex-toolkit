//! Bounded newline framing around the SDK's typed stdio transport.
use rmcp::model::{ClientJsonRpcMessage, ClientNotification, RequestId, ServerJsonRpcMessage};
use rmcp::service::ServerInitializeError;
use rmcp::transport::Transport;
use rmcp::{RoleServer, ServerHandler, ServiceExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Whether closing input abandons pending calls or allows their replies to drain.
#[derive(Clone, Copy)]
pub enum EndOfInput {
    Disconnect,
    Drain,
}

struct Output<W> {
    writer: AsyncMutex<W>,
    disconnected: CancellationToken,
    broken: CancellationToken,
}

impl<W: AsyncWrite + Unpin> Output<W> {
    async fn send(&self, mut bytes: Vec<u8>) -> io::Result<()> {
        bytes.push(b'\n');
        let mut writer = self.writer.lock().await;
        let result = async {
            writer.write_all(&bytes).await?;
            writer.flush().await
        }
        .await;
        if result.is_err() {
            self.disconnected.cancel();
            self.broken.cancel();
        }
        result
    }

    async fn reject(&self, id: &Value, code: i32, message: &str) -> io::Result<()> {
        let response = json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
        self.send(encode(&response)?).await
    }
}

#[derive(Default)]
struct Pending {
    requests: Mutex<HashSet<RequestId>>,
    complete: Notify,
}

impl Pending {
    fn requests(&self) -> std::sync::MutexGuard<'_, HashSet<RequestId>> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn answered(&self, id: &RequestId) {
        if self.requests().remove(id) {
            self.complete.notify_one();
        }
    }

    async fn drain(&self) {
        while !self.requests().is_empty() {
            self.complete.notified().await;
        }
    }
}

pub struct Stdio<W> {
    input: JoinHandle<io::Result<()>>,
    messages: mpsc::Receiver<ClientJsonRpcMessage>,
    output: Arc<Output<W>>,
    pending: Arc<Pending>,
    eof: EndOfInput,
}

impl<W: AsyncWrite + Unpin + Send + 'static> Stdio<W> {
    pub fn new<R>(
        reader: R,
        writer: W,
        limit: u64,
        too_large: &'static str,
        eof: EndOfInput,
    ) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
    {
        let (send, messages) = mpsc::channel(1);
        let output = Arc::new(Output {
            writer: AsyncMutex::new(writer),
            disconnected: CancellationToken::new(),
            broken: CancellationToken::new(),
        });
        let input = tokio::spawn(read(reader, send, output.clone(), limit, too_large));
        Self {
            input,
            messages,
            output,
            pending: Arc::default(),
            eof,
        }
    }

    /// Signals input EOF or write failure immediately to work owned by the session.
    pub fn disconnected(&self) -> CancellationToken {
        self.output.disconnected.clone()
    }

    pub async fn serve<H: ServerHandler>(self, handler: H) -> Result<(), String> {
        let broken = self.output.broken.clone();
        match handler.serve_with_ct(self, broken.clone()).await {
            Ok(service) => service
                .waiting()
                .await
                .map(drop)
                .map_err(|error| error.to_string()),
            Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
            Err(ServerInitializeError::Cancelled) if broken.is_cancelled() => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl<W> Drop for Stdio<W> {
    fn drop(&mut self) {
        self.input.abort();
        self.output.disconnected.cancel();
    }
}

impl<W: AsyncWrite + Unpin + Send + 'static> Transport<RoleServer> for Stdio<W> {
    type Error = io::Error;

    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        let output = self.output.clone();
        let pending = self.pending.clone();
        async move {
            let result = output.send(encode(&item)?).await;
            let id = match &item {
                ServerJsonRpcMessage::Response(response) => Some(&response.id),
                ServerJsonRpcMessage::Error(error) => error.id.as_ref(),
                _ => None,
            };
            if let Some(id) = id {
                pending.answered(id);
            }
            result
        }
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        let message = self.messages.recv().await;
        if matches!(self.eof, EndOfInput::Drain) {
            match &message {
                Some(ClientJsonRpcMessage::Request(request)) => {
                    self.pending.requests().insert(request.id.clone());
                }
                Some(ClientJsonRpcMessage::Notification(notification)) => {
                    if let ClientNotification::CancelledNotification(cancel) =
                        &notification.notification
                    {
                        if let Some(id) = &cancel.params.request_id {
                            self.pending.answered(id);
                        }
                    }
                }
                None => self.pending.drain().await,
                _ => {}
            }
        }
        message
    }

    async fn close(&mut self) -> io::Result<()> {
        if self.input.is_finished() {
            return (&mut self.input).await.map_err(io::Error::other)?;
        }
        self.input.abort();
        Ok(())
    }
}

fn encode(value: &impl Serialize) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(io::Error::other)
}

/// Drops the rest of an oversized line without buffering it.
async fn skip_line(input: &mut (impl tokio::io::AsyncBufRead + Unpin)) -> io::Result<()> {
    loop {
        let buffer = input.fill_buf().await?;
        let end = buffer.iter().position(|byte| *byte == b'\n');
        if buffer.is_empty() {
            return Ok(());
        }
        let used = end.map_or(buffer.len(), |position| position + 1);
        input.consume(used);
        if end.is_some() {
            return Ok(());
        }
    }
}

async fn read<R, W>(
    reader: R,
    send: mpsc::Sender<ClientJsonRpcMessage>,
    output: Arc<Output<W>>,
    limit: u64,
    too_large: &'static str,
) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let result = read_lines(reader, &send, &output, limit, too_large).await;
    output.disconnected.cancel();
    result
}

async fn read_lines<R, W>(
    reader: R,
    send: &mpsc::Sender<ClientJsonRpcMessage>,
    output: &Output<W>,
    limit: u64,
    too_large: &'static str,
) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut input = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = (&mut input)
            .take(limit + 1)
            .read_until(b'\n', &mut line)
            .await?;
        if size == 0 {
            return Ok(());
        }
        if size as u64 > limit {
            if !line.ends_with(b"\n") {
                skip_line(&mut input).await?;
            }
            output.reject(&Value::Null, -32600, too_large).await?;
            continue;
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        match serde_json::from_slice::<ClientJsonRpcMessage>(&line) {
            Ok(message) => {
                if send.send(message).await.is_err() {
                    return Ok(());
                }
            }
            Err(_) => match serde_json::from_slice::<Value>(&line) {
                Ok(value) => {
                    let id = &value["id"];
                    let id = if id.is_string() || id.is_i64() {
                        id
                    } else {
                        &Value::Null
                    };
                    output.reject(id, -32600, "Invalid request").await?;
                }
                Err(_) => output.reject(&Value::Null, -32700, "Parse error").await?,
            },
        }
    }
}

/// Runs a stdio session and allows its owner to finish blocking work on exit.
pub fn run<T>(session: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let result = runtime.block_on(session);
    // A terminal read can stay blocked while the client keeps standard input open.
    runtime.shutdown_background();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn frame_errors_preserve_ids_and_the_next_request() {
        let mut inputs =
            String::from("{broken\n{\"jsonrpc\":\"1.0\",\"id\":\"old\",\"method\":\"ping\"}\n");
        let ping = "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}";
        let limit = 64usize;
        let padded = format!("{ping:<width$}", width = limit);
        inputs.push_str(&padded);
        inputs.push('\n');
        inputs.push_str(&format!("{ping:<width$}", width = limit - 1));
        inputs.push('\n');
        let (server, client) = tokio::io::duplex(1024);
        let mut output = BufReader::new(client).lines();
        let mut stdio = Stdio::new(
            io::Cursor::new(inputs.into_bytes()),
            server,
            limit as u64,
            "Message too large",
            EndOfInput::Disconnect,
        );
        let Some(ClientJsonRpcMessage::Request(ping)) = stdio.receive().await else {
            panic!("The valid frame after the errors must reach the SDK");
        };
        assert_eq!(ping.id, RequestId::Number(2));
        for (id, code, message) in [
            (Value::Null, -32700, "Parse error"),
            (json!("old"), -32600, "Invalid request"),
            (Value::Null, -32600, "Message too large"),
        ] {
            let frame: Value =
                serde_json::from_str(&output.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(frame["id"], id);
            assert_eq!(frame["error"]["code"], code);
            assert_eq!(frame["error"]["message"], message);
        }
        assert!(stdio.receive().await.is_none());
        assert!(stdio.disconnected().is_cancelled());
    }
}
