use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::error::{ERR_CANCELLED, IpcError, RpcError, RpcErrorData};
use crate::frame::{MAX_MESSAGE, MAX_REPLY, read_frame, write_frame};

/// 与上游 `crates/message/src/session.rs` 对齐的会话在途请求上限。
pub const MAX_INFLIGHT: usize = 200;
/// 与上游 `concord_proto::DEFAULT_CREDIT` 对齐的默认初始流信用额度。
pub const DEFAULT_CREDIT: u32 = 4;
/// 与上游 `concord_proto::DEFAULT_BATCH_MS` 对齐的默认批处理窗口（毫秒）。
pub const DEFAULT_BATCH_MS: u32 = 16;
/// 与上游 `concord_proto::MAX_BATCH_BYTES` 对齐的单批事件最大字节数。
pub const MAX_BATCH_BYTES: u32 = 51_200;

const OUTBOX_CAPACITY: usize = 256;

/// 会话通道尺寸限制配置（测试可调小以验证超限逻辑）。
#[derive(Clone, Copy, Debug)]
pub struct ClientConfig {
    pub max_write_frame: u64,
    pub max_read_frame: u64,
    pub max_inflight: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            max_write_frame: MAX_MESSAGE,
            max_read_frame: MAX_REPLY,
            max_inflight: MAX_INFLIGHT,
        }
    }
}

enum RawStreamNotification {
    Batch {
        seq: u64,
        items: Vec<Value>,
        dropped: u64,
    },
    Resync {
        seq: u64,
    },
}

struct OpenedStream {
    sub_id: u64,
    snapshot: Option<Value>,
    rx: mpsc::Receiver<RawStreamNotification>,
}

enum PendingRequest {
    Unary(oneshot::Sender<Result<Value, IpcError>>),
    Stream {
        channel_capacity: usize,
        tx: oneshot::Sender<Result<OpenedStream, IpcError>>,
    },
}

struct ClientInner {
    next_id: AtomicU64,
    inflight: Arc<Semaphore>,
    pending: Mutex<HashMap<u64, PendingRequest>>,
    streams: Mutex<HashMap<u64, mpsc::Sender<RawStreamNotification>>>,
    outbox: mpsc::Sender<Vec<u8>>,
    closed: CancellationToken,
}

impl ClientInner {
    fn fail_all(&self) {
        self.closed.cancel();
        if let Ok(mut pending) = self.pending.lock() {
            for (_, entry) in pending.drain() {
                match entry {
                    PendingRequest::Unary(tx) => {
                        let _ = tx.send(Err(IpcError::Closed));
                    }
                    PendingRequest::Stream { tx, .. } => {
                        let _ = tx.send(Err(IpcError::Closed));
                    }
                }
            }
        }
        if let Ok(mut streams) = self.streams.lock() {
            streams.clear();
        }
    }

    fn remove_pending(&self, id: u64) -> Option<PendingRequest> {
        self.pending.lock().ok().and_then(|mut map| map.remove(&id))
    }

    fn remove_stream(&self, sub_id: u64) {
        if let Ok(mut map) = self.streams.lock() {
            map.remove(&sub_id);
        }
    }
}

/// 并发多路复用的 Concord 原生 JSON-RPC 2.0 客户端句柄（可廉价 `Clone`）。
#[derive(Clone)]
pub struct IpcClient {
    inner: Arc<ClientInner>,
}

impl std::fmt::Debug for IpcClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcClient")
            .field("closed", &self.inner.closed.is_cancelled())
            .finish()
    }
}

