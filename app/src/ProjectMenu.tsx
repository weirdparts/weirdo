import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  Check,
  ChevronDown,
  Download,
  Folder,
  FolderOpen,
  HardDrive,
  House,
  Monitor,
  Pencil,
  Plus,
  Save,
} from 'lucide-react'
import { DesktopLink, desktopAvailable, supportedOnWindows } from './DesktopLink'
import { desktop } from './desktop/bridge'
import { resolveBoard, runtimes, starterBoards, type Target } from './boards'
import { changed, recent, type Workspace } from './workspace'
import { shortcut } from './keys'

export default function ProjectMenu({
  ws,
  busy,
  create,
  openFolder,
  save,
  rename,
  reveal,
  exportProject,
  welcome,
  go,
}: {
  ws: Workspace
  busy: boolean
  create: (target: Target) => void
  openFolder?: () => void
  save?: () => void
  rename: () => void
  reveal: () => void
  exportProject: () => void
  welcome: () => void
  go: (ws: Workspace) => void
}) {
  const [all, setAll] = useState(false)
  const projects = useQuery({ queryKey: ['projects'], queryFn: recent, retry: false })
  const { target, runtime } = ws.profile
  const list = projects.data ?? []
  return (
    <div className="menu">
      {starterBoards.map((b) => (
        <button key={b.id} onClick={() => create(b.id)}>
          <Plus /> New {b.name} project
        </button>
      ))}
      {openFolder && (
        <button onClick={openFolder}>
          <FolderOpen /> Open folder
        </button>
      )}
      <button disabled={busy} onClick={welcome}>
        <House /> Welcome
      </button>
      <h3>This project</h3>
      {save && (
        <button onClick={save}>
          <Save /> {desktop ? 'Save' : ws.folder ? 'Save to folder' : 'Save in new folder'}
          {(desktop || ws.folder) && <kbd aria-hidden="true">{shortcut('Mod+S')}</kbd>}
        </button>
      )}
      {desktop ? (
        <button onClick={reveal}>
          <Folder /> Reveal project folder
        </button>
      ) : (
        <button onClick={rename}>
          <Pencil /> Rename project
        </button>
      )}
      <button onClick={exportProject}>
        <Download /> Export ZIP
      </button>
      {desktopAvailable && (
        <details className="desktop-transfer">
          <summary>
            <Monitor size={16} /> Continue on desktop <ChevronDown size={14} />
          </summary>
          <div>
            <DesktopLink />
            {!supportedOnWindows(target, runtime) && (
              <p>
                On Windows, keep building this project in the browser. The desktop app can build it
                on macOS or Linux.
              </p>
            )}
            {ws.folder ? (
              <p>
                {changed(ws) && (
                  <>
                    First select <strong>Save to folder</strong>.{' '}
                  </>
                )}
                In the Weirdo desktop app, select <strong>Open folder</strong> and choose{' '}
                {ws.folder.name}.
              </p>
            ) : (
              <p>
                Select <strong>Export ZIP</strong> above, then <strong>Import project ZIP</strong>{' '}
                in the Weirdo desktop app. Your browser draft stays here.
              </p>
            )}
          </div>
        </details>
      )}
      <h3>Recent projects</h3>
      {list.slice(0, all ? list.length : 8).map((p) => {
        const board = resolveBoard(p)
        return (
          <button key={p.id} onClick={() => go(p)} title={p.native?.root}>
            {p.id === ws.id ? <Check /> : <Folder />}
            {p.name}
            <small>
              {board.name} · {runtimes[board.runtime].label} {p.folder && <HardDrive />}
            </small>
          </button>
        )
      })}
      {list.length > 8 && !all && (
        <button onClick={() => setAll(true)}>Show all {list.length} projects</button>
      )}
    </div>
  )
}
