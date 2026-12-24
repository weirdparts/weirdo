import { DesktopLink, desktopAvailable, supportedOnWindows } from './DesktopLink'
import Updates from './desktop/Updates'
import { desktop, command, openDocs, menuActions, type BoardInfo } from './desktop/bridge'
import { desktopProject, refreshDesktop, DiskConflict } from './workspace'
import { request } from './api'
import { ColorModeSelect, modeNames, useColorMode } from './ColorMode'
import { colorModes, type ColorMode } from '../colorMode'
import { useMemo, useEffect, useLayoutEffect, useRef, useState, lazy, Suspense } from 'react'
import Assistant from './Assistant'
import { synthesize } from './synthesize'
import { packs } from './packs'
import { useNavigate } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import {
  BookOpen,
  GitBranch,
  Bot,
  Settings,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  CodeXml,
  Download,
  Files,
  Folder,
  FolderOpen,
  HardDrive,
  LoaderCircle,
  LockKeyhole,
  Monitor,
  PanelLeft,
  PanelBottom,
  Search as SearchIcon,
  SquareChevronRight,
  FolderPlus,
  CircleX,
  Play,
  Plus,
  Save,
  Square,
  SquareTerminal,
  Trash2,
  Usb,
  X,
} from 'lucide-react'
import { validateConfig, type ImageRequest } from './cli'
import { Compiler, diagnose, type Build, type Diagnostic } from './build'
import {
  changed,
  checkpoints,
  entry,
  create,
  download,
  exportZip,
  recent,
  saveFolder,
  store,
  validFile,
  readOnly,
  isConfig,
  type Files as ProjectFiles,
  type Workspace,
} from './workspace'
import { starterBoards, available, resolveBoard, runtimes, type Target } from './boards'
import Pinout from './Pinout'
import { symbols } from './symbols'
import Explorer, { FileIcon, dirty, nameOf } from './Explorer'
import NewProject, { type Starter } from './NewProject'
import QuickOpen, { mod, type Command, type Location } from './QuickOpen'
import Search from './Search'
import Splitter from './Splitter'
import { useEditors } from './useEditors'
import Device, { canProgram, type DeviceHandle } from './Device'
import type { Actions, ConsoleIO } from './shell'
const Git = lazy(() => import('./Git'))
const Editor = lazy(() => import('./Editor'))
const Conflict = lazy(() => import('./desktop/Conflict'))
const Shell = lazy(() => import('./Terminal'))
type Panel = 'Output' | 'Problems' | 'Terminal' | 'Serial'
const panels: Panel[] = ['Output', 'Problems', 'Terminal', 'Serial']
function savedStatus(ws: Workspace) {
  if (ws.native) return 'Saved to ' + ws.native.root
  return ws.folder && !changed(ws) ? 'Saved to ' + ws.folder.name : 'Saved in browser'
}

