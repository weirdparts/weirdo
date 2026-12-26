---
title: Weirdo commands
description: Look up the weirdo command for creating, building, uploading and monitoring a project.
---

Run these commands in your project folder. Add `--help` to any of them to see
its options, for example `weirdo flash --help`. You don't need to install
anything to use them in the app's **Terminal**.

## Everyday commands

| Command | What it does |
| --- | --- |
| `weirdo init blink` | Creates a project in a new `blink` folder. Asks for the board and language |
| `weirdo build` | Builds your code without touching the board |
| `weirdo circuit` | Shows a Diretta circuit's pins, space, slowest path and time to spare. Build first to measure its speed |
| `weirdo sim` | Runs a circuit's testbenches on your computer, in Verilog, [VHDL](/hal/verilog/#vhdl) or [Python](/ide/build/#write-the-testbench-in-python). Name one to run only that one. `--waves` saves the signals. `--coverage` lists what the [testbenches miss](/ide/build/#see-what-the-testbench-misses). `--built` checks that the [built circuit](/ide/build/#check-the-built-circuit) does the same |
| `weirdo prove` | Checks a circuit's [assertions](/hal/verilog/#prove-your-assertions) for every possible input. Name a file to check only that one |
| `weirdo fmt` | Formats a Diretta project's Verilog in `fabric` and `src`. Name files to format only those. `--check` changes nothing and fails if a file isn't formatted |
| `weirdo block sync` | Adds a [ready-made Verilog block](/hal/verilog/#start-from-a-ready-made-block) to a Diretta project. Without a name, it lists them |
| `weirdo flash` | Builds, then replaces the program saved on the board |
| `weirdo flash --debug` | Uploads a program that you can [debug in the app](/ide/debug/). Chiare and Diretta only |
| `weirdo run` | Builds, then runs a regular Rust project on Diretta until the next reset |
| `weirdo monitor` | Shows what the board prints and sends what you type. **Ctrl+]** closes it |

To skip the questions, name the board and language.

```sh
weirdo init blink --board chiare --runtime arduino
```

The languages are `arduino`, `rust`, `embassy` and `micropython`. MicroPython
runs on Diretta and custom D121 boards.

## Find a board

| Command | What it does |
| --- | --- |
| `weirdo ports` | Lists connected boards and serial ports without opening them |
| `weirdo info` | Checks the board's USB loader. On Diretta, this stops your program. Press **RESET** to start it again |
| `weirdo board list` | Lists the boards Weirdo knows |
| `weirdo board check boards/custom.toml` | Checks a custom board file |

If several boards are connected, choose one with `--port`.

```sh
weirdo --port /dev/cu.usbmodem101 flash
```

Outside a project folder, name the board with `--board`, as in
`weirdo --board aria info`.

## Add libraries

| Command | What it does |
| --- | --- |
| `weirdo add NAME` | Adds a library to your project |
| `weirdo remove NAME` | Removes it |
| `weirdo tree` | Shows the libraries your project uses |
| `weirdo lock --upgrade` | Updates to newer versions |
| `weirdo sync` | Downloads the tools and libraries ahead of time |

After `weirdo sync`, add `--offline` to library commands to work without a connection. Check
the [Arduino](https://github.com/weirdparts/weirdo/blob/main/docs/reference/arduino/libraries.md) or
[MicroPython](https://github.com/weirdparts/weirdo/blob/main/docs/reference/micropython/libraries.md) library guide
before picking one.

## Clean up

| Command | What it does |
| --- | --- |
| `weirdo erase --yes` | Erases the saved program from Chiare or Diretta |
| `weirdo cache prune` | Deletes downloaded tools that none of your projects use |

Tools live in `~/.weirdo`. Set `WEIRDO_HOME` to an absolute path to keep them
somewhere else, such as a larger drive.

## Everything else

The [complete command reference](https://github.com/weirdparts/weirdo/blob/main/docs/reference/weirdo/cli.md)
covers every option, along with the commands for custom boards, D121 flash backups, PIOC programs and
files on a MicroPython board.
