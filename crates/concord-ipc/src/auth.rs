use std::fmt;
use std::future::Future;
use std::time::Duration;

use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::IpcError;

/// 上游 `concord-ipc` 握手超时时间（`crates/ipc/src/auth.rs`）。
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// 会话令牌长度：32 字节小写十六进制 ASCII 字符串（对应 128-bit 随机数）。
pub const TOKEN_LEN: usize = 32;

const NONCE_LEN: usize = 16;
const PROOF_LEN: usize = 32;
const LABEL: &[u8] = b"concord-ipc/1";
const INITIATOR_ROLE: u8 = 1;
const RESPONDER_ROLE: u8 = 2;

type HmacSha256 = Hmac<Sha256>;
type Proof = [u8; PROOF_LEN];

/// 会话共享密钥：32 位小写十六进制 ASCII 字符串。
///
/// 禁止实现 `Display` 且 `Debug` 隐藏明文，防止意外打入日志。
#[derive(Clone)]
pub struct SessionToken(Box<[u8]>);

impl SessionToken {
    /// 校验并构造会话令牌。
    pub fn parse(text: &str) -> Result<Self, IpcError> {
        validate_session_token(text)?;
        // 上游直接使用 32 字节 ASCII 文本本身作为 HMAC 密钥，而非 hex 解码后的 16 字节。
        Ok(Self(text.as_bytes().into()))
    }

    fn new_mac(&self) -> Result<HmacSha256, IpcError> {
        HmacSha256::new_from_slice(&self.0)
            .map_err(|_| IpcError::HandshakeFailed("invalid HMAC key".to_string()))
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(..)")
    }
}

/// 生成 32 字节小写十六进制随机 ASCII 会话令牌（`[0-9a-f]{32}`）。
pub fn generate_session_token() -> String {
    let mut raw = [0u8; TOKEN_LEN / 2];
    rand::rng().fill_bytes(&mut raw);
    hex::encode(raw)
}

/// 校验字符串是否为合法的 32 位小写十六进制会话令牌。
pub fn validate_session_token(token: &str) -> Result<(), IpcError> {
    let valid = token.len() == TOKEN_LEN
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !valid {
        return Err(IpcError::InvalidToken);
    }
    Ok(())
}

fn keyed_mac(
    token: &SessionToken,
    role: u8,
    initiator_nonce: &[u8],
    responder_nonce: &[u8],
) -> Result<HmacSha256, IpcError> {
    let mut mac = token.new_mac()?;
    mac.update(LABEL);
    mac.update(&[role]);
    mac.update(initiator_nonce);
    mac.update(responder_nonce);
    Ok(mac)
}

fn compute_proof(
    token: &SessionToken,
    role: u8,
    initiator_nonce: &[u8],
    responder_nonce: &[u8],
) -> Result<Proof, IpcError> {
    let bytes = keyed_mac(token, role, initiator_nonce, responder_nonce)?
        .finalize()
        .into_bytes();
    let mut out = [0u8; PROOF_LEN];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn verify_proof(
    token: &SessionToken,
    role: u8,
    initiator_nonce: &[u8],
    responder_nonce: &[u8],
    claimed: &[u8],
) -> Result<(), IpcError> {
    keyed_mac(token, role, initiator_nonce, responder_nonce)?
        .verify_slice(claimed)
        .map_err(|_| IpcError::HandshakeFailed("peer HMAC proof verification failed".to_string()))
}

fn random_nonce() -> [u8; NONCE_LEN] {
    let mut buf = [0u8; NONCE_LEN];
    rand::rng().fill_bytes(&mut buf);
    buf
}

async fn send_handshake_frame<S>(stream: &mut S, body: &[u8]) -> Result<(), IpcError>
where
    S: AsyncWrite + Unpin,
{
    let len = u32::try_from(body.len())
        .map_err(|_| IpcError::HandshakeFailed("handshake frame length overflow".to_string()))?;
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(body);
    stream.write_all(&frame).await?;
    stream.flush().await?;
    Ok(())
}

async fn recv_handshake_frame<S>(stream: &mut S, expected_len: usize) -> Result<Vec<u8>, IpcError>
where
    S: AsyncRead + Unpin,
{
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await.map_err(|err| {
        if err.kind() == std::io::ErrorKind::UnexpectedEof {
            IpcError::HandshakeFailed("peer closed connection during handshake".to_string())
        } else {
            IpcError::Io(err)
        }
    })?;
    let len = u32::from_le_bytes(header) as usize;
    if len != expected_len {
        return Err(IpcError::HandshakeFailed(format!(
            "unexpected handshake frame length {len}, expected {expected_len}"
        )));
    }
    let mut body = vec![0u8; expected_len];
    stream.read_exact(&mut body).await.map_err(|err| {
        if err.kind() == std::io::ErrorKind::UnexpectedEof {
            IpcError::HandshakeFailed("truncated handshake frame".to_string())
        } else {
            IpcError::Io(err)
        }
    })?;
    Ok(body)
}

async fn within_timeout<T>(
    timeout: Duration,
    work: impl Future<Output = Result<T, IpcError>>,
) -> Result<T, IpcError> {
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| IpcError::HandshakeTimeout)?
}

