---
title: Upload to Diretta over USB
description: Try a project, save it on Diretta or recover an interrupted upload using a USB-C data cable.
---

Diretta ships with a USB bootloader. This small program starts when the
board powers up or you press **RESET**. It handles uploads even if your
own circuit doesn't use USB.

Connect a USB-C data cable and open a terminal in your project folder.
If you need a project, start with [Blink an LED](/boards/diretta/).

| What you want to do | Command |
| --- | --- |
| Try a change until the next reset | `weirdo run` |
| Save the program and circuit on the board | `weirdo flash` |
| Check that the loader is listening | `weirdo info` |
| Remove the saved program and circuit | `weirdo erase --yes` |

The temporary run is available for regular Rust projects. The
[Embassy, Arduino and MicroPython starters](/programming/) need
`weirdo flash`. Close `weirdo monitor` with **Ctrl+]** before uploading.

## How uploads work

Start with `weirdo run` or `weirdo flash`. With a new Diretta project,
weirdo restarts the board automatically. You can leave the USB cable
connected between uploads.

New projects include a [USB serial circuit](/hal/ag32/#usb-serial).
After `board::init()`, your computer sees `Diretta`. When you upload
again, weirdo asks the running program to switch to `diretta boot`.
Close any serial monitor on that port first. Running `weirdo info` also
stops your program and opens the loader.

If you remove the `usb0` core, Diretta leaves the serial port list while your
program runs. Weirdo warns you before it saves such a program. To upload
again, [double-tap **RESET**](#if-weirdo-cant-find-the-board). You need an SWD
programmer only if the loader itself was erased. To stop the warning, use
`weirdo flash --hide-usb-warning` once, or select **Don't remind me again** in the IDE.

Plugging in Diretta starts your saved project. Press **RESET** once to
restart it or leave the loader after `weirdo info`. If there's no valid
saved project, the loader stays open automatically.

## Try a change or save it

`weirdo run` puts the program and circuit in temporary memory. Press
**RESET** to return to your saved version. Temporary programs have
4 KiB for code. The USB handler shares a separate area with constants
and initial data.

`weirdo flash` replaces the saved project. Rust and Arduino have 36 KiB
for the program and a separate slot for the circuit. MicroPython fits
its interpreter across both slots by compressing the circuit.

Keep the cable connected until weirdo reports that
Diretta verified the program and circuit. They start immediately and
run again each time you power up the board.

`weirdo erase --yes` removes the saved project and leaves the loader
ready for another upload. Some early loaders only support replacing a
project with `weirdo flash`. Weirdo tells you if yours can't erase it.

## If an upload stops

Reconnect the board and repeat the command. Diretta checks both parts
of a saved project before starting it. If either is incomplete, the
loader waits for you to upload again. There's only one saved copy,
so keep the project on your computer.

## If weirdo can't find the board

Start the upload. If weirdo says it’s waiting for Diretta, **press RESET
twice within half a second**. This opens the loader even if your program
has stopped responding or runs without USB or interrupts. Weirdo
continues the upload automatically. Leave the board connected until it finishes.

Older projects and loaders may also need this step. If your board still
doesn't appear, try these checks.

- Try a cable that carries data and plug it directly into the computer.
- Run `weirdo info` and double-tap **RESET** if prompted. Look for
  `Diretta USB loader v1`.
  If you haven't created a project yet, use `weirdo --board diretta info`.
- With several boards connected, run `weirdo ports`. Choose the path
  for `diretta` or `diretta boot` with `weirdo --port PORT run`.
  If the path changes on reset, use the new loader path.
- For an older Rust project without Embassy, check `[env.prototype]` in `weird.toml`.
  With a current SDK and the standard Diretta board definition, remove
  the old `boot` line to use USB for both commands. If the project has an
  older bundled SDK, create a new project and copy your Rust code and
  circuits into it. Keep one `usb0` core and call `board::init()` at startup
  for automatic uploads.

If the loader is missing or was overwritten, see
[Restoring the USB loader](https://github.com/weirdparts/weirdo/blob/main/docs/reference/boards/diretta.md#restoring-the-usb-loader).