export default function Studio({ initial }: { initial: Workspace }) {
  const navigate = useNavigate()
  const [ws, setWs] = useState(initial)
  const native = ws.native?.board
  const custom = native && native.board !== ws.profile.target
  const board = useMemo(() => resolveBoard(ws), [ws.profile])
  const boardName = custom ? native.board : board.name
  const [config, setConfig] = useState(() => validateConfig(board, initial.files))
  const runtime = runtimes[board.runtime]
  const main = entry(board.runtime, ws.files)
  const hasCircuit = !desktop && Object.keys(ws.files).some((k) => k.endsWith('.v'))
  const synthesis = useRef<AbortController | undefined>(undefined)
  async function synth() {
    if (running || busy || !hasCircuit || board.id !== 'diretta') return
    const files = current.current.files
    const stop = (synthesis.current = new AbortController())
    setRunning(true)
    show('Output')
    setLines(['Synthesizing module top with Yosys. First use downloads the FPGA tools.'])
    try {
      const { text, cells } = await synthesize(files, stop.signal)
      if (files !== current.current.files) throw Error('Source changed. Synthesize again.')
      log(
        'Synthesized ' +
          cells +
          ' cells. Exported a LUT4 netlist. Use desktop Weirdo for placement, routing and programming.',
      )
      download('top.json', new TextEncoder().encode(text))
    } catch (e) {
      log('Synthesis stopped · ' + (e as Error).message)
    } finally {
      synthesis.current = undefined
      setRunning(false)
    }
  }
  const [starter, setStarter] = useState<Starter>()
  const [settingUp, setSettingUp] = useState(false)
  const [rename, setRename] = useState<string>()
  const [split, setSplit] = useState<string>()
  const [paired, setPaired] = useState(false)
  const [assistant, setAssistant] = useState(false)
  function assistants() {
    sidebar(false)
    setAssistant(true)
  }
  const [sourceControl, setSourceControl] = useState(location.hash === '#github')
  const [settingsMessage, setSettingsMessage] = useState('')
  const [syncing, setSyncing] = useState(false)
  async function syncSettings(save: boolean) {
    setSyncing(true)
    try {
      const value = await request<{ colorMode: ColorMode; font: number; binding: string } | null>(
        '/api/v1/preferences',
        save ? { colorMode: mode, font, binding } : undefined,
        save ? 'PUT' : 'GET',
      )
      if (!value) return setSettingsMessage('No settings saved to this account yet.')
      if (!save) {
        setFont(value.font)
        setMode(value.colorMode)
        setBinding(value.binding)
        localStorage.setItem('weirdo:font', String(value.font))
        localStorage.setItem('weirdo:build', value.binding)
      }
      setSettingsMessage(save ? 'Saved to your account.' : 'Applied account settings.')
    } catch (e) {
      setSettingsMessage((e as Error).message)
    } finally {
      setSyncing(false)
    }
  }
  const [settings, setSettings] = useState(false)
  const [font, setFont] = useState(() => Number(localStorage.getItem('weirdo:font')) || 14)
  const [binding, setBinding] = useState(() => localStorage.getItem('weirdo:build') || 'b')
  function preferences() {
    sidebar(false)
    setSettings(true)
  }
  const [showPins, setShowPins] = useState(false)
  const definitions = useMemo(() => symbols(ws.files), [ws.files])
  const [historyOpen, setHistoryOpen] = useState(false)
  const { mode, dark, setMode } = useColorMode()
  const [adding, setAdding] = useState(false)
  const dragging = useRef<string | undefined>(undefined)
  const [quick, setQuick] = useState<string>()
  const [search, setSearch] = useState(false)
  const [normalPanel, setNormalPanel] = useState(true)
  const [setupPanel, setSetupPanel] = useState(false)
  const panelOpen = settingUp ? setupPanel : normalPanel
  const setPanelOpen = settingUp ? setSetupPanel : setNormalPanel
  const editor = useRef<{ focus: () => void }>(null)
  const [focus, setFocus] = useState<'editor' | 'project' | 'search' | 'explorer' | 'restore'>()
  useLayoutEffect(() => {
    if (!focus) return
    if (focus === 'search') searchPane.current?.querySelector('input')?.select()
    else if (focus === 'explorer')
      (
        document.querySelector<HTMLElement>('.tree .chosen') ??
        document.querySelector<HTMLElement>('.tree button')
      )?.focus()
    else if (focus === 'project')
      document.querySelector<HTMLInputElement>('.new-project input')?.select()
    else if (focus === 'restore' && previousFocus.current?.isConnected)
      previousFocus.current.focus()
    else editor.current?.focus()
    setFocus(undefined)
  }, [focus])
  const previousFocus = useRef<HTMLElement | null>(null)

  const menuRoot = useRef<HTMLDivElement>(null)
  const searchPane = useRef<HTMLDivElement>(null)
  const activeTab = useRef<HTMLDivElement>(null)
  useEffect(() => {
    document.title = ws.name + ' · ' + boardName + ' · Weirdo'
  }, [ws.name, boardName])
  const current = useRef(initial)
  const editors = useEditors(ws, main)
  const { path, tabs, preview } = editors
  const activeFile = settingUp || !tabs.length ? undefined : path
  useEffect(() => {
    activeTab.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [activeFile, settingUp, tabs])
  const [side, setSide] = useState(innerWidth > 760 || sourceControl)
  const sideToggle = useRef<HTMLButtonElement>(null)
  const activity = useRef<HTMLElement>(null)
  useLayoutEffect(() => {
    if (side && document.activeElement === sideToggle.current)
      (
        activity.current?.querySelector<HTMLButtonElement>('[aria-pressed=true]') ??
        activity.current?.querySelector('button')
      )?.focus()
  }, [side])
  function closeSidebar() {
    setSide(false)
    sideToggle.current?.focus()
  }
  const [panel, setPanel] = useState<Panel>('Output')
  const [expanded, setExpanded] = useState(false)
  const [terminalFocus, setTerminalFocus] = useState(0)
  const [started, setStarted] = useState(false)
  const [status, setStatus] = useState(() => savedStatus(initial))
  const [error, setError] = useState('')
  const [cursor, setCursor] = useState('Ln 1, Col 1')
  const [lines, setLines] = useState<string[]>([])
  const [result, setResult] = useState<Build>()
  const ram =
    result?.ram ??
    (native
      ? ['ag32-usb-sram', 'd121-rom-sram'].includes(native.boot)
      : board.id === 'diretta' && board.runtime === 'rust' && !config.rustFlash)
  const capacity = ram ? 8 : board.flashKiB
  const compiled = useRef<Workspace['files'] | undefined>(undefined)
  const [running, setRunning] = useState(false)
  const [busy, setBusy] = useState(false)
  const [jump, setJump] = useState<Location>()
  const [compilerErrors, setCompilerErrors] = useState<Diagnostic[]>([])
  const problems = useMemo(
    () => (desktop ? compilerErrors : [...config.diagnostics, ...compilerErrors]),
    [config, compilerErrors],
  )
  const [menu, setMenu] = useState(false)
  const [compiler] = useState(() => new Compiler())
  const [installing, setInstalling] = useState(false)
  const [offline, setOffline] = useState(false)
  const last = useRef(Promise.resolve())
  const saveError = useRef(false)
  const device = useRef<DeviceHandle>(null)
  const output = useRef<HTMLDivElement>(null)
  const projects = useQuery({
    queryKey: ['projects'],
    queryFn: recent,
    enabled: menu,
    retry: false,
  })
  const live = () => compiled.current === current.current.files
  function persist(next: Workspace) {
    const updated = { ...next, saved: Date.now(), revision: current.current.revision + 1 }
    current.current = updated
    setWs(updated)
    setStatus('Saving…')
    last.current = last.current
      .then(() => store(updated))
      .then(() => {
        if (updated === current.current) {
          saveError.current = false
          setStatus(savedStatus(updated))
        }
      })
      .catch((e) => {
        saveError.current = true
        if (updated.native && updated === current.current) {
          current.current = {
            ...updated,
            recovery: true,
            baseline: e instanceof DiskConflict ? e.base : updated.baseline,
          }
          setWs(current.current)
        }
        setStatus('Unsaved')
        setError(String(e))
      })
  }
  function edit(file: string, text: string) {
    update({ [file]: text })
  }
  function update(changes: ProjectFiles, remove: string[] = [], force = false) {
    const files = { ...current.current.files, ...changes }
    for (const file of remove) {
      if (!file.startsWith('src/') || file === main) throw Error('Keep the project entry point.')
      delete files[file]
    }
    if (preview && Object.hasOwn(changes, preview)) editors.pin(preview)
    for (const path of Object.keys(changes)) {
      if (path.endsWith('.v') && board.id !== 'diretta')
        throw Error('Create a Diretta project to edit Verilog.')
      if (!desktop && !validFile(board.runtime, path))
        throw Error('Unsupported project path: ' + path)
    }
    if (
      !desktop &&
      (Object.keys(files).length > 256 ||
        Object.keys(files).filter((k) => k.startsWith('src/')).length > 64)
    )
      throw Error('Limit of 64 source files and 256 project files.')
    if (new Set(Object.keys(files).map((k) => k.toLowerCase())).size !== Object.keys(files).length)
      throw Error('Project filenames must differ by more than case.')
    const paths = [...Object.keys(changes), ...remove]
    if (
      paths.some(
        (path) => isConfig(path) || path === 'weird.lock' || path.endsWith('/library.properties'),
      )
    ) {
      setConfig(validateConfig(board, files))
      setLines([])
    }
    if (compiled.current) log('Source changed. Rebuild to program this version.')
    setResult(undefined)
    setCompilerErrors([])
    compiled.current = undefined
    for (const file of remove) {
      if (tabs.includes(file)) editors.close(file)
      if (split === file) setSplit(undefined)
    }
    persist({
      ...current.current,
      files,
      history: checkpoints(current.current, force || remove.length > 0 || paths.length > 1),
    })
  }
  function focusEditor() {
    if (settingUp) document.querySelector<HTMLInputElement>('.new-project input')?.focus()
    else editor.current?.focus()
  }
  function open(file: string, asPreview = false) {
    if (current.current.native && Object.hasOwn(current.current.native.deferred, file)) {
      void attempt(async () => {
        const text = await command<string>('source_file', { id: ws.id, name: file })
        await last.current
        const w = current.current
        if (saveError.current || w.recovery || !w.native || !Object.hasOwn(w.native.deferred, file))
          return
        const files = { ...w.files, [file]: text }
        const deferred = { ...w.native.deferred }
        delete deferred[file]
        persist({
          ...w,
          files,
          baseline: files,
          native: { ...w.native, deferred },
        })
        editors.select(file, asPreview)
        setSettingUp(false)
        setExpanded(false)
        setFocus('editor')
      })
      return
    }
    if (!Object.hasOwn(current.current.files, file)) return
    setSettingUp(false)
    setExpanded(false)
    editors.select(file, asPreview)
    if (innerWidth <= 760) setSide(false)
    setFocus('editor')
  }
  function jumpTo(location: Location) {
    open(location.path, true)
    setJump({ ...location })
  }
  function close(file: string) {
    editors.close(file)
    if (tabs.length === 1 && starter) setSettingUp(true)
    else if (file === path && !settingUp) setFocus('editor')
  }
  function neighbor(direction: number) {
    if (!tabs.length) return
    const next = tabs[(tabs.indexOf(path) + direction + tabs.length) % tabs.length]
    open(next, true)
  }
  function closeSetup() {
    setStarter(undefined)
    setSettingUp(false)
    if (tabs.length) setFocus('editor')
  }
  function show(p: Panel) {
    setPanelOpen(true)
    setPanel(p)
    if (p === 'Terminal') {
      setStarted(true)
      setTerminalFocus((n) => n + 1)
    }
    if (innerWidth <= 760) setSide(false)
  }
  function togglePanel() {
    if (panelOpen) setFocus(settingUp ? 'project' : 'editor')
    setPanelOpen(!panelOpen)
  }
  function sidebar(find: boolean) {
    setSide(true)
    setHistoryOpen(false)
    setShowPins(false)
    setSettings(false)
    setAssistant(false)
    setSourceControl(false)
    setSearch(find)
    setFocus(find ? 'search' : 'explorer')
  }
  function log(line: string) {
    setLines((old) => [...old.slice(-499), line])
  }
  async function build(io?: ConsoleIO, prepareOnly = false, external?: ImageRequest) {
    if (running || busy) return
    if (!io && settingUp) return
    const snapshot = current.current
    const files = snapshot.files
    const issues = desktop ? [] : validateConfig(resolveBoard(snapshot), files).diagnostics
    if (issues.length) {
      if (io) io.print(issues[0].message)
      else show('Problems')
      return
    }
    if (!io) show('Output')
    const cancel = () => compiler.cancel()
    io?.signal.addEventListener('abort', cancel)
    function report(line: string) {
      log(line)
      io?.print(line)
    }
    setRunning(true)
    setLines([])

    const errors: Diagnostic[] = []
    try {
      if (desktop) await ready()
      if (prepareOnly) {
        await compiler.prepare(snapshot, report)
        report(boardName + ' browser compiler ready.')
        return
      }
      setResult(undefined)
      compiled.current = undefined
      setCompilerErrors([])
      const artifact = await compiler.build(
        snapshot,
        (line) => {
          errors.push(...diagnose(line))
          report(line)
        },
        external,
      )
      if (files !== current.current.files) {
        report('Source changed during build. Build again.')
        return
      }
      let accepted = files
      if (desktop) {
        const after = await refreshDesktop(snapshot)
        if (files !== current.current.files)
          throw Error('Source changed during build. Rebuild before uploading.')
        if (after) {
          const delta = [...new Set([...Object.keys(after.files), ...Object.keys(files)])].filter(
            (p) => files[p] !== after.files[p],
          )
          persist(after)
          if (
            JSON.stringify(after.native?.deferred) !== JSON.stringify(snapshot.native?.deferred) ||
            delta.some((p) => p !== 'Cargo.lock' && p !== 'weird.lock') ||
            !delta.length
          )
            throw Error(
              'Project changed during build. Rebuild before uploading. ' + delta.join(', '),
            )
          report('Updated ' + delta.join(', '))
          accepted = after.files
        }
      }
      compiled.current = accepted
      setResult(artifact)
      report(
        '✓ Verified ' +
          artifact.image.byteLength.toLocaleString('en-US') +
          ' bytes · ' +
          artifact.ms +
          ' ms · SHA-256 ' +
          artifact.sha256.slice(0, 12) +
          (artifact.target === 'diretta' && artifact.packed
            ? ' · VM SHA-256 ' + artifact.fabricHash.slice(0, 12)
            : ''),
      )
      return artifact
    } catch (e) {
      report('Build stopped · ' + (e as Error).message)
      if (!prepareOnly && files === current.current.files) setCompilerErrors(errors)
    } finally {
      io?.signal.removeEventListener('abort', cancel)
      setRunning(false)
    }
  }
  async function attempt(fn: () => Promise<void>) {
    setMenu(false)
    setError('')
    try {
      await fn()
    } catch (e) {
      if ((e as Error).name !== 'AbortError') setError((e as Error).message)
    }
  }
  async function go(project: Workspace) {
    await last.current
    if (saveError.current) throw Error('Export your unsaved draft before switching projects.')
    if (project.id !== ws.id) await navigate({ to: '/w/$id', params: { id: project.id } })
  }
  async function ready() {
    await last.current
    if (saveError.current || current.current.recovery)
      throw Error('Resolve pending disk changes first.')
    if (desktop) {
      const snapshot = current.current
      if (await refreshDesktop(snapshot))
        throw Error('Files changed on disk. Refresh before building.')
      const board = await command<BoardInfo>('inspect_project', { id: snapshot.id })
      if (snapshot !== current.current) throw Error('The project changed. Try again.')
      if (JSON.stringify(board) !== JSON.stringify(snapshot.native?.board))
        throw Error(
          'The board configuration changed. Reopen the folder before building or uploading.',
        )
    }
  }
  useEffect(() => {
    if (!desktop || ws.recovery) return
    let disposed = false
    async function refresh() {
      const old = current.current
      if (running || busy || saveError.current || status === 'Saving…') return
      try {
        const next = await refreshDesktop(old)
        if (disposed || !next || old !== current.current) return
        compiled.current = undefined
        setResult(undefined)
        setConfig(validateConfig(resolveBoard(next), next.files))
        persist(next)
      } catch (e) {
        if (!disposed) setError(String(e))
      }
    }
    const timer = setInterval(refresh, 1800)
    return () => {
      disposed = true
      clearInterval(timer)
    }
  }, [busy, running, status, ws.recovery])
  async function folder() {
    if (desktop) {
      await go(await desktopProject({}))
      return
    }
    const dir = await window.showDirectoryPicker()
    await last.current
    const opened = await create(dir.name, dir)
    if (opened.id === ws.id && opened.revision !== current.current.revision) location.reload()
    else await go(opened)
  }
  async function save() {
    if (desktop) {
      await ready()
      return
    }
    if (saveError.current)
      throw Error('Export the draft before saving over changes from another tab.')
    const snapshot = current.current
    const dir = snapshot.folder ?? (await window.showDirectoryPicker({ mode: 'readwrite' }))
    await saveFolder(snapshot, dir)
    persist({ ...current.current, folder: dir, baseline: snapshot.files })
    log('Saved to ' + dir.name)
  }
  function newProject(target: Target = board.id, selection: Starter['runtime'] = 'arduino') {
    setMenu(false)
    const id = starterBoards.find((b) => b.id === target)?.id ?? starterBoards[0].id
    const choices = available(id)
    setStarter({ target: id, runtime: choices.includes(selection) ? selection : choices[0] })
    setSettingUp(true)
    if (innerWidth <= 760) setSide(false)
    setExpanded(false)
    setSetupPanel(false)
    setFocus('project')
  }
  const canManage = !!activeFile && activeFile.startsWith('src/') && path !== main
  function moveFile(file: string, to: string) {
    if (file === to) return
    if (file === main) throw Error('Keep the project entry point.')
    if (!Object.hasOwn(ws.files, file) || !validFile(board.runtime, to) || !to.startsWith('src/'))
      throw Error('Invalid source path.')
    if (Object.keys(ws.files).some((k) => k.toLowerCase() === to.toLowerCase()))
      throw Error('That filename already exists.')
    update({ [to]: ws.files[file] }, [file])
    open(to)
  }
  function newFile() {
    setRename(undefined)
    setHistoryOpen(false)
    setShowPins(false)
    setSettings(false)
    setAssistant(false)
    setSourceControl(false)
    setMenu(false)
    setSide(true)
    setSearch(false)
    setAdding(true)
  }
  function createFile(name: string) {
    const file = (name.startsWith('libraries/') ? '' : 'src/') + name
    if (rename) {
      moveFile(rename, file)
      setAdding(false)
      setRename(undefined)
      return
    }
    if (Object.keys(ws.files).some((p) => p.toLowerCase() === file.toLowerCase()))
      throw Error('That filename already exists.')
    if (!validFile(board.runtime, file)) throw Error('Use a name such as ' + runtime.example + '.')
    edit(file, '')
    setAdding(false)
    open(file)
  }
  const actions: Actions = {
    workspace: ws,
    update,
    // A shell command reveals the file without moving the prompt into Monaco.
    open(file) {
      setSettingUp(false)
      setNormalPanel(true)
      setExpanded(false)
      editors.select(file)
      setTerminalFocus((n) => n + 1)
    },
    async create(name, target, selection, persistent, chooseParent) {
      if (running || busy) throw Error('Finish the current operation first.')
      await go(
        await create(name, undefined, target, selection, persistent, undefined, chooseParent),
      )
    },
    async build(io, action, external) {
      if (running || busy) throw Error('Finish the current operation first.')
      if (action !== 'flash') {
        await build(io, action === 'sync')
        return
      }
      const image =
        result && !external && !result.imported && live()
          ? result
          : await build(io, false, external)
      if (!image || !live() || io.signal.aborted) return
      io.print('Review the upload in Serial. No changes until you confirm.')
      device.current?.review()
    },
    async device(io, operation) {
      if (!device.current || busy || running) throw Error('Finish the current operation first.')
      await device.current.command(io, operation)
    },
  }
  const folderAccess = desktop || typeof window.showDirectoryPicker === 'function'
  function picker(initial = '') {
    if (quick === undefined) previousFocus.current = document.activeElement as HTMLElement
    setMenu(false)
    setQuick(initial)
  }
  function closePicker(restore: boolean) {
    setQuick(undefined)
    if (restore) setFocus('restore')
  }
  function nextProblem(direction: number) {
    if (!problems.length) return show('Problems')
    const i = problems.findIndex(
      (p) => p.path === jump?.path && p.line === jump.line && p.column === jump.column,
    )
    show('Problems')
    jumpTo(
      problems[
        i < 0
          ? direction > 0
            ? 0
            : problems.length - 1
          : (i + direction + problems.length) % problems.length
      ],
    )
  }
  const commands: Command[] = [
    {
      label: 'FPGA: Synthesize Verilog',
      disabled: board.id !== 'diretta' || !hasCircuit || running || busy,
      run: () => void synth(),
    },
    { label: 'Preferences: Open Settings', run: preferences },
    { label: 'View: Assistant (MCP)', run: assistants },
    {
      label: 'View: Source Control',
      run: () => {
        sidebar(false)
        setSourceControl(true)
      },
    },
    {
      label: 'View: Board Pinout',
      run: () => {
        sidebar(false)
        setShowPins(true)
      },
    },
    { label: 'Go to Symbol', run: () => picker('>Symbol ') },
    ...definitions.map((def) => ({
      label: 'Symbol ' + def.name + ' · ' + def.path + ':' + def.line,
      run: () => jumpTo(def),
    })),
    {
      label: 'File: Rename Source File',
      disabled: !canManage,
      run: () => {
        newFile()
        setRename(path)
      },
    },
    { label: 'File: Delete Source File', disabled: !canManage, run: () => update({}, [path]) },
    {
      label: 'File: Local History',
      run: () => {
        sidebar(false)
        setHistoryOpen(true)
      },
    },
    ...colorModes.map((value) => ({
      label: 'View: Color Mode — ' + modeNames[value],
      run: () => setMode(value),
    })),
    {
      label: 'View: Toggle Split Editor',
      disabled: !activeFile,
      run: () => setSplit(split ? undefined : path),
    },
    { label: 'File: Go to File', keys: mod + 'P', run: () => picker() },
    { label: 'File: New Source File', keys: mod + 'Alt+N', run: newFile },
    { label: 'File: New Project', run: () => newProject(), disabled: busy || running },
    {
      label: 'File: Open Folder',
      run: () => void attempt(folder),
      disabled: !folderAccess || busy || running,
    },
    {
      label: desktop ? 'File: Save' : 'File: Save to Folder',
      run: () => void attempt(save),
      disabled: !folderAccess,
    },
    { label: 'File: Export ZIP', run: () => void attempt(() => exportZip(ws)) },
    {
      label: 'File: Close Editor',
      run: () => (settingUp ? closeSetup() : close(path)),
      disabled: !activeFile && !settingUp,
    },
    {
      label: 'View: Reopen Closed Editor',
      run: () => open(editors.lastClosed),
      disabled: !editors.lastClosed,
    },
    { label: 'View: Next Editor', run: () => neighbor(1), disabled: tabs.length < 2 },
    { label: 'View: Previous Editor', run: () => neighbor(-1), disabled: tabs.length < 2 },
    {
      label: 'View: Keep Editor Open',
      run: () => editors.pin(path),
      disabled: !activeFile || preview !== path,
    },
    { label: 'Go to Line', keys: 'Ctrl+G', run: () => picker(':'), disabled: !activeFile },
    { label: 'View: Show Explorer', keys: mod + 'Shift+E', run: () => sidebar(false) },
    { label: 'Search: Find in Files', keys: mod + 'Shift+F', run: () => sidebar(true) },
    { label: 'View: Toggle Side Bar', keys: mod + 'B', run: () => setSide(!side) },
    { label: 'View: Toggle Panel', keys: mod + 'J', run: togglePanel },
    { label: 'View: Show Terminal', keys: 'Ctrl+`', run: () => show('Terminal') },
    { label: 'View: Show Problems', keys: mod + 'Shift+M', run: () => show('Problems') },
    { label: 'View: Show Output', run: () => show('Output') },
    { label: 'View: Show Serial', run: () => show('Serial') },
    {
      label: 'Go to Next Problem',
      keys: 'F8',
      run: () => nextProblem(1),
      disabled: !problems.length,
    },
    {
      label: 'Weirdo: Choose Board and Runtime',
      run: () => newProject(board.id, board.runtime),
      disabled: busy || running,
    },
    {
      label: 'Weirdo: Build Project',
      keys: mod + 'Shift+' + binding.toUpperCase(),
      run: () => void build(),
      disabled: running || busy || settingUp,
    },
    {
      label: 'Weirdo: Cancel Build',
      run: () => (synthesis.current ? synthesis.current.abort() : compiler.cancel()),
      disabled: !running,
    },
    {
      label: 'Weirdo: Review Upload',
      run: () => device.current?.review(),
      disabled: busy || running || settingUp || !result || !live(),
    },
  ]
  useEffect(() => {
    if (!desktop) return
    return menuActions((name) => {
      if (name === 'palette') return picker('>')
      if (name === 'reveal')
        return void attempt(() => command<void>('reveal_project', { id: ws.id }))
      if (name === 'install')
        return void attempt(async () => {
          show('Output')
          log(await command<string>('install_cli'))
        })
      const labels: Record<string, string> = {
        new: 'File: New Project',
        open: 'File: Open Folder',
        save: 'File: Save',
        build: 'Weirdo: Build Project',
        cancel: 'Weirdo: Cancel Build',
        upload: 'Weirdo: Review Upload',
        serial: 'View: Show Serial',
        problems: 'View: Show Problems',
        terminal: 'View: Show Terminal',
      }
      const action = commands.find((c) => c.label === labels[name])
      if (action && !action.disabled) action.run()
    })
  })
  function welcome() {
    void attempt(async () => {
      await last.current
      if (saveError.current) throw Error('Export the unsaved draft first.')
      await navigate({ to: '/' })
    })
  }
  const key = useRef<(e: KeyboardEvent) => void>(() => {})
  key.current = (e) => {
    if (e.isComposing) return
    const k = e.key.toLowerCase()
    if (k === 'escape' && quick === undefined) {
      setMenu(false)
      setError('')
      if (side && innerWidth <= 760 && !menu && !adding && !rename && !e.defaultPrevented) {
        closeSidebar()
        return
      }
      if (settingUp && (e.target as HTMLElement)?.closest?.('.new-project')) closeSetup()
      if (adding) setFocus('editor')
      return
    }
    const command = e.ctrlKey || e.metaKey
    const inTerminal = (e.target as HTMLElement)?.closest?.('.terminal-host')
    const shift = e.shiftKey
    if (inTerminal && e.ctrlKey && !e.metaKey && !shift && e.code !== 'Backquote') return
    if (k === 'f1' || (command && k === 'p' && !e.altKey)) picker(k === 'f1' || shift ? '>' : '')
    else if (quick !== undefined) return
    else if (k === 'f8') nextProblem(shift ? -1 : 1)
    else if (e.ctrlKey && e.code === 'Backquote') {
      if (panelOpen && panel === 'Terminal' && inTerminal) togglePanel()
      else show('Terminal')
    } else if (!command) return
    else if (k === 's' && !e.altKey) {
      if (desktop || current.current.folder) void attempt(save)
    } else if (k === 'n' && e.altKey) newFile()
    else if ((k === binding && shift) || (k === 'enter' && !shift && !e.altKey)) void build()
    else if (k === ',') preferences()
    else if (k === 'o' && shift) picker('>Symbol ')
    else if (k === 'j' && !shift) togglePanel()
    else if (k === 'b' && !e.altKey && !shift) setSide(!side)
    else if (k === 'e' && shift) sidebar(false)
    else if (k === 'f' && shift) sidebar(true)
    else if (k === 'm' && shift) show('Problems')
    else if (k === 'g' && e.ctrlKey && activeFile) picker(':')
    else if (shift && (e.code === 'BracketLeft' || e.code === 'BracketRight'))
      neighbor(e.code === 'BracketLeft' ? -1 : 1)
    else if (k === '1') focusEditor()
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  useEffect(() => {
    const narrow = matchMedia('(max-width: 760px)')
    const onResize = () => setSide(!narrow.matches)
    narrow.addEventListener('change', onResize)
    const onKey = (e: KeyboardEvent) => key.current(e)
    const outside = (e: Event) => {
      if (!menuRoot.current?.contains(e.target as Node)) setMenu(false)
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('pointerdown', outside)
    window.addEventListener('focusin', outside)
    if (!desktop && import.meta.env.PROD && 'serviceWorker' in navigator)
      void packs('status')
        .then(setOffline)
        .catch(() => {})
    return () => {
      narrow.removeEventListener('change', onResize)
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('pointerdown', outside)
      window.removeEventListener('focusin', outside)
      synthesis.current?.abort()
      compiler.cancel()
    }
  }, [])
  useEffect(() => {
    if (!busy && status !== 'Saving…' && status !== 'Unsaved') return
    const warn = (event: BeforeUnloadEvent) => event.preventDefault()
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [busy, status])
  useEffect(() => {
    if (output.current) output.current.scrollTop = output.current.scrollHeight
  }, [lines])
  return (
    <main
      className={
        'studio ' +
        (!side ? 'narrow ' : '') +
        (expanded ? 'expanded ' : '') +
        (!panelOpen ? 'panel-hidden' : '')
      }
    >
      <header>
        <span className="brand">Weirdo</span>
        <span className="divider" />
        <div className="project-menu" ref={menuRoot}>
          <button
            className="name"
            aria-expanded={menu}
            disabled={busy || running}
            onClick={() => setMenu(!menu)}
          >
            <FolderOpen size={16} />
            <span className="truncate">{ws.name}</span>
            <ChevronDown size={14} />
          </button>
          {menu && (
            <>
              <div className="menu">
                {starterBoards.map((b) => (
                  <button key={b.id} onClick={() => newProject(b.id)}>
                    <Plus /> New {b.name} project
                  </button>
                ))}
                {folderAccess && (
                  <button onClick={() => attempt(folder)}>
                    <FolderOpen /> Open folder
                  </button>
                )}
                {folderAccess && (
                  <button onClick={() => attempt(save)}>
                    <Save />{' '}
                    {desktop ? 'Save' : ws.folder ? 'Save to folder' : 'Save in new folder'}
                  </button>
                )}
                {desktop && (
                  <button
                    onClick={() => attempt(() => command<void>('reveal_project', { id: ws.id }))}
                  >
                    <Folder /> Reveal project folder
                  </button>
                )}
                <button onClick={() => attempt(() => exportZip(ws))}>
                  <Download /> Export ZIP
                </button>
                {desktopAvailable && (
                  <details className="desktop-transfer">
                    <summary>
                      <Monitor size={16} /> Continue on desktop <ChevronDown size={14} />
                    </summary>
                    <div>
                      <DesktopLink />
                      {!supportedOnWindows(board.id, board.runtime) && (
                        <p>
                          On Windows, keep building this project in the browser. The desktop app can
                          build it on macOS or Linux.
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
                          Select <strong>Export ZIP</strong> above, then{' '}
                          <strong>Import project ZIP</strong> in the Weirdo desktop app. Your
                          browser draft stays here.
                        </p>
                      )}
                    </div>
                  </details>
                )}
                <button disabled={busy || running} onClick={welcome}>
                  Welcome
                </button>
                <h3>Recent projects</h3>
                {projects.data?.map((p) => (
                  <button key={p.id} onClick={() => attempt(() => go(p))}>
                    {p.id === ws.id ? <Check /> : <Folder />}
                    {p.name}
                    <small>
                      {resolveBoard(p).name} · {runtimes[resolveBoard(p).runtime].label}{' '}
                      {p.folder && <HardDrive />}
                    </small>
                  </button>
                ))}
              </div>
            </>
          )}
        </div>
        <div className="grow" />
        <button
          className="command-center"
          aria-label="Go to file"
          title="Go to file or run a command"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => picker()}
        >
          <SearchIcon size={15} />
          <span>Go to file</span>
          <kbd>{mod}P</kbd>
        </button>
        {quick !== undefined && (
          <QuickOpen
            key={quick}
            initial={quick}
            files={[...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})]}
            current={activeFile}
            commands={commands}
            open={open}
            go={jumpTo}
            close={closePicker}
          />
        )}
        <div className="grow" />
        <button
          className="layout-icon"
          aria-pressed={side}
          title={'Toggle side bar (' + mod + 'B)'}
          onClick={() => setSide(!side)}
        >
          <PanelLeft size={16} />
        </button>
        <button
          className="layout-icon"
          aria-pressed={panelOpen}
          title={'Toggle panel (' + mod + 'J)'}
          onClick={togglePanel}
        >
          <PanelBottom size={16} />
        </button>
        {ws.native && !ws.native.trusted && (
          <button
            className="primary tool"
            title="Allow this folder to run code and access local tools"
            onClick={() =>
              attempt(async () => {
                await command('trust_project', { id: ws.id })
                persist({ ...ws, native: { ...ws.native!, trusted: true } })
              })
            }
          >
            Trust project
          </button>
        )}
        <Device
          id={ws.id}
          nativeBoard={native}
          ready={ready}
          ref={device}
          target={board.id}
          ram={ram}
          build={result}
          settingUp={settingUp}
          live={live}
          visible={panelOpen && panel === 'Serial'}
          onBusy={setBusy}
          show={() => show('Serial')}
        />
        <button
          className="primary tool"
          disabled={busy || settingUp}
          onClick={() =>
            running
              ? synthesis.current
                ? synthesis.current.abort()
                : compiler.cancel()
              : hasCircuit && board.id === 'diretta'
                ? synth()
                : build()
          }
          title={'Build' + ' (' + mod + 'Shift+' + binding.toUpperCase() + ')'}
        >
          {running ? (
            <>
              <Square size={14} />
              Cancel
            </>
          ) : (
            <>
              <Play size={14} fill="currentColor" />
              {hasCircuit && board.id === 'diretta' ? 'Synthesize' : 'Build'}
            </>
          )}
        </button>
      </header>
      <nav ref={activity} className="activity" aria-label="Activity bar">
        <button
          title={'Explorer (' + mod + 'Shift+E)'}
          aria-label="Explorer"
          aria-pressed={
            side &&
            !search &&
            !settings &&
            !assistant &&
            !sourceControl &&
            !showPins &&
            !historyOpen
          }
          onClick={() =>
            side &&
            !search &&
            !settings &&
            !assistant &&
            !sourceControl &&
            !showPins &&
            !historyOpen
              ? setSide(false)
              : sidebar(false)
          }
        >
          <Files />
        </button>
        <button
          title={'Search (' + mod + 'Shift+F)'}
          aria-label="Search"
          aria-pressed={side && search}
          onClick={() => (side && search ? setSide(false) : sidebar(true))}
        >
          <SearchIcon />
        </button>
        <button title="Settings" aria-pressed={settings && side} onClick={preferences}>
          <Settings />
        </button>
        <button
          title="Assistant (MCP)"
          aria-label="Assistant (MCP)"
          aria-pressed={assistant && side}
          onClick={assistants}
        >
          <Bot />
        </button>
        <button
          title="Source Control"
          aria-label="Source Control"
          aria-pressed={sourceControl && side}
          onClick={() => {
            sidebar(false)
            setSourceControl(true)
          }}
        >
          <GitBranch />
        </button>
        <button title="New project" disabled={busy || running} onClick={() => newProject()}>
          <FolderPlus />
        </button>
        <div className="grow" />
        <button
          aria-label="Command Palette"
          title={'Command Palette (' + mod + 'Shift+P)'}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => picker('>')}
        >
          <SquareChevronRight />
        </button>
      </nav>
      <aside hidden={!side}>
        <div className="mobile-views">
          <strong className="truncate">{ws.name}</strong>
          <button aria-label="Close side bar" title="Close side bar" onClick={closeSidebar}>
            <X size={17} /> Close
          </button>
        </div>
        <Splitter pane="sidebar" />
        <div className="side-view" ref={searchPane} hidden={!search}>
          <Search files={ws.files} go={jumpTo} replace={(changes) => update(changes, [], true)} />
        </div>
        <div className="side-view" hidden={search}>
          <Assistant
            ws={ws}
            current={() => current.current}
            problems={problems}
            visible={assistant}
            paired={setPaired}
            reveal={assistants}
            build={() => build()}
            serial={() => device.current?.serial() ?? ''}
            edit={(path, text) => {
              update({ [path]: text }, [], true)
              open(path)
            }}
            program={() => {
              if (!live() || !result || busy || running || settingUp)
                throw Error('Build and verify the project first.')
              device.current?.review()
            }}
          />
          {settings ? (
            <section className="source-control">
              <h3>Settings</h3>
              <label className="block">
                Color mode
                <ColorModeSelect />
              </label>
              <label className="block mt-4">
                Editor font size · {font} px
                <input
                  type="range"
                  min="11"
                  max="24"
                  value={font}
                  onChange={(e) => {
                    setFont(+e.target.value)
                    localStorage.setItem('weirdo:font', e.target.value)
                  }}
                />
              </label>
              <label className="block">
                Build shortcut
                <select
                  value={binding}
                  onChange={(e) => {
                    setBinding(e.target.value)
                    localStorage.setItem('weirdo:build', e.target.value)
                  }}
                >
                  {['b', 'k', 'u', 'y'].map((k) => (
                    <option key={k} value={k}>
                      {mod}Shift+{k.toUpperCase()}
                    </option>
                  ))}
                </select>
              </label>
              {!desktop && (
                <>
                  <h3>Account settings</h3>
                  <p>Sign in from Source Control to share these three settings across devices.</p>
                  <button disabled={syncing} onClick={() => void syncSettings(true)}>
                    Save to account
                  </button>
                  <button disabled={syncing} onClick={() => void syncSettings(false)}>
                    Load from account
                  </button>
                  <p role="status">{settingsMessage}</p>
                </>
              )}
            </section>
          ) : assistant ? null : sourceControl ? (
            <Suspense fallback="Opening source control…">
              <Git
                ws={ws}
                current={() => current.current}
                go={go}
                ready={async () => {
                  await last.current
                  if (desktop) await ready()
                  if (saveError.current) throw Error('Save or export your draft first.')
                }}
                save={(git, files) => {
                  if (files) {
                    if (!Object.hasOwn(files, main) || !files[board.path] || !files['weird.toml'])
                      throw Error('Missing required files. Open the branch separately.')
                    const old = current.current.files
                    const edits = Object.fromEntries(
                      Object.entries(files).filter(([path, value]) => old[path] !== value),
                    )
                    const removed = Object.keys(old).filter((path) => !Object.hasOwn(files, path))
                    if (Object.keys(edits).length || removed.length) update(edits, removed, true)
                  }
                  persist({ ...current.current, git })
                }}
              />
            </Suspense>
          ) : showPins ? (
            <Pinout board={board} files={ws.files} go={jumpTo} />
          ) : historyOpen ? (
            <div className="p-3 overflow-auto">
              <div className="flex items-center justify-between">
                <h3>Local history</h3>
                <button title="Close history" onClick={() => setHistoryOpen(false)}>
                  <X size={16} />
                </button>
              </div>
              {!ws.history?.length && <p>No earlier edits for this project.</p>}
              {ws.history?.map((snapshot) => {
                const edits = Object.fromEntries(
                  Object.entries(snapshot.files).filter(([k, v]) => v !== ws.files[k]),
                )
                const remove = Object.keys(ws.files).filter((k) => !(k in snapshot.files))
                const paths = [...Object.keys(edits), ...remove]
                return (
                  <details key={snapshot.revision} className="py-2">
                    <summary>
                      {new Date(snapshot.saved).toLocaleString()} · #{snapshot.revision}
                    </summary>
                    <p className="break-words">{paths.join(', ')}</p>
                    <button
                      className="tool"
                      disabled={
                        !paths.length ||
                        remove.some((k) => !k.startsWith('src/') || k === main) ||
                        Object.keys(edits).some((k) => !validFile(board.runtime, k))
                      }
                      onClick={() => {
                        update(edits, remove, true)
                        open(main)
                        setHistoryOpen(false)
                      }}
                    >
                      Restore draft
                    </button>
                  </details>
                )
              })}
            </div>
          ) : (
            <Explorer
              move={(file, to) => {
                try {
                  moveFile(file, to)
                } catch (e) {
                  setError(String(e))
                }
              }}
              ws={ws}
              path={activeFile}
              problems={problems}
              open={open}
              adding={adding}
              add={newFile}
              cancel={() => setAdding(false)}
              create={createFile}
              example={rename?.slice(4) ?? runtime.example}
            />
          )}
        </div>
        <section className="board">
          <div className="flex justify-between">
            <h3>Target board</h3>
            <button
              hidden={!!custom}
              onClick={() => {
                sidebar(false)
                setShowPins(!showPins)
              }}
            >
              {showPins ? 'Files' : 'Pinout'}
            </button>
          </div>
          <div className="flex gap-4 items-center">
            {!custom && <img src={board.picture} alt={boardName + ' V1'} />}
            <div>
              <strong>{boardName}</strong>
              <p>{native?.chip ?? board.chip}</p>
              <button
                className="runtime-choice"
                disabled={busy || running}
                aria-label={'Choose runtime for ' + boardName}
                title="Start a project with another runtime"
                onClick={() => newProject(board.id, board.runtime)}
              >
                {runtime.label}
                <ChevronDown size={13} />
              </button>
            </div>
          </div>
          <div hidden={!!custom} className="flex justify-between text-xs">
            <span>{ram ? 'RAM' : 'Flash'}</span>
            <span>
              {result ? (result.image.length / 1024).toFixed(1) : '—'} / {capacity} KiB
            </span>
          </div>
          <div className="meter" hidden={!!custom}>
            <div
              style={{
                width: ((result?.image.length ?? 0) / (capacity * 1024)) * 100 + '%',
              }}
            />
          </div>
          <a
            hidden={!!custom}
            href={'https://docs.weirdware.net/boards/' + board.id + '/'}
            onClick={openDocs(setError)}
            target="_blank"
            rel="noreferrer"
          >
            <BookOpen size={15} />
            {boardName} guide
          </a>
        </section>
      </aside>
      <section className="code">
        <div className="tabs">
          <button
            className="mobile-explorer"
            ref={sideToggle}
            aria-expanded={side}
            title="Toggle explorer"
            onClick={() => setSide(!side)}
          >
            <PanelLeft size={16} />
          </button>
          {!panelOpen && (
            <button className="mobile-explorer" title="Open panel" onClick={togglePanel}>
              <PanelBottom size={16} />
            </button>
          )}
          {tabs.map((k) => (
            <div
              key={k}
              ref={activeFile === k ? activeTab : null}
              draggable
              onDragStart={(e) => {
                dragging.current = k
                e.dataTransfer.effectAllowed = 'move'
                e.dataTransfer.setData('text/plain', k)
              }}
              onDragOver={(e) => {
                if (dragging.current) e.preventDefault()
              }}
              onDrop={(e) => {
                if (dragging.current) {
                  e.preventDefault()
                  editors.move(dragging.current, k)
                }
              }}
              onDragEnd={() => {
                dragging.current = undefined
              }}
              className={(activeFile === k ? 'active ' : '') + (preview === k ? 'preview' : '')}
              onAuxClick={(e) => {
                if (e.button === 1) close(k)
              }}
              onDoubleClick={() => {
                editors.pin(k)
              }}
            >
              <button onClick={() => open(k, true)} title={k}>
                <FileIcon path={k} />
                {nameOf(k)}
              </button>
              <button
                title={'Close ' + k}
                className={dirty(ws, k) ? 'dirty' : ''}
                onClick={() => close(k)}
              >
                <X size={14} />
              </button>
            </div>
          ))}
          {starter && (
            <div ref={settingUp ? activeTab : null} className={settingUp ? 'active' : ''}>
              <button
                onClick={() => {
                  setSettingUp(true)
                  setFocus('project')
                }}
              >
                <FolderPlus size={15} />
                New project
              </button>
              <button title="Close new project" onClick={closeSetup}>
                <X size={14} />
              </button>
            </div>
          )}
        </div>
        {starter && (
          <div hidden={!settingUp} className="start-page">
            <NewProject
              key={starter.target + starter.runtime}
              initial={starter}
              busy={busy || running}
              create={actions.create}
              cancel={closeSetup}
            />
          </div>
        )}
        {!settingUp && !tabs.length && (
          <div className="empty-editor">
            <button onClick={() => picker()}>
              Go to file <kbd>{mod}P</kbd>
            </button>
            <button onClick={newFile}>
              New source file <kbd>{mod}Alt+N</kbd>
            </button>
            <button onClick={() => picker('>')}>
              Show all commands <kbd>F1</kbd>
            </button>
          </div>
        )}
        {activeFile && (
          <div className="crumb">
            <button onClick={() => sidebar(false)}>{ws.name}</button>
            <ChevronRight size={12} />
            <button title="Go to file" onClick={() => picker()}>
              {path.split('/').join('  /  ')}
            </button>
            <button
              className="ml-auto mr-3"
              title="Toggle split editor"
              onClick={() => setSplit(split ? undefined : path)}
            >
              {split ? 'Close split' : 'Split'}
            </button>
            {readOnly(path) && (
              <>
                <LockKeyhole size={12} />
                Read-only
              </>
            )}
          </div>
        )}
        <div className="relative grow min-h-0" style={{ display: activeFile ? 'flex' : 'none' }}>
          <div className="relative flex-1 min-w-0">
            <Suspense fallback={<p className="p-6">Opening editor…</p>}>
              <Editor
                fontSize={font}
                dark={dark}
                symbols={definitions}
                go={jumpTo}
                ref={editor}
                path={path}
                files={ws.files}
                onEdit={edit}
                problems={problems}
                jump={jump}
                onCursor={setCursor}
              />
            </Suspense>
          </div>
          {split && (
            <div className="relative flex-1 min-w-0 border-l border-[var(--line)]">
              <Suspense>
                <Editor
                  symbols={definitions}
                  go={jumpTo}
                  pane="right"
                  fontSize={font}
                  dark={dark}
                  path={split}
                  files={ws.files}
                  onEdit={edit}
                  problems={problems}
                  onCursor={setCursor}
                />
              </Suspense>
            </div>
          )}
        </div>
      </section>
      <section className="console" hidden={!panelOpen}>
        {!expanded && <Splitter pane="panel" />}
        <div className="panels">
          {panels.map((k) => (
            <button
              key={k}
              aria-pressed={panel === k}
              className={panel === k ? 'selected' : ''}
              onClick={() => show(k)}
            >
              {k === 'Serial' ? (
                <Usb size={14} />
              ) : k === 'Terminal' ? (
                <SquareTerminal size={14} />
              ) : null}
              {k}
              {k === 'Problems' && <small>{problems.length}</small>}
            </button>
          ))}
          <div className="grow" />
          {panel === 'Output' && (
            <button title="Clear output" onClick={() => setLines([])}>
              <Trash2 size={14} />
            </button>
          )}
          <button
            title={expanded ? 'Restore panel' : 'Maximize panel'}
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? <ChevronDown size={16} /> : <ChevronUp size={16} />}
          </button>
          <button title="Close panel" onClick={togglePanel}>
            <X size={16} />
          </button>
        </div>
        <div className="relative grow min-h-0">
          {panel === 'Output' && (
            <div ref={output} className="output">
              {!desktop && !!config.diagnostics.length && (
                <button className="failure" onClick={() => show('Problems')}>
                  <CircleAlert size={15} />
                  Configuration needs attention. Show Problems
                </button>
              )}
              {!lines.length && (desktop || !config.diagnostics.length) && !result && !running && (
                <>
                  <p>
                    <CircleCheck size={15} /> Ready to build for {boardName}
                  </p>
                  <span>Edit {main}, then select Build. Building leaves your board unchanged.</span>
                  {desktop ? (
                    <p>
                      Using the bundled Weirdo CLI · {ram ? 'Runs in RAM.' : 'Builds for flash.'}
                    </p>
                  ) : runtime.cargo ? (
                    <p>
                      Experimental browser SDK · {ram ? 'Runs in RAM.' : 'Builds for flash.'}{' '}
                      Supports the starter APIs.{' '}
                      {desktopAvailable ? (
                        <>
                          <DesktopLink>Use the Weirdo desktop app</DesktopLink> for more HAL
                          features or Cargo dependencies.
                        </>
                      ) : (
                        'Export for other HAL features or Cargo dependencies.'
                      )}
                    </p>
                  ) : board.runtime === 'micropython' ? (
                    <p>
                      Build freezes your source into the firmware. Diretta compiles it at startup
                      and reports Python errors over serial.
                    </p>
                  ) : (
                    board.id === 'diretta' && (
                      <p>
                        The included FPGA circuit connects D2 and USB serial. Send ? to try the
                        sketch.
                      </p>
                    )
                  )}
                </>
              )}
              {lines.map((line, i) => {
                const point = desktop ? diagnose(line)[0] : undefined
                if (
                  point &&
                  (Object.hasOwn(ws.files, point.path) ||
                    Object.hasOwn(ws.native?.deferred ?? {}, point.path))
                )
                  return (
                    <button
                      key={i}
                      className="failure block text-left underline"
                      onClick={() => jumpTo(point)}
                    >
                      {line}
                    </button>
                  )
                return (
                  <div
                    key={i}
                    className={
                      line.startsWith('✓') ? 'success' : line.includes('error:') ? 'failure' : ''
                    }
                  >
                    {line}
                  </div>
                )
              })}
              {running && <LoaderCircle size={15} className="animate-spin" />}
              <div role="status">
                {result &&
                  !running &&
                  (!canProgram(board.id) ? (
                    desktopAvailable ? (
                      <>
                        Build complete. To upload, use Chrome or Edge on a computer, or import your
                        project ZIP into <DesktopLink>Weirdo for desktop</DesktopLink>
                        {supportedOnWindows(board.id, board.runtime) ? '.' : ' on macOS or Linux.'}
                      </>
                    ) : (
                      'Build complete. To upload, export the project and open it in Chrome or Edge on a computer.'
                    )
                  ) : ram ? (
                    'Build complete. Select Run… to review a temporary upload.'
                  ) : (
                    'Build complete. Select Flash… to review what will be replaced.'
                  ))}
              </div>
              {result && (
                <div className="flex flex-wrap gap-4 mt-2">
                  {desktopAvailable && !canProgram(board.id) && (
                    <button onClick={() => attempt(() => exportZip(ws))}>
                      <Download size={13} /> Export project ZIP
                    </button>
                  )}
                  <button onClick={() => download(ws.name + '.elf', result.elf)}>
                    <Download size={13} />
                    ELF
                  </button>
                  <button
                    onClick={() =>
                      download(ws.name + '.' + (result.extension ?? 'bin'), result.image)
                    }
                  >
                    <Download size={13} />
                    Binary
                  </button>
                  {result.target === 'diretta' && (
                    <button
                      onClick={() =>
                        download(
                          ws.name + (result.packed ? '-vm.bin' : '-fabric.bin'),
                          result.fabric,
                        )
                      }
                    >
                      <Download size={13} /> {result.packed ? 'MicroPython VM' : 'FPGA circuit'}
                    </button>
                  )}
                </div>
              )}
            </div>
          )}
          {panel === 'Problems' && (
            <div className="output">
              {!problems.length
                ? 'No compiler errors'
                : problems.map((p, i) => (
                    <button
                      key={i}
                      className="failure"
                      onClick={() => {
                        jumpTo(p)
                      }}
                    >
                      {p.path}:{p.line}:{p.column} {p.message}
                    </button>
                  ))}
            </div>
          )}
          {started && (!ws.native || ws.native.trusted) && (
            <Suspense>
              <Shell
                focus={terminalFocus}
                actions={actions}
                visible={panelOpen && panel === 'Terminal'}
              />
            </Suspense>
          )}
        </div>
      </section>
      <footer data-revision={ws.revision}>
        <button title="Show problems" aria-label="Show problems" onClick={() => show('Problems')}>
          <CircleX size={13} />
          {problems.length}
        </button>
        <HardDrive size={13} />
        <div role="status" className="truncate" title={status}>
          {status}
        </div>
        {paired && <button onClick={assistants}>MCP connected</button>}
        {changed(ws) && <button onClick={() => attempt(save)}>Save to folder</button>}
        <div className="grow" />
        {desktop ? (
          <>
            <Updates disabled={busy || running || settingUp} welcome={welcome} />
            <span>Native CLI</span>
          </>
        ) : offline ? (
          <span>Offline ready</span>
        ) : (
          import.meta.env.PROD && (
            <button
              disabled={installing}
              onClick={() =>
                void attempt(async () => {
                  setInstalling(true)
                  try {
                    if (!(await packs('install')))
                      throw Error(
                        'Could not cache all firmware tools. Check your connection and available storage.',
                      )
                    setOffline(true)
                  } finally {
                    setInstalling(false)
                  }
                })
              }
            >
              {installing ? 'Downloading tools…' : 'Download offline tools'}
            </button>
          )
        )}
        <button
          className="status-board"
          disabled={busy || running}
          title="Choose board and runtime"
          onClick={() => newProject(board.id, board.runtime)}
        >
          {boardName} · {runtime.label}
        </button>
        {activeFile && (
          <>
            <button className="position" title="Go to line" onClick={() => picker(':')}>
              {cursor}
            </button>
            <CodeXml size={14} />
            {path.endsWith('.rs')
              ? 'Rust'
              : path.endsWith('.py')
                ? 'Python'
                : path.endsWith('.md')
                  ? 'Markdown'
                  : path.endsWith('.toml') || path.endsWith('.lock')
                    ? 'TOML'
                    : 'C++'}
          </>
        )}
      </footer>
      {ws.recovery && desktop && (
        <Suspense>
          <Conflict
            ws={ws}
            finish={({ files, deferred }) => {
              saveError.current = false
              setError('')
              setResult(undefined)
              compiled.current = undefined
              persist({
                ...ws,
                recovery: false,
                files,
                baseline: files,
                native: { ...ws.native!, deferred },
                history: checkpoints(ws, true),
              })
            }}
          />
        </Suspense>
      )}
      {error && (
        <button className="notice" onClick={() => setError('')}>
          <CircleAlert size={16} />
          <span role="alert">{error}</span>
          <X size={15} />
        </button>
      )}
    </main>
  )
}