/// Host 端（Responder，role = 2）执行 `concord-ipc/1` 双向 HMAC-SHA256 握手。
///
/// 交互顺序：
/// 1. 读取 Core 发来的 16 字节 `init_nonce`；
/// 2. 回复 `resp_nonce[16] || proof(2, init_nonce, resp_nonce)[32]`；
/// 3. 读取 Core 发来的 `proof(1, init_nonce, resp_nonce)[32]` 并常量时间校验。
pub async fn handshake_responder<S>(stream: &mut S, token: &str) -> Result<(), IpcError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    handshake_responder_with_timeout(stream, token, HANDSHAKE_TIMEOUT).await
}

/// 可指定超时时间的 Responder 握手（主要用于测试超时场景）。
pub async fn handshake_responder_with_timeout<S>(
    stream: &mut S,
    token: &str,
    timeout: Duration,
) -> Result<(), IpcError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let parsed = SessionToken::parse(token)?;
    within_timeout(timeout, async {
        let init_nonce = recv_handshake_frame(stream, NONCE_LEN).await?;
        let resp_nonce = random_nonce();
        let resp_proof = compute_proof(&parsed, RESPONDER_ROLE, &init_nonce, &resp_nonce)?;

        let mut reply = Vec::with_capacity(NONCE_LEN + PROOF_LEN);
        reply.extend_from_slice(&resp_nonce);
        reply.extend_from_slice(&resp_proof);
        send_handshake_frame(stream, &reply).await?;

        let init_proof = recv_handshake_frame(stream, PROOF_LEN).await?;
        verify_proof(
            &parsed,
            INITIATOR_ROLE,
            &init_nonce,
            &resp_nonce,
            &init_proof,
        )
    })
    .await
}

/// Core 端（Initiator，role = 1）执行 `concord-ipc/1` 双向 HMAC-SHA256 握手（用于全链路集成测试）。
pub async fn handshake_initiator<S>(stream: &mut S, token: &str) -> Result<(), IpcError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    handshake_initiator_with_timeout(stream, token, HANDSHAKE_TIMEOUT).await
}

/// 可指定超时时间的 Initiator 握手。
pub async fn handshake_initiator_with_timeout<S>(
    stream: &mut S,
    token: &str,
    timeout: Duration,
) -> Result<(), IpcError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let parsed = SessionToken::parse(token)?;
    within_timeout(timeout, async {
        let init_nonce = random_nonce();
        send_handshake_frame(stream, &init_nonce).await?;

        let reply = recv_handshake_frame(stream, NONCE_LEN + PROOF_LEN).await?;
        let (resp_nonce, resp_proof) = reply.split_at(NONCE_LEN);
        verify_proof(&parsed, RESPONDER_ROLE, &init_nonce, resp_nonce, resp_proof)?;

        let init_proof = compute_proof(&parsed, INITIATOR_ROLE, &init_nonce, resp_nonce)?;
        send_handshake_frame(stream, &init_proof).await
    })
    .await
}
