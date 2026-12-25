//! The few system calls that Icarus Verilog's WebAssembly tools make, over
//! files in memory.
use super::python::{self, Python};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use wasmi::{Caller, Engine, Error, Extern, Linker, Module, Store};

pub type Files = BTreeMap<String, Vec<u8>>;

const BAD_FILE: i32 = 8;
const NOT_FOUND: i32 = 44;
/// The descriptor of the root folder, after standard input, output and errors.
const ROOT: i32 = 3;
/// Settings for cocotb's part of the simulator, which only Python testbenches load.
const ENVIRONMENT: [&str; 2] = [
    "GPI_USERS=cocotb.vpi,weirdo_start\0",
    "GPI_LOG_LEVEL=WARNING\0",
];

struct Open {
    path: String,
    at: usize,
    append: bool,
}

pub(super) struct Host<'a> {
    args: Vec<String>,
    files: &'a mut Files,
    open: Vec<Option<Open>>,
    /// Takes standard output and errors. Returns whether to go on.
    pub(super) print: &'a mut dyn FnMut(&[u8]),
    /// Bytes it may still write.
    room: usize,
    start: std::time::Instant,
    pub(super) python: Option<&'a mut Python>,
}

/// Why a program ended.
#[derive(Debug, PartialEq)]
pub enum End {
    Exit(i32),
    /// It wrote more than it may.
    Full,
}

#[derive(Debug)]
struct Full;
impl std::fmt::Display for Full {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("wrote too much")
    }
}
impl wasmi::errors::HostError for Full {}

pub(super) type Call<'a, 'b> = Caller<'a, Host<'b>>;

