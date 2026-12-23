//! Tiny stdio adapter. Never log the session credential or pass it on argv.
use std::{
    env,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpStream},
};
// Flush partial reads immediately. A buffered pipe may wait for the rest
// of a block while the client is waiting for a single JSON-RPC response.
fn forward(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut bytes = [0u8; 8192];
    loop {
        let n = match input.read(&mut bytes) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            return Ok(());
        }
        output.write_all(&bytes[..n])?;
        output.flush()?;
    }
}
fn main() -> io::Result<()> {
    let pair = env::var("WEIRDWARE_PAIR").unwrap_or_default();
    let (port, key) = pair
        .split_once('.')
        .and_then(|(p, k)| Some((p.parse::<u16>().ok()?, k)))
        .filter(|(_, k)| k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::other("Pair an assistant in Weirdware and set WEIRDWARE_PAIR"))?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    writeln!(stream, "{key}")?;
    let mut writer = stream.try_clone()?;
    std::thread::spawn(move || {
        let _ = forward(&mut io::stdin().lock(), &mut writer);
        let _ = writer.shutdown(Shutdown::Write);
    });
    forward(&mut stream, &mut io::stdout().lock())?;
    Ok(())
}
