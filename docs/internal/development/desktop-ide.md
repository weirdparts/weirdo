# Weirdo

Proposed first release. Ship macOS, Linux and Windows together. On a clean
computer with the network disconnected, a new user can install the app, pick
Chiare, edit Blink, build, upload and see serial output. Opening Terminal in
that project and typing `weirdo build` uses the same files, CLI and tools.
No account, developer tools, separate CLI install or shell setup required.

## Engineering preview

See [local build and test instructions](../../../app/README.md#desktop-app).
The [desktop CI matrix](../../../.github/workflows/desktop.yml) runs a disposable
Chiare Rust project on each runner. A green build alone cannot qualify USB or
a signed installation.

| Check | Evidence and remaining work |
| --- | --- |
| macOS arm64 | Unsigned app built Chiare and Diretta Rust projects, opened Monaco and Ghostty, staged and unstaged files and checked local MCP permissions. The shell found the bundled CLI in the new project. Intel and clean-machine installs still need testing. |
| Windows x64 | Cross-compiled the desktop host, CLI and stdio adapter. Managed Rust uses the GNU host with the official MinGW component. Verify on Windows, including WebView2 and ConPTY. Arduino, MicroPython and the AG32 tool releases still need Windows ports. |
| Linux | Ubuntu ARM64 under Xvfb passed the Chiare Rust workbench test twice, including a repeat with Cargo offline. Checked shell directory and bundled CLI, Git staging, MCP access and five native tests. Check x86-64, installers and USB permissions. |
| Tool distribution | All seven Apple silicon starters built from an empty store with offline sync, Cargo offline and a final locked sync. The pack includes verified tool archives and a separate Cargo seed. The Diretta Verilog tutorial circuit also built offline. Check first use without developer tools, third-party notices and corresponding source before signing. Git currently comes from the host. |
| Chiare USB | The macOS desktop app entered WCH ISP at 1200 baud, programmed and verified Rust firmware, reopened the monitor and received an echo. Installed the rebuilt tutorial on the assigned ID. Checked both blink speeds and steady off and on after a USB port power cycle. |
| Diretta USB | The desktop controls switched the preview firmware to Diretta Boot and verified a 6,100-byte Rust program and 99,944-byte circuit in RAM. The CLI refused a competing monitor. All 262,144 flash bytes matched the backup before the loader upgrade. After installation, two identical full reads confirmed the new loader, USB circuit, echo application and original FPGA circuit. |
| Device selection | Tested a mixed pair on macOS. Simulated ambiguous devices, port renumbering, disappearing ports and incorrect product names. Repeat with two physical boards of one model, cable removal, manual recovery, Windows and Linux. |
| Distribution | Signing, update and rollback tests, clean offline installation and USB qualification on each host remain open. Desktop GitHub sign-in and repository creation are deferred. |

### USB identity and runtime coverage

Diretta's application and resident loader share a PID. Product strings
distinguish the modes, and the loader must answer the protocol handshake.
The native tools also accept named preview devices on `1209:0001`. Browser
pickers request only the selected production ID. To migrate a preview
Diretta for browser use, its resident loader also needs updating. On the
test board, the 4,136-byte echo program changed only in its VID and PID.
The Tigard remained attached during the USB port power cycle. Repeat with
only USB-C connected before signing off on cold boot.

| Board and runtime | Firmware identity | Evidence and next check |
| --- | --- | --- |
| Chiare Rust | `16d0:1600` | Physical desktop flash, verification, monitor reconnect and echo. The ROM still uses `1a86:55e0`. |
| Chiare Arduino | `16d0:1600` | Programmed and verified the tutorial in WCH ISP. The USB console acknowledged all five LED commands. |
| Chiare Embassy | `16d0:1600` | Offline build passed. Repeat the earlier physical upload on the assigned ID. |
| Chiare MicroPython | Unavailable | No desktop starter. |
| Diretta Rust | `16d0:1601` | Verified the production loader over SWD, persistent USB flash, 1200-baud reentry, RAM execution and 1,024-byte echo after reset and USB port cycling. Repeat physical button recovery. |
| Diretta Arduino, Embassy and MicroPython | `16d0:1601` | Rebuilt tutorial images. Verify serial and recovery with the new loader for each runtime. |
| Aria | `16d0:1602` reserved | CH572 identification only. No hardware available. No runtime, erase or upload enabled. |
| Custom boards | Project configuration | Built Rust projects derived from Chiare and Diretta and a D121BAV project. D121 uses the ROM SRAM path. No custom hardware tested. |

## What opening the app feels like

Use the [existing workbench](../../../app/README.md). Keep the welcome page,
board images, runtime picker, Monaco editor, tabs, search, command palette,
pinouts, themes, shortcuts and resizable panels. Use native menus and folder
pickers. Show setup progress, build failures and connection help inline.

- **New project** creates a real folder immediately. Default to a managed
  local projects directory and offer a different parent inline. Reveal the
  folder in Finder, Explorer or the Linux file manager at any time.
- **Open folder** edits in place. Watch for terminal and Git changes. Reload
  clean files, offer a diff for conflicting edits and journal unsaved buffers
  locally for crash recovery. Keep generated output out of normal search.
- **Source Control** uses local Git and the computer's existing credentials.
  Desktop GitHub account integration is outside this preview.
- **Build** saves changed buffers after checking disk versions. A conflict
  stops the build. Output shows the equivalent CLI invocation, progress and
  exit status. Problems opens source locations. Rebuild before upload if
  inputs changed. Show RAM versus persistent flash and the selected device.
- **Terminal** starts in the project folder. **Serial** is a separate board
  console with baud selection, reconnect, timestamps and log export.
  Hiding either panel preserves its session.

Browser ZIP exports and ordinary Weirdo folders open directly. Preserve
unrecognized files, lockfiles and vendored SDKs. A desktop project may use
full Cargo, build scripts, additional libraries, custom board definitions and
native FPGA synthesis. Explain browser limitations when exporting. Browser
drafts stay in their original origin until explicitly exported or synced.

## Published packages

[Weirdo 0.1.1](https://github.com/weirdparts/weirdo/releases/tag/v0.1.1) ships
notarized ZIPs containing Weirdo.app for Apple silicon and Intel, Debian
packages for x64 and ARM64, and an unsigned Windows x64 installer. All five
targets use signed updates. Windows native builds cover Chiare Rust and
Embassy. The browser covers the other starters on Windows.

## Packaging and test goals

These architectures and OS baselines are proposed test targets. Every OS
participates in the first working build and every release candidate.

| Host | Installer | First checks on a clean machine |
| --- | --- | --- |
| macOS 13+, Apple silicon and Intel | Signed, notarized DMG per architecture | Launch from Finder without Xcode or Homebrew. Check bundled executables, USB reconnect and shell startup. |
| Linux glibc, x86-64 and ARM64 | AppImage per architecture, plus Debian packages | Build on the [oldest supported base](https://v2.tauri.app/distribute/appimage/), initially Debian 12. Test WebKitGTK, AppImage launch without FUSE, udev, serial permissions and Wayland/X11. |
| Windows 11 x64 | Signed NSIS installer with [offline WebView2](https://v2.tauri.app/distribute/windows-installer/) | Standard user without WSL, Visual Studio, Git Bash, Python or Developer Mode. Test PowerShell, COM ports, WinUSB and locked files during updates. |

Test all seven existing starters on each host. Chiare supports Arduino, Rust
and Embassy. Diretta adds MicroPython. Preserve Diretta Rust's RAM default
and explicit flash option. Also build a custom D121 fixture and a Diretta
Verilog project with the native tools. Keep Aria at read-only identification
until the CLI supports programming it. Follow the [runtime support checks](runtime-support.md)
for any changes to build or upload behavior.

## One UI with two implementations

Keep React, Vite, Tailwind, TanStack Router and Query in `app/`. Put a Tauri 2
host in `app/src-tauri/` with its own Cargo workspace so building the CLI
doesn't require GUI libraries. Resolve a typed platform module at build time.
Move browser-only imports behind its web entry. Desktop loads local assets
and skips the service worker, Wasm compilers and offline download UI. Keep
browser builds fully local and independently tested.

| Workbench operation | Web today | Desktop implementation |
| --- | --- | --- |
| Project storage and editor buffers | IndexedDB, browser folder handles | Rust file service, native watcher, atomic saves and local recovery database |
| Templates, config and board support | Packaged starters and browser CLI | Bundled CLI project inspection, capabilities and `weirdo init` |
| Build, run, flash and diagnose | Compiler workers and browser transport | Rust task manager running the bundled CLI with explicit arguments |
| Devices and monitor | Web Serial and WebUSB | Native CLI enumeration, upload and serial sessions |
| Terminal | Ghostty renderer and browser command interpreter | Same renderer attached to a native pseudoterminal |
| GitHub and assistants | Worker session and paired tab | Local Git checkout, system-browser login and scoped desktop pairing |

Start with the imports in [Studio](../../../app/src/Studio.tsx),
[workspace](../../../app/src/workspace.ts), [build](../../../app/src/build.ts)
and [Terminal](../../../app/src/Terminal.tsx). Split browser file restrictions
from editor state. Load desktop files on demand so a large repository never
has to cross the webview boundary as a single object.

### CLI and terminal

Package the real `weirdo` as a [Tauri sidecar](https://v2.tauri.app/develop/sidecar/)
for each target. The Rust host resolves its absolute path. Add a versioned
machine-readable output option to the same CLI for project inspection, device
lists, diagnostics, progress, artifacts and final status. Keep ordinary
terminal output unchanged. Give each task an ID and stream bounded output
over [Tauri channels](https://v2.tauri.app/develop/calling-frontend/). Cancel
the entire build process tree. Handle flash interruption through CLI recovery
states and never retry a write automatically.

Use [portable-pty](https://docs.rs/portable-pty/latest/portable_pty/) with
Unix PTYs and [Windows ConPTY](https://learn.microsoft.com/en-us/windows/console/pseudoconsoles).
Start the user's shell, defaulting to PowerShell on Windows. Prepend bundled
tools to the session PATH and share the IDE's tool store. Verify resolution
after shell startup and flag any user override. Leave global profiles alone.
Offer an explicit command to install a CLI launcher for other terminals.

Feed terminal input, paste and resize directly to the PTY. Let the shell own
history, completion, pipes, redirects, signals and job control. Support tabs,
splits, shell profiles, scrollback search, selection, Unicode, colors, mouse
reporting and full-screen programs. Test interactive prompts, Ctrl+C,
bracketed paste, rapid output, alternate screen and child cleanup on all
three webviews. Keep device output out of the shell input path.

### Offline payload

Generate one signed, host-specific [resource bundle](https://v2.tauri.app/develop/resources/)
from the [managed toolchain manifests](../../../crates/weirdo/src/toolchain/).
Deduplicate by SHA-256 across release pins. The three current Apple silicon
manifests resolve to 17 distinct archives totaling 312.4 MiB compressed.
This measurement excludes the desktop shell, Git, Cargo dependencies and
installer overhead. Measure download, installed and peak build sizes per host.

1. Bundle the CLI with its SDK, Rust/Cargo and both RISC-V targets, LLVM,
   Zig, newlib, Arduino tools, Python, Make, MicroPython, the WCH helper,
   AG32 fabric with Yosys, OpenOCD and a working Git distribution. Include
   all locked starter, build-script, helper and runtime dependencies from a
   clean curated source cache. Retain the WCH helper as a separate process.
2. Teach the CLI's [archive resolver](../../../crates/weirdo/src/toolchain/archive.rs)
   to check verified app resources after its local store and before network
   access. Install lazily under the existing store lock. Keep signed resources
   read-only. Support offline repair after cache pruning. Reject mismatched
   digests and unsupported pins. Never copy a developer's entire home cache.
3. Test first launch, sync, build, upload and rebuild with empty caches and
   denied network access. Additional dependencies or older pins may require
   an explicit download. Name the missing package and offer a retry.
4. Ship notices, required corresponding sources and a component inventory.
   Verify signed updates and partial-download recovery. Preserve projects,
   previous working tools and existing project pins across upgrades.

### Windows qualification

The x64 IDE and its CLI run on Windows without WSL. The CLI installs
[pinned Rust and MinGW components](../../../crates/weirdo/src/toolchain/windows/rust-1.95.0.toml)
and [native build tools](../../../crates/weirdo/src/toolchain/windows/build.toml)
into the shared store. Arduino uses the Windows Arduino CLI and its built-in
helpers. The generated recipes invoke Zig's Clang driver and LLVM programs
directly. They require no shell wrappers or developer-mode symlinks.

Diretta uses a Windows build of ag32-fabric with the device database, Yosys
and ABC. The first build downloads the pinned OSS CAD Suite archive. Only
the synthesis tools, their data, licenses and DLLs are extracted. The
[Windows tools packer](../../../scripts/release/windows-tools.py) also
includes the RISC-V VM archive from the matching compiler pack. Each
MicroPython project supplies its own frozen source tables. The normal
Rust runtime links the VM, modules and packed circuit. No browser or hosted
compiler runs during a Windows build.

| Target and boot | Rust | Embassy | Arduino | MicroPython | Project checks | Recovery |
| --- | --- | --- | --- | --- | --- | --- |
| Chiare, flash | Previously tested | Previously tested | Windows CI pending | Unsupported by chip | Clean store, locked sync | USB startup unchanged |
| Diretta, RAM | Windows CI pending | Not applicable | Not applicable | Not applicable | Default circuit and the Verilog guide | Reset exits RAM |
| Diretta, flash | Recheck explicit flash | Windows CI pending | Windows CI pending | Windows CI pending | Managed toolchain and image validation | Existing resident loader and USB startup unchanged |
| Aria | Unsupported | Unsupported | Unsupported | Unsupported | Identification only | Unchanged |
| D121 | Unchanged | Unchanged | Unsupported on Windows | Unsupported on Windows | Outside these starter checks | Unchanged |

Keep native compilation, installation, and physical USB verification
separate. Test the WCH ROM and CDC serial independently on Windows. Never
replace a working serial driver automatically.

### Hardware, accounts and trust

Use one device lock shared by the CLI and IDE. Pause the owning monitor for
uploads and restore it after re-enumeration. Match the selected board using
available serial, physical path and protocol checks. Ask again on ambiguity.
Test two identical boards, mixed boards, a busy port, unplug, loader timeout,
1200-baud reset and manual recovery. Keep USB IDs in board configuration and
test fixtures. Test the assigned IDs with production loaders before shipping.

Keep native [capabilities](https://v2.tauri.app/security/capabilities/) scoped
to the packaged workbench. External links and sign-in open in the system
browser. Untrusted projects open for browsing without executing tasks,
hooks, language servers or shell startup code. Explain trust once inline
before execution. A real terminal has the user's OS privileges.

Use a one-time, short-lived browser handoff bound to the requesting app
session for GitHub login. Store secrets in the OS credential store. Never
embed Worker secrets or put tokens in Git URLs. Reuse the existing MCP scopes
for reading, builds, proposed edits, serial and upload review. Add local stdio
pairing for external assistants. Pair per project, expire access, and keep
arbitrary terminal input outside those scopes.

## Implementation order and exit criteria

1. **Prove the difficult paths on all three OSes.** Produce an installable
   Tauri window with Monaco, one live terminal and the real CLI. In clean
   offline environments build Chiare Arduino and Diretta Rust, then Diretta
   MicroPython and a Verilog circuit. Verify actual USB upload, automatic
   reset and serial on each OS. Record failures by host.
2. **Share the workbench.** Add platform interfaces incrementally. Open,
   modify, recover and reopen the same project via desktop, browser export
   and CLI. Keep the existing browser suite green throughout.
3. **Complete daily development.** Run all seven starters through buttons and
   terminal. Compare firmware against the same native CLI and locked inputs.
   Test Problems navigation, device contention, full terminal behavior,
   GitHub sign-in and local commits, push, and MCP permission boundaries.
4. **Qualify the installers together.** Repeat from clean offline machines
   using signed artifacts. Test install, upgrade, rollback and uninstall
   without losing projects. Publish per-host sizes, checksums, notices,
   hardware results and known limits. Hold the release if any OS lacks
   the supported build, terminal or USB workflow.
