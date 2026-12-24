import Dialog from './Dialog'
import { mac, shortcut } from './keys'
import type { Command } from './QuickOpen'

const editing: [string, string][] = [
  ['Find', 'Mod+F'],
  ['Go to definition', 'F12'],
  ['Trigger suggestions', 'Ctrl+Space'],
  ['Toggle line comment', 'Mod+/'],
  ['Select next match', 'Mod+D'],
  ['Move line up', 'Alt+↑'],
  ['Move line down', 'Alt+↓'],
  ['Copy line down', 'Shift+Alt+↓'],
  ['Undo', 'Mod+Z'],
]
const explorer: [string, string][] = [
  ['Rename selected file', 'F2'],
  ['Delete selected file', mac ? 'Mod+⌫' : 'Delete'],
  ['Open the file menu', 'Shift+F10'],
]

export default function Shortcuts({ commands, close }: { commands: Command[]; close: () => void }) {
  const groups = new Map<string, [string, string][]>()
  for (const { label, keys } of commands) {
    if (!keys) continue
    const [, group, name] = label.match(/^(\w+): (.*)$/) ?? [null, 'Go', label]
    if (!groups.has(group)) groups.set(group, [])
    groups.get(group)!.push([name, keys])
  }
  groups.set('Editor', [...editing.map(([name, keys]): [string, string] => [name, shortcut(keys)])])
  groups.set('Explorer', [
    ...explorer.map(([name, keys]): [string, string] => [name, shortcut(keys)]),
  ])
  return (
    <Dialog title="Keyboard shortcuts" close={close} wide>
      <div className="shortcut-groups">
        {[...groups].map(([group, rows]) => (
          <section key={group}>
            <h3>{group}</h3>
            <dl>
              {rows.map(([name, keys]) => (
                <div key={name}>
                  <dt>{name}</dt>
                  <dd>
                    <kbd>{keys}</kbd>
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  )
}
