//! One I2CP connection over a stream the caller gives.
//!
//! [`I2cp::recv`] is cancel-safe: bytes read stay in the connection's
//! buffer, so it can sit in a `tokio::select!` next to other work. What to
//! answer (a RequestVariableLeaseSet, a HostReply) is the caller's policy.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::Error;
use crate::msg::{FromRouter, MAX_BODY, PROTOCOL_BYTE, ToRouter, session_status};

/// How long [`I2cp::connect`] and [`I2cp::create_session`] wait for the router.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct I2cp<S> {
    stream: S,
    buf: Vec<u8>,
    router_version: String,
    router_date_ms: u64,
}

impl<S: AsyncRead + AsyncWrite + Unpin> I2cp<S> {
    /// Sends the protocol byte and GetDate, waits for SetDate.
    pub async fn connect(mut stream: S) -> Result<Self, Error> {
        stream.write_all(&[PROTOCOL_BYTE]).await?;
        stream.write_all(&ToRouter::GetDate.encode()?).await?;
        let mut c = I2cp {
            stream,
            buf: Vec::new(),
            router_version: String::new(),
            router_date_ms: 0,
        };
        match tokio::time::timeout(HANDSHAKE_TIMEOUT, c.recv())
            .await
            .map_err(|_| Error::Timeout)??
        {
            FromRouter::SetDate { date_ms, version } => {
                c.router_date_ms = date_ms;
                c.router_version = version;
                Ok(c)
            }
            _ => Err(Error::Protocol("first router message is not SetDate")),
        }
    }

    /// The router's version from SetDate.
    pub fn router_version(&self) -> &str {
        &self.router_version
    }

    /// The router's clock (ms since the epoch) at SetDate.
    pub fn router_date_ms(&self) -> u64 {
        self.router_date_ms
    }

    pub async fn send(&mut self, m: &ToRouter) -> Result<(), Error> {
        let f = m.encode()?;
        self.stream.write_all(&f).await?;
        Ok(())
    }

    /// The next router message. Cancel-safe.
    pub async fn recv(&mut self) -> Result<FromRouter, Error> {
        loop {
            if self.buf.len() >= 5 {
                let n = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]])
                    as usize;
                if n > MAX_BODY {
                    return Err(Error::Protocol("router frame over 65 535 bytes"));
                }
                if self.buf.len() >= 5 + n {
                    let t = self.buf[4];
                    let m = FromRouter::decode(t, &self.buf[5..5 + n]);
                    self.buf.drain(..5 + n);
                    return m;
                }
            }
            let mut chunk = [0u8; 8192];
            let r = self.stream.read(&mut chunk).await?;
            if r == 0 {
                return Err(Error::Closed);
            }
            self.buf.extend_from_slice(&chunk[..r]);
        }
    }

    /// Sends CreateSession and waits for its SessionStatus; returns the
    /// session id. Messages of other types that arrive first are returned in
    /// `early` (none are expected before the status).
    pub async fn create_session(
        &mut self,
        config: Vec<u8>,
        early: &mut Vec<FromRouter>,
    ) -> Result<u16, Error> {
        self.send(&ToRouter::CreateSession(config)).await?;
        let wait = async {
            loop {
                match self.recv().await? {
                    FromRouter::SessionStatus { session, status } => {
                        return if status == session_status::CREATED {
                            Ok(session)
                        } else {
                            Err(Error::Refused(format!("SessionStatus {status}")))
                        };
                    }
                    other => early.push(other),
                }
            }
        };
        tokio::time::timeout(HANDSHAKE_TIMEOUT, wait)
            .await
            .map_err(|_| Error::Timeout)?
    }

    /// The underlying stream (to close it).
    pub fn into_inner(self) -> S {
        self.stream
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::ty;

    #[tokio::test]
    async fn handshake_and_split_frames() {
        let (a, mut b) = tokio::io::duplex(1 << 16);
        let router = tokio::spawn(async move {
            let mut first = [0u8; 6];
            b.read_exact(&mut first).await.expect("read");
            assert_eq!(first, [0x2A, 0, 0, 0, 0, ty::GET_DATE]);
            let mut sd = vec![0, 0, 0, 15, ty::SET_DATE];
            sd.extend_from_slice(&1_800_000_000_000u64.to_be_bytes());
            sd.extend_from_slice(b"\x062.61.0");
            // SetDate and a SessionStatus, delivered in odd pieces
            let mut all = sd;
            all.extend_from_slice(&[0, 0, 0, 3, ty::SESSION_STATUS, 0, 5, 1]);
            for piece in all.chunks(3) {
                b.write_all(piece).await.expect("write");
                b.flush().await.expect("flush");
                tokio::task::yield_now().await;
            }
            b
        });
        let mut c = I2cp::connect(a).await.expect("connect");
        assert_eq!(c.router_version(), "2.61.0");
        assert_eq!(
            c.recv().await.expect("recv"),
            FromRouter::SessionStatus {
                session: 5,
                status: 1
            }
        );
        drop(router.await.expect("join"));
        assert!(matches!(c.recv().await, Err(Error::Closed)));
    }

    #[tokio::test]
    async fn oversized_router_frame_refused() {
        let (a, mut b) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            let mut first = [0u8; 6];
            b.read_exact(&mut first).await.expect("read");
            b.write_all(&[0, 1, 0, 0, ty::SET_DATE])
                .await
                .expect("write");
            tokio::time::sleep(Duration::from_secs(1)).await;
        });
        assert!(matches!(I2cp::connect(a).await, Err(Error::Protocol(_))));
    }
}