impl IpcClient {
    /// 基于任意异步双向流启动后台读写泵并构造客户端。
    pub fn new<S>(stream: S) -> Self
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Self::with_config(stream, ClientConfig::default())
    }

    /// 使用自定义帧限制和在途上限构造客户端。
    pub fn with_config<S>(stream: S, config: ClientConfig) -> Self
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (reader, writer) = tokio::io::split(stream);
        let (outbox, outbox_rx) = mpsc::channel(OUTBOX_CAPACITY);
        let inner = Arc::new(ClientInner {
            next_id: AtomicU64::new(1),
            inflight: Arc::new(Semaphore::new(config.max_inflight)),
            pending: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            outbox,
            closed: CancellationToken::new(),
        });

        let write_inner = Arc::clone(&inner);
        tokio::spawn(async move {
            write_loop(writer, outbox_rx, config.max_write_frame, write_inner).await;
        });

        let read_inner = Arc::clone(&inner);
        tokio::spawn(async move {
            read_loop(reader, config.max_read_frame, read_inner).await;
        });

        Self { inner }
    }

    /// Unix Domain Socket 便捷构造入口。
    #[cfg(unix)]
    pub fn from_unix_stream(stream: tokio::net::UnixStream) -> Self {
        Self::new(stream)
    }

    /// 返回当前会话是否已关闭。
    pub fn is_closed(&self) -> bool {
        self.inner.closed.is_cancelled()
    }

    /// 主动关闭底层读写泵并唤醒所有未决请求与订阅流。
    pub fn close(&self) {
        self.inner.fail_all();
    }

    /// 发送一次普通 JSON-RPC 2.0 一元请求。
    pub async fn call<P, R>(&self, method: &str, params: &P) -> Result<R, IpcError>
    where
        P: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        self.call_cancellable(method, params, None).await
    }

    /// 发送可取消的 JSON-RPC 2.0 一元请求；当 `cancel` 触发时会立即发送 `$/cancel`。
    pub async fn call_cancellable<P, R>(
        &self,
        method: &str,
        params: &P,
        cancel: Option<CancellationToken>,
    ) -> Result<R, IpcError>
    where
        P: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        if self.is_closed() {
            return Err(IpcError::Closed);
        }
        let _permit = self.acquire_inflight()?;
        let id = self.next_id();
        let frame = encode_request(id, method, params)?;

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self
                .inner
                .pending
                .lock()
                .map_err(|_| IpcError::Protocol("pending map lock poisoned".to_string()))?;
            if self.is_closed() {
                return Err(IpcError::Closed);
            }
            pending.insert(id, PendingRequest::Unary(tx));
        }

        if let Err(err) = self.send_raw(frame).await {
            let _ = self.inner.remove_pending(id);
            return Err(err);
        }

        let value = match cancel {
            Some(token) => {
                tokio::select! {
                    biased;
                    () = token.cancelled() => {
                        let _ = self.inner.remove_pending(id);
                        let _ = self.cancel_request(id).await;
                        return Err(IpcError::Rpc(RpcError {
                            code: ERR_CANCELLED,
                            message: "request cancelled by client".to_string(),
                            data: Some(RpcErrorData::Cancelled),
                        }));
                    }
                    res = rx => res.map_err(|_| IpcError::Closed)??,
                }
            }
            None => rx.await.map_err(|_| IpcError::Closed)??,
        };

        Ok(serde_json::from_value(value)?)
    }

    /// 打开一个 JSON-RPC 2.0 背压流订阅。
    ///
    /// `initial_credit` 为本次请求中发送的 `credit` 参数（`None` 时按上游默认值 `DEFAULT_CREDIT` 自动续充；
    /// 传入 `Some(0)` 时表示由调用方手动控制 `grant_credit`）。
    pub async fn subscribe<P, E, S>(
        &self,
        method: &str,
        params: &P,
        initial_credit: Option<u32>,
    ) -> Result<IpcStream<E, S>, IpcError>
    where
        P: Serialize + ?Sized,
        E: DeserializeOwned,
        S: DeserializeOwned,
    {
        if self.is_closed() {
            return Err(IpcError::Closed);
        }
        let permit = self.acquire_inflight()?;
        let id = self.next_id();
        let frame = encode_request(id, method, params)?;

        let credit_window = initial_credit.unwrap_or(DEFAULT_CREDIT);
        let channel_capacity = usize::try_from(credit_window)
            .unwrap_or(16)
            .saturating_mul(2)
            .max(32);

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self
                .inner
                .pending
                .lock()
                .map_err(|_| IpcError::Protocol("pending map lock poisoned".to_string()))?;
            if self.is_closed() {
                return Err(IpcError::Closed);
            }
            pending.insert(
                id,
                PendingRequest::Stream {
                    channel_capacity,
                    tx,
                },
            );
        }

        if let Err(err) = self.send_raw(frame).await {
            let _ = self.inner.remove_pending(id);
            return Err(err);
        }

        let opened = rx.await.map_err(|_| IpcError::Closed)??;
        let snapshot = match opened.snapshot {
            Some(raw) => Some(serde_json::from_value::<S>(raw)?),
            None => None,
        };

        let low_watermark = if credit_window == 0 {
            0
        } else {
            (credit_window / 2).max(1)
        };

        Ok(IpcStream {
            request_id: id,
            sub_id: opened.sub_id,
            snapshot,
            rx: opened.rx,
            client: self.clone(),
            credit_window,
            remaining_credit: credit_window,
            low_watermark,
            ended: false,
            _inflight_permit: Some(permit),
            _event_marker: PhantomData,
        })
    }

    /// 向内核发送 `$/cancel` 通知以取消在途请求或关闭流订阅。
    pub async fn cancel_request(&self, request_id: u64) -> Result<(), IpcError> {
        let frame = encode_notification("$/cancel", &serde_json::json!({ "id": request_id }))?;
        self.send_raw(frame).await
    }

    /// 向内核发送 `$/credit` 通知授予流消费额度；`n == 0` 表示立即冲刷当前批处理窗口。
    pub async fn send_credit(&self, sub_id: u64, n: u64) -> Result<(), IpcError> {
        let frame = encode_notification("$/credit", &serde_json::json!({ "sub": sub_id, "n": n }))?;
        self.send_raw(frame).await
    }

    fn try_cancel_in_drop(&self, request_id: u64) {
        if self.is_closed() {
            return;
        }
        if let Ok(frame) = encode_notification("$/cancel", &serde_json::json!({ "id": request_id }))
        {
            let _ = self.inner.outbox.try_send(frame);
        }
    }

    fn next_id(&self) -> u64 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn acquire_inflight(&self) -> Result<OwnedSemaphorePermit, IpcError> {
        Arc::clone(&self.inner.inflight)
            .try_acquire_owned()
            .map_err(|_| IpcError::InflightLimitReached)
    }

    async fn send_raw(&self, frame: Vec<u8>) -> Result<(), IpcError> {
        if self.is_closed() {
            return Err(IpcError::Closed);
        }
        self.inner
            .outbox
            .send(frame)
            .await
            .map_err(|_| IpcError::Closed)
    }
}

