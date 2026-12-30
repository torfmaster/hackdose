//! Logs the raw bytes exchanged on a serial port. Frames are logged with the
//! target `hackdose_server::serial`.

use std::{
    io,
    pin::Pin,
    task::{ready, Context, Poll},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tracing::{debug, trace};

/// Level at which raw frames are logged. Use `Trace` for devices which are
/// polled frequently.
#[derive(Debug, Clone, Copy)]
pub(crate) enum FrameLog {
    Debug,
    Trace,
}

#[derive(Debug)]
pub(crate) struct LoggingSerial<T> {
    inner: T,
    port: String,
    frame_log: FrameLog,
}

impl<T> LoggingSerial<T> {
    pub(crate) fn new(inner: T, port: String, frame_log: FrameLog) -> Self {
        Self {
            inner,
            port,
            frame_log,
        }
    }

    fn log(&self, direction: &str, bytes: &[u8]) {
        match self.frame_log {
            FrameLog::Debug => debug!("{} {} {:02X?}", self.port, direction, bytes),
            FrameLog::Trace => trace!("{} {} {:02X?}", self.port, direction, bytes),
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for LoggingSerial<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let already_filled = buf.filled().len();
        let result = ready!(Pin::new(&mut self.inner).poll_read(cx, buf));
        if result.is_ok() {
            self.log("RX", &buf.filled()[already_filled..]);
        }
        Poll::Ready(result)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for LoggingSerial<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = ready!(Pin::new(&mut self.inner).poll_write(cx, buf));
        if let Ok(written) = &result {
            self.log("TX", &buf[..*written]);
        }
        Poll::Ready(result)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn passes_bytes_through_unchanged() {
        let (near, mut far) = duplex(64);
        let mut serial = LoggingSerial::new(near, "test".to_string(), FrameLog::Debug);

        serial.write_all(&[1, 2, 3]).await.unwrap();
        let mut received = [0; 3];
        far.read_exact(&mut received).await.unwrap();
        assert_eq!(received, [1, 2, 3]);

        far.write_all(&[4, 5]).await.unwrap();
        let mut received = [0; 2];
        serial.read_exact(&mut received).await.unwrap();
        assert_eq!(received, [4, 5]);
    }
}
