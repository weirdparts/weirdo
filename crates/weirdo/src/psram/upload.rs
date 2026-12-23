use anyhow::{Context, Result, bail, ensure};
use std::io::{Read, Write};
use weird_app_image::HEADER_LEN;

pub fn send(link: &mut (impl Read + Write + ?Sized), image: &[u8]) -> Result<()> {
    ensure!(image.len() >= HEADER_LEN, "missing header");
    link.write_all(&image[..HEADER_LEN])?;
    expect(link, b"HEAD")?;
    for (sequence, chunk) in image[HEADER_LEN..].chunks(1024).enumerate() {
        link.write_all(chunk)?;
        expect(link, b"ACK1")?;
        let mut ack = [0; 4];
        link.read_exact(&mut ack)?;
        ensure!(
            u32::from_le_bytes(ack) as usize == sequence,
            "out-of-order acknowledgement; reset the loader before retrying"
        );
    }
    expect(link, b"EXEC").context("loader did not verify and execute the image")
}
fn expect(link: &mut (impl Read + ?Sized), expected: &[u8; 4]) -> Result<()> {
    let mut response = [0; 4];
    link.read_exact(&mut response)?;
    if response == *b"RAM " {
        let mut message = Vec::new();
        for _ in 0..128 {
            let mut byte = [0];
            link.read_exact(&mut byte)?;
            if byte[0] == b'\n' {
                break;
            }
            message.push(byte[0]);
        }
        bail!("loader: {}", String::from_utf8_lossy(&message).trim());
    }
    ensure!(
        response == *expected,
        "unexpected loader response {response:?}, expected {expected:?}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Link {
        input: std::io::Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Read for Link {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = out.len().min(1);
            self.input.read(&mut out[..n])
        }
    }
    impl Write for Link {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let n = bytes.len().min(7);
            self.output.extend_from_slice(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn partial_io_and_chunk_acknowledgements() {
        let image = vec![0x42; HEADER_LEN + 2050];
        let mut input = b"HEAD".to_vec();
        for i in 0u32..3 {
            input.extend_from_slice(b"ACK1");
            input.extend_from_slice(&i.to_le_bytes());
        }
        input.extend_from_slice(b"EXEC");
        let mut link = Link {
            input: std::io::Cursor::new(input),
            output: Vec::new(),
        };
        send(&mut link, &image).unwrap();
        assert_eq!(link.output, image);
    }
    #[test]
    fn refusal_stops_before_payload_and_bad_sequence_stops_next_chunk() {
        let image = vec![0; HEADER_LEN + 2048];
        let mut link = Link {
            input: std::io::Cursor::new(b"RAM FAIL HEADER Identity\r\n".to_vec()),
            output: Vec::new(),
        };
        assert!(
            send(&mut link, &image)
                .unwrap_err()
                .to_string()
                .contains("Identity")
        );
        assert_eq!(link.output.len(), HEADER_LEN);
        link.input = std::io::Cursor::new(b"HEADACK1\x01\x00\x00\x00".to_vec());
        link.output.clear();
        assert!(send(&mut link, &image).is_err());
        assert_eq!(link.output.len(), HEADER_LEN + 1024);
    }
}