/// 背压流返回的单个事件项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IpcStreamItem<E> {
    /// 一批有序事件（`dropped > 0` 表示 `DropOldest` 策略下被丢弃的旧事件数）。
    Batch {
        seq: u64,
        events: Vec<E>,
        dropped: u64,
    },
    /// `Resync` 策略流发生溢出，内核已终止该流，调用方需重新订阅拉取完整快照。
    Resync { seq: u64 },
}

/// 强类型 JSON-RPC 2.0 背压流句柄。
///
/// 消费端每取走一批事件后会自动在低水位通过 `$/credit` 续充额度；
/// 调用 [`IpcStream::cancel`] 或被 `Drop` 时自动向内核发送 `$/cancel`。
pub struct IpcStream<E, S = E> {
    request_id: u64,
    sub_id: u64,
    snapshot: Option<S>,
    rx: mpsc::Receiver<RawStreamNotification>,
    client: IpcClient,
    credit_window: u32,
    remaining_credit: u32,
    low_watermark: u32,
    ended: bool,
    // 流存活期间在服务端同样占用一个在途请求槽位，持有 permit 保证本地计数与服务端一致。
    _inflight_permit: Option<OwnedSemaphorePermit>,
    _event_marker: PhantomData<fn() -> E>,
}

impl<E, S> IpcStream<E, S> {
    /// 打开流时使用的 JSON-RPC 请求 ID（取消时作为 `$/cancel` 的 `id`）。
    pub fn request_id(&self) -> u64 {
        self.request_id
    }

    /// 内核分配的订阅 ID（补充额度时作为 `$/credit` 的 `sub`）。
    pub fn sub_id(&self) -> u64 {
        self.sub_id
    }

    /// 查看流打开响应携带的初始快照（若有）。
    pub fn snapshot(&self) -> Option<&S> {
        self.snapshot.as_ref()
    }

    /// 取出流打开响应携带的初始快照。
    pub fn take_snapshot(&mut self) -> Option<S> {
        self.snapshot.take()
    }

    /// 手动授予额外 `n` 批额度（用于 `initial_credit == Some(0)` 或精细控流场景）。
    pub async fn grant_credit(&mut self, n: u32) -> Result<(), IpcError> {
        if self.ended {
            return Err(IpcError::Closed);
        }
        self.client.send_credit(self.sub_id, u64::from(n)).await?;
        self.remaining_credit = self.remaining_credit.saturating_add(n);
        Ok(())
    }

