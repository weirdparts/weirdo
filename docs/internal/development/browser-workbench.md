# Browser IDE usability review

The unit of work here is an edit, a build and a check on the board. We want
the person doing that loop to keep their place, see which board will change
and recover easily from a wrong click. The reference was VS Code’s
[workbench and preview tabs](https://code.visualstudio.com/docs/editing/getting-started/userinterface),
[file navigation](https://code.visualstudio.com/docs/editing/editingevolved),
[search](https://code.visualstudio.com/docs/editing/codebasics),
[layout controls](https://code.visualstudio.com/docs/configure/custom-layout)
and [integrated terminal](https://code.visualstudio.com/docs/terminal/basics).

## Findings and changes

| Task | Friction in the previous IDE | Decision |
| --- | --- | --- |
| Add a helper | A dialog covered the code while asking for a filename. | Put an editable filename under `src`. Show errors at that row. Enter creates the file and Escape cancels. |
| Try another runtime | Board choice lived in the menu, runtime choice in a blocking form. Checking the old source meant starting over. | Give the setup form a tab with both choices. Keep its name and selections while browsing the current project. Hide the panel during setup and restore it on return. |
| Read through a project | Every click opened a permanent tab. Nested library paths were flattened. | Follow the actual folder hierarchy. Reuse one italic preview tab until a double-click or edit keeps it open. Preserve the order and selection of open files per project in the current browser tab. |
| Find a file or action | Frequent commands required finding the right toolbar or opening the terminal. | Use one keyboard-driven picker with file, command and line modes. Escape restores focus. Keep clickable entry points for browser-reserved keys. |
| Follow a symbol through the source | The editor could find text in one file. | Group text matches by path in the sidebar. Select the matching range on click. Search the editable workspace and its visible configuration, excluding the bundled SDK archive. Stop at 500 matches. |
| Fix a failed build | Diagnostics were only available through the Problems panel. | Show counts in Explorer and the status bar. Use F8 and Shift+F8 to navigate errors and reveal the line even if the panel was maximized. |
| Move between code, output and serial | The fixed lower panel competed with the editor for room. | Resize with the divider or arrow keys, double-click to reset, maximize or hide. Keep the terminal mounted so hiding it preserves the prompt, history and running command. |
| Tell a local edit from a disk save | A single global save message left it unclear which files were different. | Mark changed folder files in tabs and Explorer. Retain draft autosave, explicit disk saves and conflict checks. |

## When to interrupt

For routine work, use a tree row, tab, panel or dismissible menu. The project
menu and Quick Open leave the rest of the IDE clickable. Browser permissions
for folders, files, serial and USB remain browser-owned. Programming still
requires an explicit review in Serial. A terminal erase still requires the
verified loader, the command flag and separate confirmation. Switching tabs
must never start an upload.

## Boundaries and further work

The search pane matches text. It has no compiler index for symbol references
or refactoring. A single editor group owns the Monaco models. Split views,
cross-file replacement, and renaming or deleting files on disk would need
additional handling of view state, undo and external changes. Keyboard
shortcuts depend on which events the browser delivers. The palette and
toolbar provide alternatives.

The [offline Chrome suite](../../../app/test/browser.test.mjs) exercises
project creation, tab previews and reordering, keyboard navigation, search,
terminal focus, resizing, narrow screens and disk conflicts. Its USB and
serial devices are simulations. See the [IDE guide](../../../app/README.md)
for commands and setup.