fn load<const N: usize>(c: &Call, at: i32) -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    memory(c).read(c, at as u32 as usize, &mut bytes)?;
    Ok(bytes)
}
fn load32(c: &Call, at: i32) -> Result<i32, Error> {
    Ok(i32::from_le_bytes(load(c, at)?))
}
fn store(c: &mut Call, at: i32, bytes: &[u8]) -> Result<(), Error> {
    memory(c).write(c, at as u32 as usize, bytes)?;
    Ok(())
}
pub(super) fn memory(c: &Call) -> wasmi::Memory {
    match c.get_export("memory") {
        Some(Extern::Memory(memory)) => memory,
        _ => panic!("the simulator has no memory"),
    }
}
fn text(c: &Call, at: i32, size: i32) -> Result<String, Error> {
    let mut bytes = vec![0; size as u32 as usize];
    memory(c).read(c, at as u32 as usize, &mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
/// The buffers of a read or write.
fn vectors(c: &Call, at: i32, count: i32) -> Result<Vec<(i32, usize)>, Error> {
    (0..count)
        .map(|n| {
            Ok((
                load32(c, at + n * 8)?,
                load32(c, at + n * 8 + 4)? as u32 as usize,
            ))
        })
        .collect()
}
/// A path from the root, without `.` and `..`.
fn plain(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => (),
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    parts.join("/")
}

impl Host<'_> {
    fn is_folder(&self, path: &str) -> bool {
        path.is_empty()
            || self
                .files
                .range(format!("{path}/")..)
                .next()
                .is_some_and(|(name, _)| name.starts_with(&format!("{path}/")))
    }
    fn opened(&mut self, fd: i32) -> Option<&mut Open> {
        self.open
            .get_mut(usize::try_from(fd - ROOT).ok()?)?
            .as_mut()
    }
}

/// Run a WASI program on `files`, which is its whole file system.
pub fn run(
    engine: &Engine,
    module: &Module,
    args: &[&str],
    files: &mut Files,
    room: usize,
    print: &mut dyn FnMut(&[u8]),
    python: Option<&mut Python>,
) -> Result<End> {
    let host = Host {
        args: args.iter().map(|arg| format!("{arg}\0")).collect(),
        files,
        open: vec![Some(Open {
            path: String::new(),
            at: 0,
            append: false,
        })],
        print,
        room,
        start: std::time::Instant::now(),
        python,
    };
    let mut linker = Linker::new(engine);
    define(&mut linker)?;
    let mut store = Store::new(engine, host);
    let instance = linker.instantiate_and_start(&mut store, module)?;
    let main = instance.get_typed_func::<(), ()>(&store, "_start")?;
    match main.call(&mut store, ()) {
        Ok(()) => Ok(End::Exit(0)),
        Err(error) if error.downcast_ref::<Full>().is_some() => Ok(End::Full),
        Err(error) => Ok(End::Exit(
            error.i32_exit_status().with_context(|| error.to_string())?,
        )),
    }
}

fn define(linker: &mut Linker<Host>) -> Result<(), Error> {
    linker.func_wrap("weirdo", "python", |mut c: Call, callback: i32| {
        python::run(&mut c, callback)
    })?;
    const WASI: &str = "wasi_snapshot_preview1";
    linker.func_wrap(WASI, "proc_exit", |code: i32| -> Result<(), Error> {
        Err(Error::i32_exit(code))
    })?;
    linker.func_wrap(
        WASI,
        "args_sizes_get",
        |mut c: Call, count: i32, size: i32| {
            let total: usize = c.data().args.iter().map(String::len).sum();
            let number = c.data().args.len() as u32;
            store(&mut c, count, &number.to_le_bytes())?;
            store(&mut c, size, &(total as u32).to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(WASI, "args_get", |mut c: Call, list: i32, mut to: i32| {
        for (n, arg) in c.data().args.clone().iter().enumerate() {
            store(&mut c, list + n as i32 * 4, &to.to_le_bytes())?;
            store(&mut c, to, arg.as_bytes())?;
            to += arg.len() as i32;
        }
        Ok::<_, Error>(0)
    })?;
    linker.func_wrap(
        WASI,
        "environ_sizes_get",
        |mut c: Call, count: i32, size: i32| {
            let total: usize = ENVIRONMENT.iter().map(|text| text.len()).sum();
            store(&mut c, count, &(ENVIRONMENT.len() as u32).to_le_bytes())?;
            store(&mut c, size, &(total as u32).to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "environ_get",
        |mut c: Call, list: i32, mut to: i32| {
            for (n, text) in ENVIRONMENT.iter().enumerate() {
                store(&mut c, list + n as i32 * 4, &to.to_le_bytes())?;
                store(&mut c, to, text.as_bytes())?;
                to += text.len() as i32;
            }
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "clock_time_get",
        |mut c: Call, clock: i32, _: i64, to: i32| {
            let time = if clock == 0 {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
            } else {
                c.data().start.elapsed()
            };
            store(&mut c, to, &(time.as_nanos() as u64).to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(WASI, "poll_oneoff", |_: i32, _: i32, _: i32, _: i32| 52)?;
    linker.func_wrap(WASI, "fd_fdstat_set_flags", |_: i32, _: i32| 0)?;
    linker.func_wrap(WASI, "fd_fdstat_get", |mut c: Call, fd: i32, to: i32| {
        let kind = match fd {
            0..ROOT => 2u8,
            _ => match c.data_mut().opened(fd) {
                None => return Ok(BAD_FILE),
                Some(open) if open.path.is_empty() => 3,
                Some(_) => 4,
            },
        };
        let mut stat = [0xff; 24];
        stat[..8].copy_from_slice(&[kind, 0, 0, 0, 0, 0, 0, 0]);
        store(&mut c, to, &stat)?;
        Ok::<_, Error>(0)
    })?;
    linker.func_wrap(WASI, "fd_prestat_get", |mut c: Call, fd: i32, to: i32| {
        if fd != ROOT {
            return Ok(BAD_FILE);
        }
        store(&mut c, to, &[0, 0, 0, 0, 1, 0, 0, 0])?;
        Ok::<_, Error>(0)
    })?;
    linker.func_wrap(
        WASI,
        "fd_prestat_dir_name",
        |mut c: Call, _: i32, to: i32, _: i32| {
            store(&mut c, to, b"/")?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(WASI, "fd_close", |mut c: Call, fd: i32| {
        if let Some(slot) = c.data_mut().open.get_mut((fd - ROOT) as u32 as usize) {
            *slot = None;
        }
        0
    })?;
    linker.func_wrap(
        WASI,
        "fd_seek",
        |mut c: Call, fd: i32, by: i64, from: i32, to: i32| {
            let host = c.data_mut();
            let Some(open) = host
                .open
                .get_mut((fd - ROOT) as u32 as usize)
                .and_then(Option::as_mut)
            else {
                return Ok(BAD_FILE);
            };
            let base = match from {
                0 => 0,
                1 => open.at,
                _ => host.files.get(&open.path).map_or(0, Vec::len),
            };
            let at = (base as i64 + by).max(0);
            open.at = at as usize;
            store(&mut c, to, &at.to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "fd_read",
        |mut c: Call, fd: i32, list: i32, count: i32, size: i32| {
            let mut read = 0;
            if fd >= ROOT {
                for (to, room) in vectors(&c, list, count)? {
                    let memory = memory(&c);
                    let (memory, host) = memory.data_and_store_mut(&mut c);
                    let Some(open) = host
                        .open
                        .get_mut((fd - ROOT) as usize)
                        .and_then(Option::as_mut)
                    else {
                        return Ok(BAD_FILE);
                    };
                    let file = host.files.get(&open.path).map_or(&[][..], Vec::as_slice);
                    let part = &file[open.at.min(file.len())..];
                    let part = &part[..room.min(part.len())];
                    let to = to as u32 as usize;
                    let Some(into) = memory.get_mut(to..to + part.len()) else {
                        return Ok(BAD_FILE);
                    };
                    into.copy_from_slice(part);
                    open.at += part.len();
                    read += part.len();
                }
            }
            store(&mut c, size, &(read as u32).to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "fd_write",
        |mut c: Call, fd: i32, list: i32, count: i32, size: i32| {
            let mut written = 0;
            for (from, length) in vectors(&c, list, count)? {
                let memory = memory(&c);
                let (memory, host) = memory.data_and_store_mut(&mut c);
                let from = from as u32 as usize;
                let Some(bytes) = memory.get(from..from + length) else {
                    return Ok(BAD_FILE);
                };
                host.room = host
                    .room
                    .checked_sub(length)
                    .ok_or_else(|| Error::host(Full))?;
                if fd < ROOT {
                    (host.print)(bytes);
                } else {
                    let Some(open) = host
                        .open
                        .get_mut((fd - ROOT) as usize)
                        .and_then(Option::as_mut)
                    else {
                        return Ok(BAD_FILE);
                    };
                    let file = host.files.entry(open.path.clone()).or_default();
                    if open.append {
                        open.at = file.len();
                    }
                    let end = open.at + length;
                    if file.len() < end {
                        file.resize(end, 0);
                    }
                    file[open.at..end].copy_from_slice(bytes);
                    open.at = end;
                }
                written += length;
            }
            store(&mut c, size, &(written as u32).to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "path_open",
        |mut c: Call,
         _: i32,
         _: i32,
         path: i32,
         size: i32,
         how: i32,
         _: i64,
         _: i64,
         flags: i32,
         to: i32| {
            const CREATE: i32 = 1;
            const TRUNCATE: i32 = 8;
            let path = plain(&text(&c, path, size)?);
            let host = c.data_mut();
            if !host.is_folder(&path) {
                if how & CREATE != 0 {
                    host.files.entry(path.clone()).or_default();
                }
                let Some(file) = host.files.get_mut(&path) else {
                    return Ok(NOT_FOUND);
                };
                if how & TRUNCATE != 0 {
                    file.clear();
                }
            }
            let slot = host
                .open
                .iter()
                .position(Option::is_none)
                .unwrap_or_else(|| {
                    host.open.push(None);
                    host.open.len() - 1
                });
            host.open[slot] = Some(Open {
                path,
                at: 0,
                append: flags & 1 != 0,
            });
            store(&mut c, to, &(slot as i32 + ROOT).to_le_bytes())?;
            Ok::<_, Error>(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "path_filestat_get",
        |mut c: Call, _: i32, _: i32, path: i32, size: i32, to: i32| {
            let path = plain(&text(&c, path, size)?);
            let host = c.data();
            let (kind, length) = match host.files.get(&path) {
                Some(file) => (4u8, file.len()),
                None if host.is_folder(&path) => (3, 0),
                None => return Ok(NOT_FOUND),
            };
            let mut stat = [0; 64];
            stat[16] = kind;
            stat[24] = 1;
            stat[32..40].copy_from_slice(&(length as u64).to_le_bytes());
            store(&mut c, to, &stat)?;
            Ok::<_, Error>(0)
        },
    )?;
    // Only for library folders, which the tools don't get.
    linker.func_wrap(
        WASI,
        "fd_readdir",
        |mut c: Call, _: i32, _: i32, _: i32, _: i64, size: i32| {
            store(&mut c, size, &[0; 4])?;
            Ok::<_, Error>(0)
        },
    )?;
    Ok(())
}