    /// 发送 `$/credit { sub, n: 0 }`，催促内核立即冲刷当前 `maxBatchMs` 批处理窗口。
    pub async fn flush_batch(&self) -> Result<(), IpcError> {
        if self.ended {
            return Err(IpcError::Closed);
        }
        self.client.send_credit(self.sub_id, 0).await
    }

    /// 显式取消流订阅并通知内核。
    pub async fn cancel(mut self) -> Result<(), IpcError> {
        if self.ended {
            return Ok(());
        }
        self.ended = true;
        self.client.inner.remove_stream(self.sub_id);
        self._inflight_permit.take();
        self.client.cancel_request(self.request_id).await
    }
}

impl<E: DeserializeOwned, S> IpcStream<E, S> {
    /// 读取下一批流事件；若流正常结束或会话关闭则返回 `Ok(None)`。
    pub async fn next(&mut self) -> Result<Option<IpcStreamItem<E>>, IpcError> {
        if self.ended {
            return Ok(None);
        }
        let Some(raw) = self.rx.recv().await else {
            self.ended = true;
            self._inflight_permit.take();
            return Ok(None);
        };

        match raw {
            RawStreamNotification::Resync { seq } => {
                self.ended = true;
                self.client.inner.remove_stream(self.sub_id);
                self._inflight_permit.take();
                Ok(Some(IpcStreamItem::Resync { seq }))
            }
            RawStreamNotification::Batch {
                seq,
                items,
                dropped,
            } => {
                let mut events = Vec::with_capacity(items.len());
                for item in items {
                    events.push(serde_json::from_value::<E>(item)?);
                }

                if self.credit_window > 0 {
                    self.remaining_credit = self.remaining_credit.saturating_sub(1);
                    if self.remaining_credit <= self.low_watermark {
                        let refill = self.credit_window.saturating_sub(self.remaining_credit);
                        if refill > 0 {
                            if let Err(err) = self
                                .client
                                .send_credit(self.sub_id, u64::from(refill))
                                .await
                            {
                                debug!(sub = self.sub_id, "failed to refill stream credit: {err}");
                            } else {
                                self.remaining_credit = self.credit_window;
                            }
                        }
                    }
                }

                Ok(Some(IpcStreamItem::Batch {
                    seq,
                    events,
                    dropped,
                }))
            }
        }
    }
}

impl<E, S> Drop for IpcStream<E, S> {
    fn drop(&mut self) {
        if !self.ended {
            self.ended = true;
            self.client.inner.remove_stream(self.sub_id);
            self.client.try_cancel_in_drop(self.request_id);
        }
    }
}

fn encode_request<P: Serialize + ?Sized>(
    id: u64,
    method: &str,
    params: &P,
) -> Result<Vec<u8>, IpcError> {
    #[derive(Serialize)]
    struct RequestEnvelope<'a, P: Serialize + ?Sized> {
        jsonrpc: &'static str,
        id: u64,
        method: &'a str,
        params: &'a P,
    }
    Ok(serde_json::to_vec(&RequestEnvelope {
        jsonrpc: "2.0",
        id,
        method,
        params,
    })?)
}

fn encode_notification<P: Serialize + ?Sized>(
    method: &str,
    params: &P,
) -> Result<Vec<u8>, IpcError> {
    #[derive(Serialize)]
    struct NotificationEnvelope<'a, P: Serialize + ?Sized> {
        jsonrpc: &'static str,
        method: &'a str,
        params: &'a P,
    }
    Ok(serde_json::to_vec(&NotificationEnvelope {
        jsonrpc: "2.0",
        method,
        params,
    })?)
}

async fn write_loop<W>(
    mut writer: W,
    mut outbox: mpsc::Receiver<Vec<u8>>,
    max_write_frame: u64,
    inner: Arc<ClientInner>,
) where
    W: AsyncWrite + Unpin,
{
    loop {
        let frame = tokio::select! {
            biased;
            () = inner.closed.cancelled() => break,
            msg = outbox.recv() => match msg {
                Some(frame) => frame,
                None => break,
            },
        };
        if let Err(err) = write_frame(&mut writer, &frame, max_write_frame).await {
            warn!("concord IPC write loop stopped: {err}");
            break;
        }
    }
    inner.fail_all();
}

