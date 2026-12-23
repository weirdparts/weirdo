# Weirdware IDE and docs · UX review

December 22, 2026

The biggest risk for a first-time board owner was taking the wrong next step. The docs suggested installing a toolchain before trying anything. The IDE asked people to choose a runtime before they knew what would happen. After a build, a checksum told them more about the firmware than what to do with it.

The revised path is **recognize your board → try an example → change one thing → build → decide whether to upload**. Someone returning to work can open a saved project immediately.

## Four perspectives

I used published UX principles for a walkthrough of the live sites and the local builds. These are my observations. The four practitioners below did not participate or endorse the work.

- **[Steve Krug](https://sensible.com/about/)** wrote *Don’t Make Me Think* and spent more than 25 years consulting on usability for clients including Apple and NPR. His work on scanning and obvious choices guided the test of whether a visitor could find a first action by reading headings and controls alone.
- **[Sarah Winters](https://contentdesign.london/about)** founded Content Design London and helped establish content design at the UK Government Digital Service. I used her emphasis on user needs to separate trying a prepared lesson, editing a starter and following the full local project.
- **[Jakob Nielsen](https://www.nngroup.com/people/jakob-nielsen/)** co-founded Nielsen Norman Group and holds a doctorate in human–computer interaction. I applied his [usability heuristics](https://www.nngroup.com/articles/ten-usability-heuristics/) to visibility of system state, error prevention and recovery.
- **[Shawn Lawton Henry](https://www.w3.org/People/Shawn/bios)** directs the W3C Web Accessibility Initiative and wrote *Just Ask*. I used her work on accessibility to examine keyboard-only navigation, narrow viewports, focus, status messages and the limits of automated testing.

## Findings and changes

| Priority | Task and friction | Change in the local build |
| --- | --- | --- |
| High | Recognize the board. A name alone is difficult to match to a board marked LOGICA V1. | The homepage shows Chiare, Diretta and Aria with their actual layouts and a task each. Chiare explains the alternate marking before the first step. Custom hardware has its own link. |
| High | Make a first change. A working browser example led straight to installation instructions. | The homepage, header and install guide offer the browser IDE. The guides distinguish prepared lessons from editable starters and terminal projects. Chiare gives the exact variable and values for changing the blink speed. |
| High | Understand what will run. The Diretta FPGA lesson and the Arduino starter both blink D2, but the timing comes from different places. | The FPGA instructions keep the circuit and terminal workflow together. The separate Arduino example explains how the processor sets the timing. Aria stays on identification and pin lookup. |
| High | Avoid an accidental write. Disabled buttons and a verified binary left the next step unclear. | The editor explains that Build leaves the device alone. The result distinguishes a temporary run, a flash review and a browser that cannot program the target. Existing device checks and confirmations remain in place. |
| High | Recover when the picker looks wrong. The WCH name can appear only briefly and may look unrelated to Chiare. | The normal path explains when to select the WCH device. A disclosure shows BOOT recovery and the exact QinHeng wording. Without Web Serial, that help opens automatically. |
| High | Work on a narrow screen. Removing the activity bar also removed direct access to settings, source control, assistant pairing and the command palette. | Opening the sidebar reveals the same tool rail as desktop. Keyboard focus moves into it. Escape returns focus to the toggle. The console controls fit at 320 CSS pixels. |
| Medium | Identify the right draft. Repeated starter links produced identically named projects. A local draft could be mistaken for a folder save. | Recent projects show board, runtime, location and local save time. One-click starters receive distinct default names. Pending folder changes are marked. The editor displays the saved destination and keeps the folder save action available. |
| Medium | Choose among seven starters. Language names did little to explain the program. | Each row names a concrete behavior from the actual source. New programmers have an Arduino recommendation. Existing projects have direct folder and GitHub entry points. |
| Medium | Switch contexts without losing orientation. Returning home could leave the old project title. Active views relied on styling. | The home page restores its title and theme. Panel buttons expose their selected state. Save, build and error messages have accessible semantics. |

## What to preserve

- A board guide should remain useful without a device, and trying a lesson should be possible before installing the CLI.
- Selecting a starter should only open a draft. Connecting, building and programming must remain distinct actions.
- Keep explicit commit and push, per-action assistant approvals and the ability to revoke access. These are appropriate places to ask for a decision.
- Keep command shortcuts and the terminal for experienced users. The common path should be usable without knowing a command.

## Verification and limits

- Checked the production builds locally in Chrome. Checked nine docs pages at 320, 390, 800, 940 and 1280 CSS pixels for page overflow and access to the IDE link. Reviewed representative screenshots, including the IDE in dark mode.
- Opened all seven distinct starter paths from the generated docs in the local IDE. Checked each resulting board and runtime. Checked the Chiare guide with WebUSB only, Web Serial only and neither API.
- Added repeatable browser tests for sidebar focus, narrow layouts, returning to drafts, repeated starter links and building without device APIs. The device tests use simulated connections. No physical board was flashed.
- This was a heuristic review and automated testing. It does not establish accessibility conformance or measure real users’ success rates.

## Questions for the next usability session

1. Give a first-time owner a Chiare and ask them to make D1 blink twice as fast. Watch whether they choose the prepared lesson or editor, and where they look for the WCH device.
2. Give a Diretta owner a program they want to keep. Ask them to try the FPGA example temporarily. Before they proceed, ask what they expect after reset.
3. Ask a returning developer to find yesterday’s edit, save it to a folder, then explain what is on disk, in the browser and on GitHub. A GitHub label indicates a linked project. It cannot establish that all edits have been pushed.
4. Repeat project selection, build and recovery with keyboard and screen-reader users. Include a canceled browser picker and a disconnected board. Record any lost focus and missing announcements.

For each task, record the first action, the first point where help was needed, whether the user recovered independently and whether their prediction matched the outcome. Start with the first mistaken action that could lose work.
