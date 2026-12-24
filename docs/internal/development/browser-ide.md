# Weirdo for the browser

**Product and engineering proposal · app.weirdware.net**

**Implementation status, 2026-12-22.** The [local IDE](../../../app/README.md)
builds Arduino, Rust and Embassy projects offline for Chiare and Diretta.
Diretta also runs MicroPython and supports persistent Rust. See the
[hardware results](validation/browser-cli.md). Firmware uses bundled FPGA
circuits or [your own Verilog](../../../app/README.md#run-the-browser-app-locally),
built in the tab. The [Worker](../../../app/README.md#configure-github-on-cloudflare)
uses Hono, Better Auth and D1 for GitHub accounts and editor settings. Scalar
serves the API reference at `/api/docs`. MCP runs in a Durable Object at
`/mcp` on the IDE origin with a one-hour tab token. These services have
been tested locally with a simulated GitHub provider. The remaining
sections describe the target product, including capabilities still in development.

Someone following the Chiare tutorial should be able to open the actual sketch,
change how fast D1 blinks, program the board over USB and read its reply, all
in one tab. Tomorrow they can reopen their edits, save a folder, or commit
just the change they want to GitHub. The same project should build with
Weirdo on a development machine.

[Workspace](#workspace) · [Architecture](#app-architecture) ·
[Saving and GitHub](#saving-recovery-and-github) ·
[Browser builds](#weirdo-inside-the-browser) ·
[Boards](#programming-every-board) · [MCP](#external-control-through-mcp) ·
[Delivery plan](#delivery-order-and-release-gates)

## Product decisions

- **Build entirely in the browser.** No companion process, remote compiler,
  hosted language server or fallback that sends a project away. Download
  versioned tools and dependencies. Compile, link, route FPGA designs, check
  images and talk to the board on the user's machine.
- **Start without an account.** New projects live in this browser by default.
  Opening a folder and opening a GitHub repository are equal choices. A GitHub
  project keeps its uncommitted changes here too.
- **One USB workflow.** The user chooses a board and an action. Weirdo selects
  WebUSB or Web Serial as appropriate. Only the open tab controls hardware.
- **External assistants via MCP.** The user can pair Codex with one workspace.
  No built-in chatbot or assistant account required. Pairing and GitHub are
  independent, optional online features. Both can transmit files when authorized.
- **Ordinary Weirdo projects.** Keep `weird.toml`, board files, source and lockfiles
  portable. A browser workspace ID, panel layout or GitHub account never becomes
  a build input.

The [IDE](../../../app/README.md) builds edited Arduino projects offline for
Chiare and Diretta. It also links frozen-source MicroPython firmware for
Diretta. The browser also compiles Rust and Embassy starter projects on
both boards with a fixed set of HAL bindings. The exported SDK supports
the full desktop build.
The browser uses [Weirdo Web](../../../web/README.md) for uploads
and serial. The separate [lesson generator](../../../web/tutorial/build.py)
still prepares tutorial images ahead of time. See the
[browser CLI validation record](validation/browser-cli.md) for current limits.

The [workbench review](browser-workbench.md) covers current navigation,
keyboard controls and which operations interrupt editing.

## What people see

### Home

Show **New project**, **Open folder** and **Open from GitHub** above recent
projects. Each recent entry shows the board, where files live, the last local
save time, uncommitted changes and whether its tools are available offline.
Include **Import ZIP** and **Export ZIP** for moving work between computers.

**New project** asks for a board, runtime, example and project name. Default to
the board's first tutorial. Show a photo or render with its LED and buttons
marked, a one-sentence explanation of the runtime, and the download size before
installing tools. **Save in a folder** is available at creation. An existing
folder opens in place. Never scaffold over existing files.

Add **Open in Weirdo** to the tutorials. A link such as
`/new?board=diretta&example=blink&runtime=rust` opens a versioned copy of
the lesson source with the relevant line highlighted. Repeat visits offer
to resume the edited copy or start fresh. Links can preselect known templates.
They cannot trigger a permission prompt, an upload, a commit or assistant access.
The docs and app have separate origins. Transfer the public lesson ID and
version only. Expect a new device picker in the IDE even after a tutorial
successfully programmed the board.

### Workspace

```text
  Project / blink     Diretta ▾   Rust · prototype ▾    Build   Run in RAM   Flash…   Connect
  ──────────────────────────────────────────────────────────────────────────────────────────
  Files  Search  Git  │  weird.toml       main.rs    +          │ Board
  ├─ src              │                                         │ [Diretta pinout]
  │  └─ main.rs       │  [env.prototype.fabric.cores.led]       │ D2 · IO18 · led.out
  ├─ Cargo.toml       │  core = "blink"                         │ USB · usb0
  └─ weird.toml   M   │  pins = { out = "IO18" }                │ Memory and FPGA use
                      │  params = { hz = 2 }                     │ Recovery instructions
  ────────────────────┴─────────────────────────────────────────┴───────────────────────────
  Problems    Build    Terminal    Serial    REPL
  Build succeeded · Ready to try in RAM
  ──────────────────────────────────────────────────────────────────────────────────────────
  Saved in browser     main · 1 changed file     Tools ready offline       MCP off
```

The layout illustrates a GitHub project. Hide branch controls for a scratch
project and hide REPL unless the runtime offers one. Give beginners a single
recommended action. Describe **Run in RAM** as temporary until reset and
**Flash** as replacing the saved program. Keep **Save** about files. Pin the
last build and last successful upload separately so edits never look deployed.

- **Editing.** Tabs, splits, quick open, file tree operations, breadcrumbs,
  outline, project search and replace with preview, multi-cursor, folding,
  snippets, undo, formatting, keyboard shortcuts and a command palette.
  Preserve cursor and scroll position per file. Include keyboard-only flows,
  screen reader labels, resizable panels and high contrast.
- **Code intelligence.** Diagnostics link to exact ranges. Provide completion,
  hover, definition, references, rename and quick fixes using local workers.
  Start with compiler diagnostics, board-aware TOML and SDK symbols. Qualify
  semantic services for Rust and Embassy, Arduino C++, MicroPython and Verilog
  separately. Load only the active languages. Label limited support accurately.
- **Board and libraries.** Map pins to their owners, highlight conflicts in
  the board render and jump to the corresponding configuration. For Diretta
  show fabric cores, Verilog sources, utilization, route failures and timing.
  Preview dependency additions, removals and lockfile changes. Show memory
  limits and why a runtime, pin or upload action is unavailable.
- **Iteration.** Cancel a build, inspect warnings, download the ELF, map and
  checked upload bundle, and compare sizes with the last successful build.
  Save reusable serial commands and run example smoke checks after upload.
  Source-level debugging works on Diretta over its USB port. Other boards need a
  separately qualified debug transport.

## App architecture

Use a **Vite, React and TypeScript** single-page app in a proposed `app/`
package beside `web/`. The docs and IDE import the same device library.
Keep the small tutorial download independent of the IDE and compilers.

| Layer | Responsibility |
| --- | --- |
| [Tailwind CSS](https://tailwindcss.com/docs/installation/using-vite) | Use `@tailwindcss/vite` and shared color, spacing, focus and type tokens. Feed the same theme into Monaco and Ghostty. Self-host fonts. |
| [TanStack Router](https://tanstack.com/router/latest/docs/framework/react/installation/with-vite) | Typed, lazy routes for `/`, `/new`, `/open/github`, `/w/$workspaceId` and `/settings`. Validate search parameters. Keep the workspace mounted while panels change. |
| [TanStack Query](https://tanstack.com/query/latest/docs/framework/react/guides/important-defaults) | Cache online reads such as repository lists, refs, releases and package indexes. Scope keys by account and repository. Invalidate on commit and purge on sign-out. Never drive writes, device operations or builds from refetches or retries. |
| [Monaco](https://github.com/microsoft/monaco-editor) | One model per canonical workspace URI shared across editor views. Use the diff editor for reviews. Register language providers explicitly. |
| Workspace service | Own file bytes, revisions, staging, recovery and change notifications. React subscribes to small snapshots. All edits go through this service, including MCP and terminal edits. |
| Rust/Wasm workers | Reuse Weirdo for configuration, build plans, image validation and protocol encoding. Give each compiler a disposable worker and a private filesystem snapshot. |
| Browser device service | Own browser pickers, port locks, reset, identification, progress, cancellation and reconnect. Keep handles out of UI state and workers running project code. |

[Rune](https://github.com/anomalyco/rune/blob/dev/WEB.md) is appealing for a
Rust desktop app. Its experimental web renderer draws into a canvas. Monaco
and the terminal need DOM elements with native focus, text input and selection.
React lets one layout own those elements, shortcuts, popovers and accessibility.
Keep the build and board logic in Rust so a future native UI can share it.

### What crosses the network

| Action | Data leaving the computer |
| --- | --- |
| Install or update | Requests for public, versioned app assets, tools and packages. A dependency request can reveal its name and version. |
| Open a local project, edit, build, flash or monitor with tools installed | None required. Offer **Work offline** to suspend update checks, downloads, GitHub and MCP without losing local work. |
| Open or refresh a GitHub project | Repository, ref and path requests through the GitHub service. Local edits stay in the browser. |
| Commit to GitHub | Destination, expected parent, message and reviewed file changes through the GitHub service. |
| Pair an assistant | Approved requests and results, potentially including unpublished source and serial data, through the MCP relay to the client. |

Serve the IDE as static assets. Keep GitHub and MCP services independently
deployable. A failure of either must leave local projects usable. Use a
restrictive content security policy, exclude third-party scripts and serve
untrusted file previews in a sandbox without access to the app origin.
Treat clipboard, USB and serial as privileged capabilities. Follow the
[OWASP browser security guidance](https://cheatsheetseries.owasp.org/cheatsheets/HTML5_Security_Cheat_Sheet.html)
for storage and cross-origin messaging.

### Ghostty terminal

Use [Coder's ghostty-web](https://github.com/coder/ghostty-web) with a pinned,
self-hosted Ghostty VT Wasm build. The terminal renders bytes. Give each tab
a distinct producer and a clear label.

| Tab | Input and output |
| --- | --- |
| Terminal | A browser command interpreter with history, completion, paths, `ls`, `cd`, `cat`, `help` and supported `weirdo` commands. No host shell or implicit access beyond the workspace. |
| Build | Read-only tool output and clickable diagnostic locations, grouped by build. |
| Serial | Raw or line mode, baud and line-ending controls, timestamps, text or hex, search, pause, clear and export. Default to 115200 for the starters. |
| REPL | MicroPython prompt on the same serial connection, carriage return, Ctrl-C interrupt and Ctrl-D soft reset. |

Bound scrollback and batch rendering. Signal dropped bytes. Disable terminal-driven
clipboard writes and automatic navigation. Releasing the monitor for upload
must stop its reader before the loader takes the port. Restore it only when the
same application can be identified or the user selects it again.

## Saving, recovery and GitHub

| Start with | Where Save writes | What survives closing the tab |
| --- | --- | --- |
| New project or ZIP | Browser storage | Project files, history and workspace layout in this browser profile |
| Open folder | Selected directory after a conflict check | Ordinary files on disk, plus local recovery drafts for pending edits |
| Open from GitHub | Browser working copy | Base commit, working files, staged changes and draft message on this device. Only **Commit to GitHub** updates a branch |

**Save a copy** exports a normal Weirdo project with board files, dotfiles and
locks, excluding credentials, internal metadata, caches and build products.
**Publish to GitHub** previews the files and lets the user choose a repository
and branch. Support an empty repository through a separate first-commit flow.
Opening a folder containing `.git` leaves that directory alone. Offer an explicit
handoff to a GitHub working copy after checking its base and reviewing the diff.
Never silently manage the user's local Git index or remote.

### Local durability

1. Each edit gets a monotonically increasing workspace revision. Journal changed
   bytes, path operations, base hashes and staging state in an IndexedDB
   transaction within 500 ms of idle and at least every two seconds during
   continuous typing. Flush on Save, snapshot and navigation. Show **Saving**
   until the transaction completes. Keep the last acknowledged revision recoverable.
2. Put large immutable blobs and tool packs in the
   [origin private file system](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system).
   Close and verify new blobs before publishing their references in IndexedDB.
   After a crash replay the journal over the last complete checkpoint. Collect
   orphan blobs only after checking references from drafts, builds and history.
3. Request [persistent storage](https://developer.mozilla.org/en-US/docs/Web/API/StorageManager/persist)
   and report quota. Evict rebuildable caches first. On write failure retain the
   buffer, show **Unsaved** and offer export immediately. Explain that clearing
   site data or losing the browser profile can destroy unpublished work.
4. Use [Web Locks](https://developer.mozilla.org/en-US/docs/Web/API/Web_Locks_API)
   for a single writer per workspace. A second tab can view or request takeover.
   Resolve identical directory handles to the same workspace. Recheck revisions
   when resuming a suspended tab. Keep branch drafts separate by account,
   repository ID, ref and project root.
5. For [folder access](https://developer.chrome.com/docs/capabilities/web-apis/file-system-access),
   request a handle from a click, remember it locally and recheck permission on
   reopen. Default to explicit Save for disk writes. Re-read before overwriting.
   If disk and draft both changed, show base, disk and draft with a merge editor.
   Keep the previous bytes through read-back verification. External programs
   can race a save. Preserve the draft on revoked access, partial saves and
   external deletions.
   Without folder support offer import and export with clear labels.

### GitHub flow

Use a GitHub App installed for [selected repositories](https://docs.github.com/en/apps/using-github-apps/installing-a-github-app-from-a-third-party).
A small authentication service handles the [user authorization exchange](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app).
Keep secrets and tokens server-side. Use an HTTPS session cookie with HttpOnly,
Secure and SameSite, OAuth state and CSRF protection. Request contents access
for authorized repositories. Make pull request access optional. Proxy only
the required GitHub operations, check repository access per call, and disable
request-body logging and caching for private content.

- Open a branch at a known commit. Select the project root if several
  `weird.toml` files exist. Cache the selected tree and exact base bytes for
  offline work. Preserve binary bytes and line endings. Flag symlinks, submodules,
  LFS pointers and unsupported file modes before editing or building them.
- Show changed, new, deleted and renamed files with side-by-side diffs. Stage
  files or hunks independently of later edits. Respect ignore rules and flag
  likely secrets before publication. Preview the exact destination and content.
- **Commit to GitHub** creates one remote commit from the staged snapshot using
  [`createCommitOnBranch` with `expectedHeadOid`](https://docs.github.com/en/graphql/reference/commits).
  Advance the local base only after verifying success. Preserve unstaged edits
  and anything typed in flight. On a lost response reconcile the branch before
  offering a retry. Offline, save the draft and never publish on reconnect.
- If the branch advanced, fetch and perform a three-way merge. Ask for review
  again. Offer a new branch and pull request for protected branches. Never
  force-push. On sign-out clear online caches and offer to export or remove
  local copies. Warn that browser storage on a shared profile is accessible to
  other users of that profile.

## Weirdo inside the browser

### Build contract

[weirdo-core](../../../crates/weirdo-core/src/) shares the Clap grammar,
PIOC compiler, library metadata and lockfile checks with the desktop CLI.
The Wasm entry point returns text or an operation for a browser adapter.
The IDE supplies the current project snapshot and owns the picker, worker
and device handles. [Differential fixtures](../../../app/test/cli.test.mjs)
compare native and browser behavior. The following contract also describes
planned support beyond the two fixed Arduino profiles.

```text
editor / terminal / MCP
         │
         ├─ snapshot(workspace, revision) → immutable project tree
         ├─ plan(tree, environment, action) → target, tools, inputs, limits
         ├─ build(plan) → diagnostics, sizes, ELF, checked bundle
         └─ requestUpload(bundle, selectedDevice) → review in the tab → verify
```

**Snapshot** includes unsaved editor contents, board configuration, resolved
dependencies and lockfiles. Canonicalize paths, reject traversal and ambiguous
case collisions, and exclude unrelated files. Never mount a live folder into
a compiler. **Plan** resolves the same defaults and constraints as the
[Weirdo CLI](../../reference/weirdo/cli.md). Expose `init`, `board`, `add`,
`remove`, `lock`, `sync`, `tree` and `build` through the command interpreter.
Route `info`, `run`, `flash` and `monitor` through the local device service.
Report unavailable commands with their missing prerequisite.

**Build** runs an explicit graph of Wasm tools with a bounded virtual filesystem
and allowlisted imports. Give project code no network, credentials, live disk,
USB or DOM access. Never evaluate project JavaScript or shell commands in the
app origin. Resolve dependencies separately from static, verified archives.
Show the package names and versions a download will reveal. Missing offline
dependencies produce a precise list. Support vendored dependencies for private
work. No build inputs in telemetry, requests, crash dumps or remote cache keys.

**Bundle** records schema version, tree digest, environment, board definition
digest, chip, runtime, boot mode, toolchain and SDK hashes, layout, route seed
where relevant, and ordered payload roles, lengths and digests. Validate again
before opening a loader. Reject incompatible modes and mixed builds. If the
project changes, show **Build out of date** and rebuild before programming the
current source. A failed build never falls back to an older image.

### Toolchain work and proof points

The existing `weirdo.wasm` handles device protocols. A compiler that runs in
Wasm must still emit machine code for the board. Each row needs a working
prototype before its action appears in the IDE.

| Track | Engineering work | Proof in a disconnected browser |
| --- | --- | --- |
| Rust | Host rustc with the LLVM RISC-V backend, matching target `core` and builtins, and an ELF linker. Start with pinned, precompiled SDK dependencies and the CLI's exact target flags. Port generated board and linker steps. | Change a value in a real `no_std` project. Inspect the target ELF, load it and observe the new value on serial. A Wasm output file fails this test. |
| Cargo and Embassy | Resolve locked crates and features. Separate host build scripts and procedural macros from target code. Run supported host steps in isolated Wasm or share equivalent generators with the CLI. Prove real task macros and the correct atomic instruction set. | Edit two async tasks, rebuild, check the ELF and observe both on the board. Reject an unsupported build script with its crate and reason. |
| Arduino | The current pack runs GCC C++ and GNU binutils in Wasm with pinned headers, core and linkable Rust runtime objects. Preserve [CH32 feature selection](../../../crates/weirdo/src/foreign/ch32.rs), startup, pin definitions and image limits. | Change the sketch, add a second source file and link a supported library. Verify a new serial reply and a second automatic upload. |
| Diretta FPGA | Port the pinned [Yosys, ABC and Tcl flow](../../../toolchains/yosys/build.sh) and [AGRV2K placement, routing and bitstream generation](../../../crates/weird-agrv2k/). Replace process spawning and native threads. Accept Verilog and board constraints. | Change blink frequency and then a user Verilog module. Produce a new circuit, verify its behavior and reject an impossible pin assignment. |
| Diretta MicroPython | The IDE freezes Python source and links a matching VM with the [packed circuit](../../../crates/weirdo/src/foreign/sketch.rs). Bytecode builds still need `mpy-cross`. | Change an imported Python module, flash the matched pair, cold boot and interrupt the running code at the REPL. |

[Rubrc](https://github.com/oligamiq/rubrc) demonstrates browser-hosted rustc
but lists target, dependency and macro limitations. [Clang in Wasm](https://github.com/binji/wasm-clang)
and [YoWASP Yosys](https://github.com/YoWASP/yosys) are starting points for
experiments. None establishes compatibility with this SDK. Test the hardest
Rust link and macro cases first. If direct porting stalls, benchmark an
in-browser emulated toolchain against the same tests. Keep unsupported features
explicit. A prebuilt lesson remains useful as **Try example**, never as the
result of **Build**.

### Downloads and offline use

Ship a small versioned app shell and install tool packs per board and runtime
on demand. Show transfer size, storage needed, version and progress. Verify a
signed release manifest and each content digest, retain the last working set,
and activate updates atomically between jobs. Pin active builds and device
sessions across service worker updates. **Prepare for offline use** downloads
the editor, workers, fonts, documentation, locked libraries and tools and
checks the whole set before showing **Ready offline**.

Serve over HTTPS. Self-host workers, Wasm and fonts. If a tool uses threads,
serve the [cross-origin isolation headers](https://developer.mozilla.org/en-US/docs/Web/API/Window/crossOriginIsolated)
and test OAuth with a top-level redirect and restored workspace. Prefer a
single-worker fallback when possible. Measure cold download, peak memory,
warm rebuild and cancellation on a reference laptop before setting pack budgets.

## Programming every board

Support is evaluated per board revision, runtime, load mode and browser/OS.
Generate the capability table from Weirdo's board definitions plus tested
browser adapters. Intersect it with installed tools, current browser APIs and
the connected loader. Show the missing prerequisite beside a disabled action.
Start with desktop Chrome and Edge. Test macOS, Windows and Linux independently.
Keep editing, export and supported local builds available without USB APIs.

| Board | Target experience | Evidence and remaining work |
| --- | --- | --- |
| Chiare, including LOGICA V1 | Arduino, Rust and Embassy flash. USB serial monitor. No RAM run or MicroPython. | [The Arduino lesson worked in Chrome](validation/chiare-web.md). The [shared preset](validation/chiare-catalog.md) configures D1, BOOT and USB. Qualify the new images for all three runtimes. |
| Diretta | Rust in RAM or flash. Embassy, Arduino and MicroPython in flash. FPGA configuration, serial and Python REPL. | [Runtime tests](validation/diretta-runtimes.md) cover the loader and native builds. [Arduino ran from editable browser source](validation/diretta-browser-compiler.md) with a serial test bridge. The [MicroPython CPU test](validation/browser-cli.md#execute-the-browser-built-python-image) covers edited modules. Qualify hardware startup and the remaining browser runtimes. |
| Aria V1 | First milestone is editable blink on PA11, verified USB programming, cold boot and repeatable recovery. Add serial and Bluetooth examples as the hardware permits. | [CH572D currently lacks Weirdo build and upload support](../../src/content/docs/boards/aria.mdx). Establish the boot protocol and USB interface on hardware, then implement target, memory map, startup, HAL, template, image checks and browser adapter. If factory USB is insufficient, qualify a preinstalled loader before promising cable-only use. |
| Custom boards | Import `boards/custom.toml`, validate wiring and show the exact available actions. | Qualify additional CH32 packages separately. Custom AG32 SWD and D121 ROM UART need their own adapters and recovery tests. A matching chip alone never enables a branded board's uploader. |

Follow the [bring-up playbook](board-bringup-playbook.md) and
[runtime checks](runtime-support.md). Aria is required for an **all Weirdware
boards** release. Custom configurations get a published compatibility matrix.

### Device transaction

1. Prepare and validate the complete bundle before a timed loader session.
   Acquire a single upload lock across tabs. Pause serial. A user click opens
   the [Web Serial](https://developer.chrome.com/docs/capabilities/serial) or
   [WebUSB](https://developer.chrome.com/docs/capabilities/build-for-webusb)
   chooser directly. If a second permission is needed, show the next button.
2. Use the selected application port's 1200-baud reset when supported.
   Chiare and Diretta share development USB IDs. Never infer the board from
   those IDs, probe every port or silently switch after re-enumeration.
   Validate the loader reply, chip and UID where available. For indistinguishable
   hardware require the user to identify the physical target.
3. Bind the confirmation to the exact device session, board, build digest and
   mode. State what will be replaced and whether backup is possible. A new
   device, changed source or expired session invalidates the approval. For
   temporary runs identify the interruption to the current program.
4. Report erase, write, verify and restart separately. Allow cancellation before
   erase. During writes follow the adapter's safe stopping rules. Distinguish
   **Verified**, **Verified, reset needed**, **Failed** and **Outcome unknown**.
   Release resources on every exit. Never automatically retry a flash write
   or report success from a disconnect. Show actionable recovery and let the
   user explicitly start another attempt.

**Chiare.** Open the WCH WebUSB picker while requesting reset. Explain that
Chrome may display “Unknown device from QinHeng Electronics”. The measured
first-command window was about ten seconds. Identify promptly, then review
replacement on the open session. Recheck identity before erase. Refuse protected
chips. USB cannot back up the old program. Offer **Use BOOT** for first use
or missed resets. Select the running application separately for serial.

**Diretta.** Prefer Web Serial for the USB CDC loader. Use WebUSB only where
the OS allows claiming the interface. Offer **Diretta Boot** selection after
a port change and double-tap RESET as recovery. Preserve the installed loader.
Keep the program and circuit paired. For MicroPython the first slot contains
startup and packed logic and the second contains the VM. Rebuild frozen files
when they change. Never offer a writable on-board filesystem for this port.

## External control through MCP

**Connect assistant** pairs one active workspace with an external client such
as [Codex](https://developers.openai.com/codex/mcp/). No local bridge installation.
Use a proposed `https://mcp.weirdware.net/mcp` endpoint with
[Streamable HTTP](https://modelcontextprotocol.io/specification/latest/basic/transports)
and [MCP authorization](https://modelcontextprotocol.io/specification/latest/basic/authorization).
The open tab makes an outbound authenticated WebSocket connection. The service
routes authorized calls to that tab. Tools execute in the browser. The service
has no filesystem, compiler, device connection or background workspace.

1. The assistant authenticates in the browser. Show the client, requesting
   identity, workspace, requested permissions and expiry. Pair with a short-lived,
   single-use challenge. A workspace URL alone grants nothing.
2. Start with read-only access to selected paths. Make editing, building,
   reading serial and requesting hardware actions separate grants. Explain
   that approved file contents, patches, diagnostics and serial output pass
   through the relay to the external assistant. Keep payloads out of service
   logs and persistent queues. **Disconnect** revokes the grant immediately.
3. Validate client, origin, token audience, workspace, revision and scope per
   request. Use distinct credentials for MCP and GitHub. Apply [MCP security
   guidance](https://modelcontextprotocol.io/specification/latest/basic/security_best_practices).
   Treat repository text, terminal output and device responses as untrusted.
   Show a local activity log. End grants on tab close, workspace change,
   sign-out or timeout. Reject stale or replayed requests.

| Proposed tools | Behavior |
| --- | --- |
| `workspace.list`, `workspace.read`, `workspace.search`, `workspace.diff` | Return scoped, bounded results with a revision. Exclude secrets, ignored files and unrelated directories by default. |
| `workspace.apply_patch` | Require a base revision. Show a diff and allow undo. Apply to the working copy. Disk writes remain a separate Save. |
| `weirdo.capabilities`, `weirdo.build`, `weirdo.diagnostics`, `job.status`, `job.cancel` | Use the same plan as the UI. Long work returns a job ID. A build grant alone cannot open hardware or fetch new dependencies without approval. |
| `board.status`, `serial.read` | Report the selected board and an explicitly shared, bounded serial window. Exclude unique identifiers by default. |
| `board.request_run`, `board.request_flash`, `serial.request_write`, `github.request_commit` | Create a visible pending action. Return a request ID and wait for the user to review the exact effect in the IDE. Only the tab can authorize it. |

No raw shell, arbitrary URL fetch, token access, unrestricted path access or
approval tool. If the tab is absent, return `workspace_offline` immediately.
Network loss cancels pending approvals. A device transaction already authorized
and underway remains under local control.

**Acceptance scenario.** Ask Codex to change D1 to two blinks per second. It
reads the sketch, proposes a patch, builds locally and requests a flash. The
user reviews the changed lines and confirms in the IDE. Codex can read the
result through the approved serial window. Closing the tab ends access.

## Delivery order and release gates

| Stage | Demonstration required to advance |
| --- | --- |
| 0. Feasibility | Run a Wasm-hosted RISC-V Rust link and a real Embassy macro test. Independently prove Clang plus the CH32 runtime and a Diretta synthesis and route. Record exact tool versions, license and redistribution review, downloads, RAM and timings. Begin Aria USB investigation now. |
| 1. First complete workflow | From the Chiare tutorial open the Vite IDE, edit Arduino, build offline, flash over WebUSB and read serial. Reload after a forced tab close and recover edits. Repeat from a selected folder with no GitHub login. |
| 2. Everyday IDE | Ship language tools, Ghostty sessions, library management, offline installation, local history and GitHub review. Demonstrate conflict recovery and a commit containing only staged edits. |
| 3. Hardware coverage | Complete Chiare Rust and Embassy, all Diretta modes including custom Verilog and MicroPython, and Aria's qualified USB workflow. Publish test records per board, runtime, OS and browser, with explicit limits for custom boards. |
| 4. Assistant access | Pair Codex, run the acceptance scenario, deny a flash, revoke access mid-session and prove no stale request can act later. |

### Tests that block release

- With tools installed, disable networking, reload, change source to a unique
  serial message, build, program and observe it. Repeat on every supported
  runtime with an appropriate observable result. Inspect network traffic with
  GitHub and MCP off. No source or build artifacts may go over the network.
- Run CLI and web fixtures for valid and invalid configs, target instructions,
  memory bounds, images and diagnostics. Compare bytes for deterministic
  steps and measured behavior for variable FPGA placements.
- Simulate quota exhaustion, revoked folder access, external changes, two tabs,
  a crash during checkpoint, offline edits, a moved GitHub branch, an expired
  token and an ambiguous commit response. Preserve every acknowledged edit.
- Exercise real browser pickers, wrong board, two boards sharing IDs, abandoned
  chooser, missing CDC access, interrupted transfers and manual recovery.
  After a cold boot, prove a RAM run left the saved app intact and a flash
  started the new app. Repeat the next upload with normal automatic reset.
- Test keyboard navigation, assistive technology, large logs, cancellation,
  worker crashes and app upgrades during a session. Verify that untrusted
  source, device text and MCP requests cannot trigger privileged operations.

**First engineering deliverable.** A small Vite test page that compiles an
edited Weirdo project with networking disabled and reports the exact build
steps, resource use and target ELF checks. Use that evidence to choose the
compiler packaging strategy before expanding the workbench.
