use super::repl::Repl;
use crate::backends::Link;
use anyhow::{Context, Result, ensure};

pub const MAX_FILE: usize = 4 * 1024 * 1024;
pub trait Filesystem {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>>;
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<()>;
    fn rename(&mut self, from: &str, to: &str) -> Result<()>;
    fn remove(&mut self, path: &str) -> Result<()>;
    fn mkdir(&mut self, path: &str) -> Result<()>;
    fn list(&mut self, path: &str) -> Result<Vec<String>>;
    fn rmdir(&mut self, path: &str) -> Result<()>;
}
// ASCII bytes literals work on minimal ports without json/binascii/hashlib.
pub fn literal(bytes: &[u8]) -> String {
    let mut s = String::from("b'");
    for b in bytes {
        s.push_str(&format!("\\x{b:02x}"));
    }
    s.push('\'');
    s
}
pub fn string(s: &str) -> String {
    // Paths are ASCII-validated before filesystem mutation. str(bytes, encoding)
    // works even when the optional bytes.decode method is omitted by a port.
    format!("str({},'utf-8')", literal(s.as_bytes()))
}
fn unhex(s: &str) -> Result<Vec<u8>> {
    let s = s.trim();
    ensure!(
        s.len().is_multiple_of(2) && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid file response"
    );
    (0..s.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&s[i..i + 2], 16)?))
        .collect()
}
impl<L: Link> Filesystem for Repl<L> {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        let size = self.fs_exec("read size", path, &format!("import os\ntry:\n with open({},'rb') as f:\n  f.seek(0,2)\n  print(f.tell())\nexcept OSError as e:\n if e.args[0]!=2: raise\n print(-1)\n", string(path))).with_context(|| format!("reading size of {path}"))?;
        let size: i64 = size.trim().parse()?;
        if size == -1 {
            return Ok(None);
        }
        ensure!(
            size >= 0 && size as usize <= MAX_FILE,
            "file exceeds deployment limit: {path}"
        );
        let mut bytes = Vec::with_capacity(size as usize);
        for offset in (0..size).step_by(256) {
            let part = self.fs_exec("read chunk", path, &format!("with open({},'rb') as f:\n f.seek({offset})\n h='0123456789abcdef'\n print(''.join(h[b>>4]+h[b&15] for b in f.read(256)))\n", string(path))).with_context(|| format!("reading {path} at offset {offset}"))?;
            bytes.extend(unhex(&part)?);
        }
        ensure!(
            bytes.len() == size as usize,
            "file changed during read: {path}"
        );
        Ok(Some(bytes))
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() <= MAX_FILE,
            "file exceeds deployment limit: {path}"
        );
        self.fs_exec(
            "create file",
            path,
            &format!("with open({},'wb') as f:\n pass\n", string(path)),
        )
        .with_context(|| format!("creating {path}"))?;
        for (index, chunk) in bytes.chunks(256).enumerate() {
            self.fs_exec(
                "append chunk",
                path,
                &format!(
                    "with open({},'ab') as f:\n assert f.write({}) == {}\n",
                    string(path),
                    literal(chunk),
                    chunk.len()
                ),
            )
            .with_context(|| format!("writing {path} at offset {}", index * 256))?;
        }
        ensure!(
            self.read(path)?.as_deref() == Some(bytes),
            "read-back mismatch: {path}"
        );
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.fs_exec(
            "rename",
            from,
            &format!("import os\nos.rename({},{})", string(from), string(to)),
        )
        .with_context(|| format!("renaming {from} to {to}"))?;
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<()> {
        self.fs_exec(
            "remove file",
            path,
            &format!(
                "import os\ntry:\n os.remove({})\nexcept OSError as e:\n if e.args[0]!=2: raise\n",
                string(path)
            ),
        )
        .with_context(|| format!("removing {path}"))?;
        Ok(())
    }
    fn mkdir(&mut self, path: &str) -> Result<()> {
        self.fs_exec("create directory", path, &format!("import os\ntry:\n os.mkdir({0})\nexcept OSError as e:\n if e.args[0]!=17: raise\n os.listdir({0})\n", string(path))).with_context(|| format!("creating directory {path}"))?;
        Ok(())
    }
    fn list(&mut self, path: &str) -> Result<Vec<String>> {
        let text = self.fs_exec("list directory", path, &format!(
            "import os\nfor n in os.listdir({}):\n h='0123456789abcdef'\n print(''.join(h[b>>4]+h[b&15] for b in bytes(n,'utf-8')))\n",
            string(path)
        )).with_context(|| format!("listing {path}"))?;
        text.lines()
            .map(|s| Ok(String::from_utf8(unhex(s)?)?))
            .collect()
    }
    fn rmdir(&mut self, path: &str) -> Result<()> {
        self.fs_exec(
            "remove directory",
            path,
            &format!("import os\nos.rmdir({})", string(path)),
        )
        .with_context(|| format!("removing directory {path}"))?;
        Ok(())
    }
}