async fn read_loop<R>(mut reader: R, max_read_frame: u64, inner: Arc<ClientInner>)
where
    R: AsyncRead + Unpin,
{
    loop {
        let frame = tokio::select! {
            biased;
            () = inner.closed.cancelled() => break,
            res = read_frame(&mut reader, max_read_frame) => match res {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    debug!("concord IPC peer closed connection");
                    break;
                }
                Err(err) => {
                    warn!("concord IPC read loop error: {err}");
                    break;
                }
            },
        };
        dispatch_incoming(&frame, &inner).await;
    }
    inner.fail_all();
}

async fn dispatch_incoming(bytes: &[u8], inner: &Arc<ClientInner>) {
    let mut obj: Value = match serde_json::from_slice(bytes) {
        Ok(val) => val,
        Err(err) => {
            warn!("ignoring malformed JSON-RPC frame from concord: {err}");
            return;
        }
    };

    let Some(map) = obj.as_object_mut() else {
        warn!("ignoring non-object JSON-RPC frame from concord");
        return;
    };

    // 含非 null `id` 的响应帧
    if let Some(id_val) = map.get("id")
        && !id_val.is_null()
    {
        let Some(id) = id_val.as_u64() else {
            warn!("received JSON-RPC response with non-u64 id: {id_val}");
            return;
        };
        let Some(pending) = inner.remove_pending(id) else {
            debug!(id, "dropping response for unknown or cancelled request");
            return;
        };

        if let Some(err_val) = map.remove("error") {
            let err = match serde_json::from_value::<RpcError>(err_val) {
                Ok(rpc) => IpcError::Rpc(rpc),
                Err(parse_err) => {
                    IpcError::Protocol(format!("invalid error object in reply: {parse_err}"))
                }
            };
            match pending {
                PendingRequest::Unary(tx) => {
                    let _ = tx.send(Err(err));
                }
                PendingRequest::Stream { tx, .. } => {
                    let _ = tx.send(Err(err));
                }
            }
            return;
        }

        let result = map.remove("result").unwrap_or(Value::Null);
        match pending {
            PendingRequest::Unary(tx) => {
                let _ = tx.send(Ok(result));
            }
            PendingRequest::Stream {
                channel_capacity,
                tx,
            } => {
                // 在 read_loop 读取下一帧前即完成 streams 注册，彻底消除首帧 $/event 竞态。
                let Some(mut res_obj) = result.as_object().cloned() else {
                    let _ = tx.send(Err(IpcError::Protocol(
                        "stream open result must be a JSON object".to_string(),
                    )));
                    return;
                };
                let Some(sub_id) = res_obj.get("sub").and_then(Value::as_u64) else {
                    let _ = tx.send(Err(IpcError::Protocol(
                        "stream open result missing numeric `sub`".to_string(),
                    )));
                    return;
                };
                let snapshot = res_obj.remove("snapshot");
                let (stream_tx, stream_rx) = mpsc::channel(channel_capacity);
                if let Ok(mut streams) = inner.streams.lock() {
                    streams.insert(sub_id, stream_tx);
                }
                if tx
                    .send(Ok(OpenedStream {
                        sub_id,
                        snapshot,
                        rx: stream_rx,
                    }))
                    .is_err()
                {
                    inner.remove_stream(sub_id);
                }
            }
        }
        return;
    }

    // 服务端主动推送通知帧（当前上游仅发 `$/event`）
    if map.get("method").and_then(Value::as_str) == Some("$/event") {
        let Some(params) = map.remove("params") else {
            return;
        };
        let Some(mut params_obj) = params.as_object().cloned() else {
            return;
        };
        let Some(sub_id) = params_obj.get("sub").and_then(Value::as_u64) else {
            return;
        };
        let seq = params_obj.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let resync = params_obj
            .get("resync")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let tx = if resync {
            inner
                .streams
                .lock()
                .ok()
                .and_then(|mut map| map.remove(&sub_id))
        } else {
            inner
                .streams
                .lock()
                .ok()
                .and_then(|map| map.get(&sub_id).cloned())
        };

        let Some(tx) = tx else {
            debug!(sub = sub_id, "dropping $/event for closed subscription");
            return;
        };

        let notification = if resync {
            RawStreamNotification::Resync { seq }
        } else {
            let items = match params_obj.remove("data") {
                Some(Value::Array(arr)) => arr,
                _ => Vec::new(),
            };
            let dropped = params_obj
                .get("dropped")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            RawStreamNotification::Batch {
                seq,
                items,
                dropped,
            }
        };

        if tx.send(notification).await.is_err() {
            inner.remove_stream(sub_id);
        }
    }
}
