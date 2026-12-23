//! Framing JSON-RPC di LSP: `Content-Length: N\r\n\r\n` seguito da N byte.

use std::io;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// A message larger than this is treated as a broken stream.
const MAX_MESSAGE: usize = 512 * 1024 * 1024;

/// Reads framed messages from a byte stream (the server's stdout).
pub struct FrameReader<R> {
    reader: BufReader<R>,
    line: String,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader: BufReader::new(reader),
            line: String::new(),
        }
    }

    /// The next message body, or `None` at the end of the stream (between
    /// messages). Headers other than `Content-Length` are ignored.
    pub async fn read(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut length = None;
        let mut first = true;
        loop {
            self.line.clear();
            let n = self.reader.read_line(&mut self.line).await?;
            if n == 0 {
                return if first && length.is_none() {
                    Ok(None)
                } else {
                    Err(io::ErrorKind::UnexpectedEof.into())
                };
            }
            first = false;
            let line = self.line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            let Some((name, value)) = line.split_once(':') else {
                return Err(invalid(tf!(
                    "invalid header: {line}",
                    line = format!("{:?}", line)
                )));
            };
            if name.trim().eq_ignore_ascii_case("content-length") {
                let value = value.trim();
                let n = value.parse::<usize>().map_err(|_| {
                    invalid(tf!(
                        "invalid Content-Length: {value}",
                        value = format!("{:?}", value)
                    ))
                })?;
                length = Some(n);
            }
        }
        let Some(length) = length else {
            return Err(invalid(t!("missing Content-Length").to_owned()));
        };
        if length > MAX_MESSAGE {
            return Err(invalid(tf!("message too large: {length} bytes", length)));
        }
        let mut body = vec![0; length];
        self.reader.read_exact(&mut body).await?;
        Ok(Some(body))
    }
}

fn invalid(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Writes one framed message and flushes it.
pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, body: &[u8]) -> io::Result<()> {
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use tokio::io::ReadBuf;

    use super::*;

    /// Yields the given chunks one per read, like a pipe.
    struct Chunks(Vec<Vec<u8>>);

    impl AsyncRead for Chunks {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if let Some(chunk) = self.0.first_mut() {
                let n = chunk.len().min(buf.remaining());
                buf.put_slice(&chunk[..n]);
                chunk.drain(..n);
                if chunk.is_empty() {
                    self.0.remove(0);
                }
            }
            Poll::Ready(Ok(()))
        }
    }

    fn frame(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    }

    async fn read_all(chunks: Vec<Vec<u8>>) -> io::Result<Vec<String>> {
        let mut reader = FrameReader::new(Chunks(chunks));
        let mut out = Vec::new();
        while let Some(body) = reader.read().await? {
            out.push(String::from_utf8(body).unwrap());
        }
        Ok(out)
    }

    #[tokio::test]
    async fn message_split_at_every_byte() {
        let body = r#"{"jsonrpc":"2.0","method":"x","params":"è😀"}"#;
        let bytes = frame(body).into_bytes();
        let chunks = bytes.iter().map(|&b| vec![b]).collect();
        assert_eq!(read_all(chunks).await.unwrap(), [body]);
    }

    #[tokio::test]
    async fn several_messages_in_one_chunk_and_split_across_chunks() {
        let bodies = [r#"{"id":1}"#, r#"{"id":2,"result":"ü"}"#, "{}"];
        let all: String = bodies.iter().map(|b| frame(b)).collect();
        // One chunk with everything.
        assert_eq!(
            read_all(vec![all.clone().into_bytes()]).await.unwrap(),
            bodies
        );
        // Chunks that cut headers and bodies in the middle.
        let bytes = all.into_bytes();
        let chunks = bytes.chunks(7).map(<[u8]>::to_vec).collect();
        assert_eq!(read_all(chunks).await.unwrap(), bodies);
    }

    #[tokio::test]
    async fn other_headers_and_case_are_accepted() {
        let body = "{}";
        let text = format!(
            "content-length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(read_all(vec![text.into_bytes()]).await.unwrap(), [body]);
    }

    #[tokio::test]
    async fn broken_streams_are_errors() {
        let truncated = frame("{\"id\":1}");
        let truncated = truncated.as_bytes()[..truncated.len() - 2].to_vec();
        assert!(read_all(vec![truncated]).await.is_err());
        assert!(
            read_all(vec![b"Content-Type: x\r\n\r\n{}".to_vec()])
                .await
                .is_err()
        );
        assert!(
            read_all(vec![b"Content-Length: dieci\r\n\r\n".to_vec()])
                .await
                .is_err()
        );
        assert!(read_all(vec![]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn written_frames_read_back() {
        let (mut a, b) = tokio::io::duplex(16);
        let writer = tokio::spawn(async move {
            write_frame(&mut a, "{\"a\":\"è\"}".as_bytes())
                .await
                .unwrap();
            write_frame(&mut a, b"[]").await.unwrap();
        });
        let mut reader = FrameReader::new(b);
        assert_eq!(
            reader.read().await.unwrap().unwrap(),
            "{\"a\":\"è\"}".as_bytes()
        );
        assert_eq!(reader.read().await.unwrap().unwrap(), b"[]");
        writer.await.unwrap();
        assert!(reader.read().await.unwrap().is_none());
    }
}
