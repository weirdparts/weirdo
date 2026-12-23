//! Debug-only integration test. The peer is the adjacent, packaged stdio adapter.
//! Only synthetic starter data is used. No device, clipboard or account access.
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

pub fn check(pair: &str) -> Result<()> {
    let path = std::env::current_exe()?
        .with_file_name(format!("weirdware-mcp{}", std::env::consts::EXE_SUFFIX));
    let mut child = Command::new(path)
        .env("WEIRDWARE_PAIR", pair)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut rpc = |id: u32, method: &str, params: Value| -> Result<Value> {
        let req = json!({"jsonrpc":"2.0","method":method,"id":id,"params":params});
        writeln!(input, "{req}")?;
        let mut line = String::new();
        output.read_line(&mut line)?;
        let response: Value = serde_json::from_str(&line)?;
        ensure!(response["id"] == id, "Unexpected MCP reply");
        Ok(response)
    };
    let info = rpc(1, "initialize", json!({}))?;
    ensure!(
        info["result"]["serverInfo"]["name"] == "weirdware-ide",
        "Missing MCP server"
    );
    let listed = rpc(2, "tools/call", json!({"name":"list_files"}))?;
    ensure!(
        listed["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|t| t.contains("src/main.rs")),
        "Missing project source"
    );
    let denied = rpc(
        3,
        "tools/call",
        json!({"name":"read_file","arguments":{"path":"../secret"}}),
    )?;
    ensure!(
        denied["result"]["isError"] == true,
        "Source permissions failed"
    );
    let denied = rpc(4, "tools/call", json!({"name":"build"}))?;
    ensure!(
        denied["result"]["isError"] == true,
        "Read-only pairing could build"
    );
    let rejected = rpc(5, "tools/call", json!({"name":"terminal"}))?;
    ensure!(
        rejected["error"]["code"] == -32602,
        "Unexpected terminal access"
    );
    drop(input);
    ensure!(child.wait()?.success(), "MCP adapter failed");
    Ok(())
}
