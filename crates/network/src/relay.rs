//! TLS relay framing shared by the client and forwarder.
use netgo_domain::{Error, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const ALPN: &[u8] = b"ng-wg-relay-v1";

// Each payload carries at most one datagram, regardless of stream length.
const MAX_FRAME: usize = crate::MAX_DATAGRAM_BYTES;

#[derive(Default)]
pub struct Reader {
    header: [u8; 5],
    payload: Vec<u8>,
    filled: usize,
}

impl Reader {
    // UDP or ticket renewal can interrupt either read in select!. Keep progress
    // and the reusable payload buffer outside the read future.
    pub async fn read<'a>(
        &'a mut self,
        stream: &mut (impl AsyncRead + Unpin),
    ) -> Result<(u8, &'a [u8])> {
        while self.filled < 5 {
            let n = stream.read(&mut self.header[self.filled..]).await?;
            if n == 0 {
                return Err(Error::Unavailable("relay_closed"));
            }
            self.filled += n;
        }
        let [kind, a, b, c, d] = self.header;
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        if kind > 2 || length > MAX_FRAME {
            return Err(Error::Invalid("invalid_relay_frame"));
        }
        self.payload.resize(length, 0);
        while self.filled < 5 + length {
            let n = stream.read(&mut self.payload[self.filled - 5..]).await?;
            if n == 0 {
                return Err(Error::Unavailable("relay_closed"));
            }
            self.filled += n;
        }
        self.filled = 0;
        Ok((kind, &self.payload))
    }
}

pub async fn write(writer: &mut (impl AsyncWrite + Unpin), kind: u8, bytes: &[u8]) -> Result<()> {
    if kind > 2 || bytes.len() > MAX_FRAME {
        return Err(Error::Invalid("invalid_relay_frame"));
    }
    let [a, b, c, d] = (bytes.len() as u32).to_be_bytes();
    writer.write_all(&[kind, a, b, c, d]).await?;
    writer.write_all(bytes).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stream_can_carry_multiple_full_frames() {
        let (mut tx, mut rx) = tokio::io::duplex(4096);
        let sending = async {
            for value in 1..=3 {
                write(&mut tx, 1, &vec![value; MAX_FRAME]).await.unwrap();
            }
            assert!(write(&mut tx, 1, &vec![0; MAX_FRAME + 1]).await.is_err());
        };
        let receiving = async {
            let mut reader = Reader::default();
            for value in 1..=3 {
                let (kind, payload) = reader.read(&mut rx).await.unwrap();
                assert_eq!(kind, 1);
                assert_eq!(payload.len(), MAX_FRAME);
                assert!(payload.iter().all(|byte| *byte == value));
            }
        };
        tokio::join!(sending, receiving);
    }
    #[tokio::test]
    async fn interrupted_header_and_payload_resume_at_the_right_byte() {
        let (mut tx, mut rx) = tokio::io::duplex(32);
        let mut reader = Reader::default();
        for chunk in [&[1, 0][..], &[0, 0, 3, 7]] {
            tx.write_all(chunk).await.unwrap();
            tokio::select! {
                biased;
                _ = reader.read(&mut rx) => panic!("incomplete frame"),
                _ = std::future::ready(()) => {}
            }
        }
        tx.write_all(&[8, 9]).await.unwrap();
        write(&mut tx, 2, b"ok").await.unwrap();
        assert_eq!(reader.read(&mut rx).await.unwrap(), (1, &[7, 8, 9][..]));
        assert_eq!(reader.read(&mut rx).await.unwrap(), (2, &b"ok"[..]));
        tx.write_all(&[1, 0, 1, 0, 1]).await.unwrap();
        assert!(reader.read(&mut rx).await.is_err());
    }
}
