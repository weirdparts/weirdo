//! Python testbenches. cocotb runs in the user's own Python, and asks for the
//! functions of the simulator over pipes. `toolchains/cocotb/host.py` is the
//! other end.
use super::{
    unpack,
    wasi::{Call, memory},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};
use wasmi::{Error, Extern, Func, Val, ValType};

const PACK: &[u8] = include_bytes!("../../../../toolchains/cocotb/cocotb.pack");
const OWN: [(&str, &str); 3] = [
    (
        "site/cocotb/simulator.py",
        include_str!("../../../../toolchains/cocotb/simulator.py"),
    ),
    (
        "site/weirdo_bench.py",
        include_str!("../../../../toolchains/cocotb/weirdo_bench.py"),
    ),
    (
        "host.py",
        include_str!("../../../../toolchains/cocotb/host.py"),
    ),
];
/// Where Python's part of a simulation goes in the project.
const FOLDER: &str = "target/weirdo/python";

pub struct Python {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

/// What Python asks for.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Message {
    Call(String, Vec<Value>),
    Text(String, Vec<Value>),
    Print(String),
    Done(i32),
}

/// A command for a Python that is new enough.
fn find() -> Result<Command> {
    let names: &[&[&str]] = if cfg!(windows) {
        &[&["py", "-3"], &["python"], &["python3"]]
    } else {
        &[&["python3"], &["python"]]
    };
    for name in names {
        let command = || {
            let mut command = Command::new(name[0]);
            command.args(&name[1..]);
            command
        };
        let check = "import sys; sys.exit(sys.version_info < (3, 11))";
        let found = command()
            .args(["-c", check])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if found.is_ok_and(|status| status.success()) {
            return Ok(command());
        }
    }
    bail!(
        "Python testbenches need Python 3.11 or later. Get it from https://www.python.org/downloads"
    )
}

/// Write cocotb to the project, unless it is there.
fn install(folder: &Path) -> Result<PathBuf> {
    let mut hash = Sha256::new();
    hash.update(PACK);
    for (_, text) in OWN {
        hash.update(text);
    }
    let name: String = hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let installed = folder.join(name);
    if installed.exists() {
        return Ok(installed);
    }
    fs::create_dir_all(folder)?;
    let new = tempfile::tempdir_in(folder)?;
    let own = OWN.map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()));
    for (path, bytes) in unpack(PACK)?.into_iter().chain(own) {
        let path = new.path().join(path);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, bytes)?;
    }
    // Another run can be faster.
    if let Err(error) = fs::rename(new.path(), &installed)
        && !installed.exists()
    {
        return Err(error).context("installing cocotb");
    }
    Ok(installed)
}

impl Python {
    /// Start Python for the testbench `bench` of the module `top`.
    pub fn start(root: &Path, bench: &str, top: &str) -> Result<Self> {
        let mut command = find()?;
        let folder = root.join(FOLDER);
        let mut child = command
            .arg(install(&folder)?.join("host.py"))
            .args([bench, top, "1"])
            .current_dir(root)
            .env("PYTHONPYCACHEPREFIX", folder.join("cache"))
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("starting Python")?;
        Ok(Python {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().context("starting Python")?),
            child,
        })
    }

    fn send(&mut self, message: Value) -> Result<()> {
        let input = self.input.as_mut().context("Python stopped")?;
        writeln!(input, "{message}").context("Python stopped")
    }

    fn receive(&mut self) -> Result<Message> {
        let mut line = String::new();
        let size = self.output.read_line(&mut line)?;
        ensure!(size > 0, "Python stopped");
        Ok(serde_json::from_str(&line)?)
    }
}

impl Drop for Python {
    /// Let it write its files, but not go on.
    fn drop(&mut self) {
        self.input = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

/// The error of a host function, with its cause.
fn host(error: anyhow::Error) -> Error {
    Error::new(format!("{error:#}"))
}

fn function(c: &Call, name: &str) -> Result<Func, Error> {
    c.get_export(name)
        .and_then(Extern::into_func)
        .ok_or_else(|| Error::new(format!("the simulator has no {name}")))
}

fn one(c: &mut Call, name: &str, argument: i32) -> Result<i32, Error> {
    let function = function(c, name)?;
    let mut result = [Val::I32(0)];
    let count = function.ty(&*c).results().len();
    function.call(&mut *c, &[Val::I32(argument)], &mut result[..count])?;
    Ok(result[0].i32().unwrap_or_default())
}

/// Call an export of the simulator. Text has one byte for each character.
fn call(c: &mut Call, name: &str, args: &[Value]) -> Result<Val, Error> {
    let function = function(c, name)?;
    let ty = function.ty(&*c);
    let mut texts = Vec::new();
    let mut given = Vec::new();
    for (arg, kind) in args.iter().zip(ty.params()) {
        given.push(match (arg, kind) {
            (Value::String(text), _) => {
                let mut bytes: Vec<u8> = text.chars().map(|c| c as u8).collect();
                bytes.push(0);
                let at = one(c, "malloc", bytes.len() as i32)?;
                memory(c).write(&mut *c, at as u32 as usize, &bytes)?;
                texts.push(at);
                Val::I32(at)
            }
            (_, ValType::F64) => Val::F64(arg.as_f64().unwrap_or_default().into()),
            _ => Val::I32(arg.as_i64().unwrap_or_default() as i32),
        });
    }
    let mut result = [Val::I32(0)];
    function.call(&mut *c, &given, &mut result[..ty.results().len()])?;
    for at in texts {
        one(c, "free", at)?;
    }
    let [result] = result;
    Ok(result)
}

fn text(c: &Call, at: i32) -> Option<String> {
    let bytes = memory(c).data(c).get(at as u32 as usize..)?;
    let bytes = bytes.iter().take_while(|&&byte| byte != 0);
    (at != 0).then(|| bytes.map(|&byte| char::from(byte)).collect())
}

/// Run a callback in Python, which can use the simulator meanwhile.
pub fn run(c: &mut Call, callback: i32) -> Result<i32, Error> {
    fn python<'a>(c: &'a mut Call) -> Result<&'a mut Python, Error> {
        let python = c.data_mut().python.as_deref_mut();
        python.ok_or_else(|| Error::new("this testbench has no Python"))
    }
    python(c)?.send(json!(["run", callback])).map_err(host)?;
    loop {
        let value = match python(c)?.receive().map_err(host)? {
            Message::Done(status) => return Ok(status),
            Message::Print(text) => {
                (c.data_mut().print)(text.as_bytes());
                continue;
            }
            Message::Call(name, args) => match call(c, &name, &args)? {
                Val::F64(value) => json!(f64::from(value)),
                value => json!(value.i32()),
            },
            Message::Text(name, args) => {
                let at = call(c, &name, &args)?.i32().unwrap_or_default();
                json!(text(c, at))
            }
        };
        python(c)?.send(json!(["value", value])).map_err(host)?;
    }
}
