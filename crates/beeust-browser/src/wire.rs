//! Framing: native-messaging frames (browser side) and newline-delimited
//! lines (socket side).

use std::io;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Browsers cap a message to the extension at 1 MiB.
pub const MAX_TO_BROWSER: usize = 1 << 20;
/// Browsers allow far more from the extension; we stop at 256 MiB.
pub const MAX_FROM_BROWSER: usize = 256 << 20;
/// Longest request line accepted from a client (it must fit the browser's
/// 1 MiB limit anyway).
pub const MAX_LINE: usize = 1 << 20;
/// Longest response line a client accepts; screenshots are the big ones.
pub const MAX_RESPONSE_LINE: usize = 64 << 20;

/// Read one native-messaging frame (4-byte native-endian length, then JSON).
/// `Ok(None)` means the browser closed the pipe.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_ne_bytes(len) as usize;
    if n > MAX_FROM_BROWSER {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("frame of {n} bytes exceeds the limit")));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, data: &[u8]) -> io::Result<()> {
    if data.len() > MAX_TO_BROWSER {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message exceeds the browser's 1 MiB limit"));
    }
    w.write_all(&(data.len() as u32).to_ne_bytes()).await?;
    w.write_all(data).await?;
    w.flush().await
}

/// Read one `\n`-terminated line without ever buffering more than `max` bytes.
/// `Ok(None)` is a clean end of stream.
pub async fn read_line_limited<R: AsyncBufRead + Unpin>(r: &mut R, max: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let chunk = r.fill_buf().await?;
        if chunk.is_empty() {
            return if buf.is_empty() { Ok(None) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
        }
        match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => {
                buf.extend_from_slice(&chunk[..i]);
                r.consume(i + 1);
                break;
            }
            None => {
                let n = chunk.len();
                buf.extend_from_slice(chunk);
                r.consume(n);
            }
        }
        if buf.len() > max {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
        }
    }
    if buf.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    String::from_utf8(buf).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    #[tokio::test]
    async fn frames_roundtrip_and_end_cleanly() {
        let (mut a, mut b) = tokio::io::duplex(64);
        write_frame(&mut a, br#"{"x":1}"#).await.unwrap();
        drop(a);
        assert_eq!(read_frame(&mut b).await.unwrap().unwrap(), br#"{"x":1}"#);
        assert!(read_frame(&mut b).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn oversized_frames_are_refused() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&u32::MAX.to_ne_bytes()).await.unwrap();
        assert!(read_frame(&mut b).await.is_err());
        let big = vec![b'x'; MAX_TO_BROWSER + 1];
        assert!(write_frame(&mut a, &big).await.is_err());
    }

    #[tokio::test]
    async fn lines_are_split_and_limited() {
        let mut r = BufReader::new(&b"one\n\ntwo\n"[..]);
        assert_eq!(read_line_limited(&mut r, 16).await.unwrap().unwrap(), "one");
        assert_eq!(read_line_limited(&mut r, 16).await.unwrap().unwrap(), "");
        assert_eq!(read_line_limited(&mut r, 16).await.unwrap().unwrap(), "two");
        assert!(read_line_limited(&mut r, 16).await.unwrap().is_none());
        let mut long = BufReader::new(&b"aaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"[..]);
        assert!(read_line_limited(&mut long, 8).await.is_err());
    }
}
