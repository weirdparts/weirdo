import { DesktopLink, desktopAvailable, supportedOnWindows } from './DesktopLink'
import Updates from './desktop/Updates'
import { desktop, command, openDocs, menuActions, type BoardInfo } from './desktop/bridge'
import { desktopProject, refreshDesktop, DiskConflict, OldSdk } from './workspace'
import { modeNames, useColorMode } from './ColorMode'
import { colorModes } from '../colorMode'
import { useMemo, useEffect, useLayoutEffect, useRef, useState, lazy, Suspense } from 'react'
import Assistant from './Assistant'
import { packs } from './packs'
import { useNavigate } from '@tanstack/react-router'
import {
  Activity,
  ArrowRight,
  AudioWaveform,
  BookOpen,
  GitBranch,
  GitCompareArrows,
  Bot,
  Bug,
  Settings as SettingsIcon,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  CodeXml,
  Columns2,
  Copy,
  Cpu,
  Download,
  Files,
  FolderOpen,
  HardDrive,
  LoaderCircle,
  LockKeyhole,
  PanelLeft,
  PanelBottom,
  Search as SearchIcon,
  SquareChevronRight,
  FolderPlus,
  CircleX,
  Play,
  Radio,
  ShieldCheck,
  Square,
  SquareTerminal,
  Trash2,
  TriangleAlert,
  Usb,
  X,
} from 'lucide-react'
import {
  coverageReport,
  editRule,
  loadCli,
  listPrograms,
  runPioc,
  validateConfig,
  type ImageRequest,
  type PiocRun,
  type ProofCircuit,
  type TimingRule,
} from './cli'
import { Compiler, diagnose, type Build, type Diagnostic } from './build'
import { diagnosticReader } from './diagnostics'
import piocSection from '../../board-definitions/logica-pioc.toml?raw'
import { programs as readyPrograms } from './pioc/library'
import LivePanel, { useLive } from './pioc/LivePanel'
import { rememberBuild } from './pioc/live'
import { programProblems, usePrograms } from './pioc/usePrograms'
import type { Settings as Decoding } from './simulation/decode'
import { closest, comparePins, type PinComparison, type PinRecording } from './pioc/compare'
import { hasProgram, samePrograms, wireDecoders, type Program as PiocProgram } from './pioc/program'
import { pendingChanges } from './changes'
import {
  changed,
  checkpoints,
  entry,
  create,
  download,
  exportZip,
  saveFolder,
  store,
  validFile,
  readOnly,
  isConfig,
  isSource,
  type Files as ProjectFiles,
  type Workspace,
} from './workspace'
import { addCircuit } from './circuits'
import { captureSignals, capturedSignals } from './capture/manifest'
import PinCapture from './capture/PinCapture'
import { pinName, pinWaves, recordPins, setTool, type PinSettings } from './capture/pins'
import {
  record,
  time,
  recorded,
  waves as captureWaves,
  type Phase,
  type CaptureSettings,
} from './capture/record'
import { compareBoard, type BoardComparison, type BoardRecording } from './capture/compare'
import { checkBuilt, type BuiltComparison } from './simulation/built'
import { allMachines, listedNames, stateNames } from './circuit/machines'
import { draw, loadReport, sameCircuit, type Report } from './circuit/report'
import { Spare } from './circuit/spare'
import MomentBar, { type Live } from './moment/MomentBar'
import { Breakpoints, isCode } from './debug/breakpoints'
import DebugBar from './debug/DebugBar'
import DebugView from './debug/DebugView'
import { Debugger, limits, type Watch } from './debug/debugger'
import { Program } from './debug/program'
import type { Ask, Link } from './link'
import { instances, ticks } from './moment/scopes'
import { firstSignal, Moment, signalAt } from './moment/store'
import { useFollow } from './moment/useFollow'
import { prove, type Check } from './prove/run'
import { bad, good, Proof, provable } from './prove/store'
import { lineValues } from './moment/values'
import type { Covered } from './coverage/changed'
import { Coverage } from './coverage/store'
import { prepare, runSimulation, type Simulation } from './simulation/run'
import {
  benchFor,
  chooseBench,
  matchBenches,
  pythonBenchFor,
  pythonTestbench,
  testbench,
} from './simulation/testbench'
import { chooseWaves, openWaves } from './simulation/open'
import { formatTime, parse } from './simulation/vcd'
import { library } from './verilog/library'
import { isBench, isCircuit, isHdl, isPython, isUnit, isVhdl, stem } from './verilog/files'
import { useProblems as useVerilogProblems } from './verilog/useProblems'
import {
  starterBoards,
  available,
  resolveBoard,
  runtimes,
  uploadBrowsers,
  type Target,
} from './boards'
import Pinout from './Pinout'
import { symbols } from './symbols'
import type { Comparison } from './Diff'
import { RenameProject } from './Dialog'
import Explorer, { FileIcon, dirty, nameOf, type Editing } from './Explorer'
import History from './History'
import NewProject, { type Starter } from './NewProject'
import Problems from './Problems'
import ProjectMenu from './ProjectMenu'
import QuickOpen, { type Command, type Location } from './QuickOpen'
import Search from './Search'
import Settings from './Settings'
import Shortcuts from './Shortcuts'
import Splitter from './Splitter'
import { mac, shortcut } from './keys'
import { languageOf } from './language'
import { clearActions, clearErrors, notify, notifyError } from './toasts'
import { useEditors } from './useEditors'
import { usePreference } from './usePreference'
import Device, { canProgram, type DeviceHandle } from './Device'
import type { Actions, ConsoleIO } from './shell'
const Git = lazy(() => import('./Git'))
const Editor = lazy(() => import('./Editor'))
const Diff = lazy(() => import('./Diff'))
const Waves = lazy(() => import('./simulation/Waves'))
const Circuit = lazy(() => import('./circuit/Circuit'))
const Conflict = lazy(() => import('./desktop/Conflict'))
const Shell = lazy(() => import('./Terminal'))
type Panel = 'Output' | 'Problems' | 'Terminal' | 'Serial'
const panels: Panel[] = ['Output', 'Problems', 'Terminal', 'Serial']
type View =
  | 'explorer'
  | 'search'
  | 'git'
  | 'capture'
  | 'live'
  | 'debug'
  | 'assistant'
  | 'settings'
  | 'pins'
  | 'history'
function savedStatus(ws: Workspace) {
  if (ws.native) return 'Saved to ' + ws.native.root
  return ws.folder && !changed(ws) ? 'Saved to ' + ws.folder.name : 'Saved in browser'
}

/** Stop a simulation that runs while typing after so many milliseconds. */
const longest = 3000
const canceled = (what = 'Simulation') => Error(what + ' canceled')

type Recorded = {
  /** The testbench, or none for a proof and for signals captured on the board. */
  bench?: string
  /** The name of the file that has the waves, if someone opened one. */
  opened?: string
  /** The PIOC program that ran, if it wasn't a circuit. */
  program?: PiocProgram
  /** What the simulation says about its signals. */
  wires?: Decoding[]
  /** What a proof says about the signals. */
  proof?: Check
  /** The netlist that explains the signals, if not the project's circuit. */
  report?: Report
  /** The signal to select. */
  signal?: string
  waves: NonNullable<Simulation['waves']>
  files: ProjectFiles
  trigger?: number
  /** The time between two samples of a capture. */
  step?: number
  /** Whether a capture has every clock. */
  exact: boolean
  /** The capture, if a simulation can be compared with it. */
  recording?: BoardRecording
  /** The recording of the PIOC's pins, if a simulation can be compared with it. */
  pins?: PinRecording
  /** How it compares with the simulation, or with the built circuit. */
  check?: {
    progress?: string
    stop?: AbortController
    result?: BoardComparison | BuiltComparison | PinComparison
    error?: string
  }
}

const proofName = ({ at, rule }: Check) =>
  rule ? rule.to.replaceAll('.', ':') : stem(at.path) + ':' + at.line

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
  const hasCircuit =
    board.id === 'diretta' &&
    [...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})].some(isUnit)
  const hasProof = useMemo(
    () =>
      hasCircuit &&
      (Object.entries(ws.files).some(([path, text]) => provable(path, text)) ||
        !!config.rules?.some(({ clocks }) => clocks && clocks > 1)),
    [hasCircuit, ws.files, config.rules],
  )
  const canInspect = board.id === 'diretta'
  const [starter, setStarter] = useState<Starter>()
  const [settingUp, setSettingUp] = useState(false)
  const [editing, setEditing] = useState<Editing>()
  const [renaming, setRenaming] = useState(false)
  const [dropping, setDropping] = useState(false)
  const [shortcuts, setShortcuts] = useState(false)
  const [split, setSplit] = useState<string>()
  const [paired, setPaired] = useState(false)
  const [view, setView] = useState<View>(location.hash === '#github' ? 'git' : 'explorer')
  const [comparison, setComparison] = useState<Comparison>()
  // What covers the editor. Tabs for both can stay open behind it.
  const [pane, setPane] = useState<'comparison' | 'waves' | 'circuit'>()
  const comparing = pane === 'comparison'
  const [simulation, setSimulation] = useState<Recorded>()
  const shownWaves = useRef(simulation)
  shownWaves.current = simulation
  const [moment] = useState(() => new Moment())
  const [proof] = useState(() => new Proof())
  const [coverage] = useState(() => new Coverage())
  const [spare] = useState(() => new Spare())
  const [proving, setProving] = useState<string>()
  const [follow, setFollow] = usePreference<boolean>('live', true)
  const [clocks, setClocks] = usePreference<boolean>('clocks', true)
  const [breakpoints] = useState(() => new Breakpoints(initial.id))
  const [watches, setWatches] = useState<Watch[]>([])
  const [debug, setDebug] = useState<{ session: Debugger; files: ProjectFiles }>()
  const canDebug =
    board.id === 'logica' ||
    (board.id === 'diretta' &&
      board.runtime !== 'micropython' &&
      /core\s*=\s*"usb0"/.test(ws.files['weird.toml'] ?? ''))
  const [rerun, setRerun] = useState<{ status: Live['status']; ms?: number; output: string[] }>()
  // The tab for the circuit is open when this is set.
  const [circuit, setCircuit] = useState<{
    report?: Report
    /** What the report describes, and what its schematic shows. */
    files?: ProjectFiles
    drawn?: ProjectFiles
    loading?: boolean
    error?: string
    progress?: string
  }>()
  const [capturing, setCapturing] = useState<{
    phase?: Phase
    error?: string
    stop?: AbortController
  }>({})
  const openCircuit = useRef(circuit)
  openCircuit.current = circuit
  const lastBench = useRef<string | undefined>(undefined)
  const [font, setFont] = usePreference<number>('font', 14)
  const [wrap, setWrap] = usePreference<boolean>('wrap', false)
  const [minimap, setMinimap] = usePreference<boolean>('minimap', false)
  const [binding, setBinding] = usePreference<string>('build', 'b')
  const definitions = useMemo(() => symbols(ws.files), [ws.files])
  const { dark, setMode } = useColorMode()
  const dragging = useRef<string | undefined>(undefined)
  const [quick, setQuick] = useState<string>()
  const [normalPanel, setNormalPanel] = useState(true)
  const [setupPanel, setSetupPanel] = useState(false)
  const panelOpen = settingUp ? setupPanel : normalPanel
  const setPanelOpen = settingUp ? setSetupPanel : setNormalPanel
  const editor = useRef<{ focus: () => void; format: () => void }>(null)
  const [focus, setFocus] = useState<
    'editor' | 'project' | 'search' | 'explorer' | 'view' | 'restore'
  >()
  useLayoutEffect(() => {
    if (!focus) return
    if (focus === 'search') searchPane.current?.querySelector('input')?.select()
    else if (focus === 'explorer')
      (
        document.querySelector<HTMLElement>('.tree .chosen') ??
        document.querySelector<HTMLElement>('.tree button')
      )?.focus()
    else if (focus === 'view') {
      if (document.activeElement === document.body)
        searchPane.current?.parentElement
          ?.querySelector<HTMLElement>(
            '.side-view:not([hidden]) :is(input, select, button, summary, a)',
          )
          ?.focus()
    } else if (focus === 'project')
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
    const title = ws.name + ' · ' + boardName + ' · Weirdo'
    document.title = title
    if (desktop) void command('window_title', { title })
  }, [ws.name, boardName])
  const current = useRef(initial)
  const editors = useEditors(ws, main)
  const { path, tabs, preview } = editors
  const programs = usePrograms(ws.files, board.id === 'logica')
  const [serial, setSerial] = useState<Link>()
  const askLive = useMemo(
    () => (config.live && serial ? (request: string) => serial.ask('live', request) : undefined),
    [config.live, serial],
  )
  const livePioc = useLive(ws.id, programs, askLive)
  const wavesName = simulation?.proof
    ? proofName(simulation.proof)
    : (simulation?.bench ?? simulation?.opened ?? simulation?.program?.name ?? '')
  const activeFile = settingUp || pane || !tabs.length ? undefined : path
  const program = simulation?.program
  /** The file with a PIOC program to simulate. */
  const programFile =
    board.id !== 'logica'
      ? undefined
      : activeFile && hasProgram(activeFile, ws.files[activeFile])
        ? activeFile
        : pane === 'waves'
          ? program?.path
          : undefined
  useEffect(() => {
    activeTab.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [activeFile, settingUp, pane, tabs])
  const [side, setSide] = useState(innerWidth > 760 || view === 'git')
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
  const verilogErrors = useVerilogProblems(ws.files, hasCircuit, verilogSources)
  const crossings = circuit?.drawn === ws.files ? circuit.report?.warnings : undefined
  const problems = useMemo(
    () => [
      ...(desktop ? [] : config.diagnostics),
      ...compilerErrors,
      ...[
        ...verilogErrors,
        ...programProblems(programs),
        ...(crossings ?? []).map(({ at, message }): Diagnostic => {
          return { ...at, message: message + '.', severity: 'warning' }
        }),
      ].filter((v) => !compilerErrors.some((c) => c.path === v.path && c.line === v.line)),
    ],
    [config, compilerErrors, verilogErrors, crossings, programs],
  )
  const [menu, setMenu] = useState(false)
  const [compiler] = useState(() => new Compiler())
  const [installing, setInstalling] = useState(false)
  const [offline, setOffline] = useState(false)
  const last = useRef(Promise.resolve())
  const saveError = useRef(false)
  const device = useRef<DeviceHandle>(null)
  const output = useRef<HTMLDivElement>(null)
  const pending = useMemo(() => pendingChanges(ws), [ws.git, ws.files])
  const errorCount = problems.filter((p) => p.severity !== 'warning').length
  const warningCount = problems.length - errorCount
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
        notifyError(e)
      })
  }
  function edit(file: string, text: string) {
    update({ [file]: text })
  }
  function update(changes: ProjectFiles, remove: string[] = [], force = false) {
    const files = { ...current.current.files, ...changes }
    for (const file of remove) {
      if (!isSource(file) || file === main) throw Error('Keep the project entry point.')
      delete files[file]
    }
    if (preview && Object.hasOwn(changes, preview)) editors.pin(preview)
    for (const path of Object.keys(changes)) {
      if (isCircuit(path) && board.id !== 'diretta')
        throw Error('Create a Diretta project to edit circuits.')
      if (!desktop && !validFile(board.runtime, path))
        throw Error('Unsupported project path: ' + path)
    }
    if (
      !desktop &&
      (Object.keys(files).length > 256 || Object.keys(files).filter(isSource).length > 64)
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
    } else if (
      paths.some((p) => isCircuit(p) && Object.hasOwn(files, p) !== Object.hasOwn(ws.files, p))
    )
      setConfig(validateConfig(board, files))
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
        setPane(undefined)
        setExpanded(false)
        setFocus('editor')
      })
      return
    }
    if (!Object.hasOwn(current.current.files, file)) return
    setSettingUp(false)
    setPane(undefined)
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
  function compare(value: Comparison) {
    setComparison(value)
    setPane('comparison')
    setSettingUp(false)
    setExpanded(false)
    if (innerWidth <= 760) setSide(false)
  }
  function closeCompare() {
    setComparison(undefined)
    if (!comparing) return
    setPane(undefined)
    if (tabs.length) setFocus('editor')
  }
  const cancelCheck = () => simulation?.check?.stop?.abort(canceled('Comparison'))
  /** Show a run in the waves, the code and the schematic. */
  function present(next: Recorded, sources = next.files) {
    const { waves, trigger, step } = next
    const all = instances(waves, sources)
    const { program } = next
    const run = { waves, instances: all, ticks: ticks(waves, step), program }
    const { state } = moment
    const again = simulation?.bench === next.bench && simulation?.program?.name === program?.name
    const time = again ? Math.min(state.time, waves.end) : 0
    const signal = next.signal ?? (signalAt(run, state.signal) ? state.signal : firstSignal(run))
    const base = program && 'Unsigned'
    moment.set({ run, signal, base, time: trigger ?? time, playing: false })
    cancelCheck()
    setSimulation(next)
  }
  async function openVcd(file?: File) {
    if (!file) return
    const waves = await openWaves(file)
    const { files } = current.current
    coverage.show(undefined)
    setRerun(undefined)
    present({ opened: file.name, waves, files, exact: true })
    setPane('waves')
    setSettingUp(false)
    setExpanded(false)
  }
  /** The netlist that explains the waves. */
  const waveReport =
    simulation?.report ??
    (simulation && circuit?.drawn && sameCircuit(circuit.drawn, simulation.files)
      ? circuit.report
      : undefined)
  useEffect(() => {
    const { run } = moment.state
    if (!run || !simulation) return
    const { files } = simulation
    const states = waveReport && stateNames(allMachines(waveReport, files), run.instances)
    moment.set({ names: new Map([...listedNames(files, run.instances), ...(states ?? [])]) })
  }, [waveReport?.modules, simulation?.waves])
  /** Open the signals that lead to a result, at the moment that decides it. */
  async function openProof(check: Check) {
    const { files } = proof
    const waves = parse(new TextEncoder().encode(check.trace))
    const sources = { ...(await verilogSources()), ...files }
    const { path, line } = check.at
    const all = instances(waves, sources)
    const moment = { time: 0, before: 0, radix: {} }
    const [named] = lineValues(path, sources[path] ?? '', [line, line], waves, all, moment)
    const register = check.rule?.to.split('.').slice(1).join('.')
    const signal = register ? check.module + '.' + register : named?.signals[0]?.path
    const report = proof.circuits.get(check.module)
    const shown = { proof: check, report, waves, files, signal }
    present({ ...shown, trigger: check.time, exact: true }, sources)
    setPane('waves')
    setSettingUp(false)
    setExpanded(false)
  }
  function closeWaves() {
    cancelCheck()
    coverage.show(undefined)
    setSimulation(undefined)
    setRerun(undefined)
    moment.set({ run: undefined, playing: false })
    if (pane !== 'waves') return
    setPane(undefined)
    if (tabs.length) setFocus('editor')
  }
  function closeCircuit() {
    setCircuit(undefined)
    if (pane !== 'circuit') return
    setPane(undefined)
    if (tabs.length) setFocus('editor')
  }
  function showCircuit() {
    setSettingUp(false)
    setExpanded(false)
    setPane('circuit')
    if (!circuit?.loading && !(circuit?.files && sameCircuit(circuit.files, ws.files)))
      void readCircuit()
  }
  async function readCircuit() {
    setCircuit((old) => ({ ...old, loading: true, error: undefined }))
    // Closing the tab drops the answer.
    const set = (next: NonNullable<typeof circuit>) =>
      setCircuit((old) => old && { ...old, ...next })
    try {
      if (desktop) await ready()
      const snapshot = current.current
      const { files } = snapshot
      const report = await loadReport(
        snapshot,
        (progress) => set({ progress }),
        ({ pins, modules, warnings, ...rest }) =>
          setCircuit(
            (old) =>
              old && {
                ...old,
                report: { ...(old.report ?? rest), pins, modules, warnings },
                drawn: files,
              },
          ),
      )
      set({ report, files, drawn: files, loading: false })
    } catch (e) {
      set({ loading: false, error: (e as Error).message })
    }
  }
  async function capture(settings: CaptureSettings) {
    const recorder = config.capture
    if (!recorder || !device.current || capturing.phase) return
    const { files } = ws
    const stop = new AbortController()
    const progress = (phase: Phase) => setCapturing({ phase, stop })
    progress('waiting')
    try {
      const { samples, trigger, held } = await device.current.talk('recorder', (ask) =>
        record(ask, recorder, settings, stop.signal, progress),
      )
      const signals = recorded(recorder, settings.signals)
      present({
        waves: captureWaves(recorder.hz, signals, samples, settings.every),
        files,
        trigger: trigger === undefined ? trigger : time(recorder.hz, settings.every, trigger),
        step: 1e12 / (recorder.hz / settings.every),
        exact: settings.every === 1,
        ...(settings.every === 1 &&
          !held && {
            recording: { samples, signals: signals.map(({ name }) => name) },
          }),
      })
      setPane('waves')
      setSettingUp(false)
      setExpanded(false)
      setCapturing({})
    } catch (e) {
      setCapturing({ error: (e as Error).message })
    }
  }
  async function capturePins(settings: PinSettings) {
    if (!config.pins || !device.current || capturing.phase) return
    const { files } = ws
    const stop = new AbortController()
    const progress = (phase: Phase) => setCapturing({ phase, stop })
    progress(settings.trigger ? 'waiting' : 'recording')
    try {
      const taken = await device.current.talk('pins', (ask) =>
        recordPins(ask, settings, stop.signal, progress),
      )
      const { hz, every, trigger } = taken
      coverage.show(undefined)
      setRerun(undefined)
      present({
        waves: pinWaves(config.pins, settings.pins, taken),
        files,
        trigger: trigger === undefined ? trigger : time(hz, every, trigger),
        signal: settings.trigger && pinName(config.pins, settings.trigger.pin),
        step: (1e12 * every) / hz,
        exact: true,
        ...(config.pins.pioc.some((pin) => pin && settings.pins.includes(pin)) && {
          pins: { pins: settings.pins, samples: taken.samples, hz, every },
        }),
      })
      setPane('waves')
      setSettingUp(false)
      setExpanded(false)
      setCapturing({})
    } catch (e) {
      setCapturing({ error: (e as Error).message })
    }
  }
  const captureProblem = config.diagnostics.find((d) =>
    d.message.includes('[fabric.capture]'),
  )?.message
  const controlled = capturedSignals(ws.files, config.environment, 'controls')
  const aboutControls =
    !capturedSignals(ws.files, config.environment).length ||
    controlled.some((name) => captureProblem?.includes(name))
  /** Look for a program of the PIOC that does in the simulator what the board did. */
  async function compareProgram(files: ProjectFiles) {
    const { pins } = simulation!
    const start = performance.now()
    try {
      await loadCli()
      const { programs, broken } = listPrograms(files)
      const [problem] = Object.values(broken)
      if (!programs.length) throw Error(problem ?? 'The project has no program for the PIOC.')
      const found = closest(
        programs.map(({ path, name }) => {
          const run = runPioc(files, path, 1, name)
          const waves = parse(new TextEncoder().encode(run.waves))
          return { run, ...comparePins(pins!, config.pins!.pioc, { program: run.program, waves }) }
        }),
      )!
      const { run, ...result } = found
      const program = { name: run.program, path: run.path, lines: run.lines }
      const waves = parse(new TextEncoder().encode(result.waves))
      const at = { trigger: result.time, signal: result.signals[0]?.name ?? 'board.IO0' }
      // The recorder is too slow for the pulses of LEDs.
      const seen = run.wires.filter(({ kind, pin }) => {
        const own = config.pins!.pioc[+pin.slice(2)]
        return kind !== 'leds' && own && pins!.pins.includes(own)
      })
      const wires = [...wireDecoders(seen, 'board'), ...wireDecoders(run.wires, run.program)]
      present({ program, waves, files, exact: true, pins, wires, check: { result }, ...at })
      const status = result.outcome === 'same' ? 'passed' : 'failed'
      setRerun({ status, ms: Math.round(performance.now() - start), output: [result.text] })
    } catch (e) {
      const check = { error: (e as Error).message }
      // While you type, the last result stays.
      setSimulation((old) => (old?.pins === pins && !old?.check?.result ? { ...old!, check } : old))
    }
  }
  /** Look for a simulation that does what the board did. */
  async function compareCapture() {
    const recorder = config.capture
    const { recording, files } = simulation ?? {}
    if (!recorder || !recording || !files || simulation!.check?.progress) return
    const stop = new AbortController()
    // Another capture can take the place of this one.
    const set = (next: Partial<Recorded>) =>
      setSimulation((old) => (old?.recording === recording ? { ...old, ...next } : old))
    const progress = (progress: string) => set({ check: { progress, stop } })
    try {
      if (desktop) await ready()
      const sources = { ...(await verilogSources()), ...files }
      const result = await compareBoard(
        { ...current.current, files },
        sources,
        recording,
        progress,
        stop.signal,
      )
      if (shownWaves.current?.recording !== recording) return
      const next = {
        waves: parse(new TextEncoder().encode(result.waves)),
        files,
        step: 1e12 / recorder.hz,
        exact: true,
        recording,
        trigger: simulation!.trigger,
        check: { result },
      }
      present({ ...next, ...difference(result, recorder.hz) }, sources)
    } catch (e) {
      set({ check: stop.signal.aborted ? undefined : { error: (e as Error).message } })
    }
  }
  /** See whether the circuit that the FPGA tools make does the same as the simulation. */
  async function compareBuilt() {
    if (!simulation?.bench || simulation.check?.progress) return
    const { bench, waves, files } = simulation
    const stop = new AbortController()
    const set = (check: Recorded['check']) =>
      setSimulation((old) => (old?.waves === waves ? { ...old, check } : old))
    try {
      if (desktop) await ready()
      const sources = { ...(await verilogSources()), ...files }
      const progress = (progress: string) => set({ progress, stop })
      const at = { ...current.current, files }
      const result = await checkBuilt(at, sources, bench, progress, stop.signal)
      if (shownWaves.current?.waves !== waves) return
      if (result.waves) presentBuilt(bench, result, files, sources)
      else set({ result })
    } catch (e) {
      set(stop.signal.aborted ? undefined : { error: (e as Error).message })
    }
  }
  /** Show the waves of the simulation with those of the built circuit. */
  function presentBuilt(
    bench: string,
    result: BuiltComparison,
    files: ProjectFiles,
    sources: ProjectFiles,
  ) {
    const waves = parse(new TextEncoder().encode(result.waves!))
    const shown = { bench, waves, files, exact: true, check: { result } }
    present({ ...shown, trigger: result.time, signal: builtSignal(result) }, sources)
  }
  const builtSignal = ({ signals: [signal] }: BuiltComparison) => signal && 'built.' + signal.name
  /** Where a comparison found the board and the simulation to part. */
  const difference = ({ signals: [signal], same }: BoardComparison, hz: number) =>
    signal && { trigger: time(hz, 1, same), signal: signal.name.replace(/\[.*/, '') }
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
  function reveal(next: View) {
    setSide(true)
    setView(next)
    setFocus(next === 'search' || next === 'explorer' ? next : 'view')
  }
  function toggleView(next: View) {
    if (side && view === next) setSide(false)
    else reveal(next)
  }
  function log(line: string) {
    setLines((old) => [...old.slice(-499), line])
  }
  /** The board runs a debug build. Attach to it before it starts. */
  async function attach(image: Build, ask: Ask) {
    const files = compiled.current ?? ws.files
    try {
      const program = await Program.load(image.elf)
      program.ask({ files: Object.keys(files).filter(isCode) })
      const session = new Debugger(ask, program, limits[image.target]!)
      setDebug({ session, files })
      let seen = ''
      session.subscribe(() => {
        const state = session.read()
        if (state.status === 'ended') {
          setDebug((old) => (old?.session === session ? undefined : old))
          if (state.error) notifyError(Error('Debugging ended. ' + state.error))
        }
        if (state.status !== 'stopped') return void (seen = '')
        const call = state.stack[state.index]
        const at = call?.path + ':' + call?.line
        if (seen === at || !call?.path) return
        seen = at
        showStop.current(call.path)
      })
      reveal('debug')
      void session.start(breakpoints.list)
    } catch (e) {
      notifyError(e)
    }
  }
  const showStop = useRef<(path: string) => void>(() => {})
  showStop.current = (file) => {
    if (activeFile !== file && split !== file) open(file, true)
  }
  useEffect(() => {
    const place = () => void debug?.session.setBreakpoints(breakpoints.list, watches)
    place()
    return breakpoints.subscribe(place)
  }, [debug, watches])
  const toggleWatch = (watch: Watch) =>
    setWatches((old) =>
      old.some((w) => w.at === watch.at) ? old.filter((w) => w.at !== watch.at) : [...old, watch],
    )
  async function startDebug() {
    if (running || busy || settingUp) return
    await debug?.session.detach()
    setWatches([])
    if (result?.debug && live()) return setResult({ ...result })
    await build(undefined, false, undefined, true)
  }
  async function build(
    io?: ConsoleIO,
    prepareOnly = false,
    external?: ImageRequest,
    withDebugger = false,
  ) {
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

    const reader = diagnosticReader(diagnose)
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
          reader.read(line)
          report(line)
        },
        external,
        withDebugger,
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
      if (config.live) {
        await loadCli()
        rememberBuild(ws.id, listPrograms(accepted))
      }
      setResult(artifact)
      setCompilerErrors(reader.found)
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
      if (openCircuit.current) void readCircuit()
      return artifact
    } catch (e) {
      report('Build stopped · ' + (e as Error).message)
      if (e instanceof OldSdk)
        notify(e.message, { label: 'Update SDK', run: () => updateSdk(e.sdk) }, true)
      // It has the slowest path of a circuit that is too slow.
      if (openCircuit.current) void readCircuit()
      if (!prepareOnly && files === current.current.files) setCompilerErrors(reader.found)
    } finally {
      io?.signal.removeEventListener('abort', cancel)
      setRunning(false)
    }
  }
  function updateSdk(sdk: Blob) {
    if (current.current.folder)
      return notifyError(Error('This project is now in a folder. Build it with desktop Weirdo.'))
    persist({ ...current.current, sdk })
    notify('Updated the Rust SDK. Build again.')
  }
  /** The project's files, with the circuit and testbenches that the desktop app has not opened. */
  async function verilogSources() {
    const files = { ...current.current.files }
    for (const name of Object.keys(current.current.native?.deferred ?? {}))
      if (isCircuit(name) || isPython(name))
        files[name] = await command<string>('source_file', { id: ws.id, name })
    return files
  }
  function newBench(python = false, from = activeFile) {
    const circuits = Object.keys(current.current.files).filter((k) => isUnit(k) && !isBench(k))
    const file = from && circuits.includes(from) ? from : circuits.length === 1 ? circuits[0] : ''
    if (!file) return void notifyError(Error('Open the circuit to test.'))
    const bench = python ? pythonBenchFor(file) : benchFor(file)
    const write = python ? pythonTestbench : testbench
    try {
      if (!taken(bench)) update({ [bench]: write(file, current.current.files[file]) })
    } catch (e) {
      return void notifyError(e)
    }
    open(bench)
    return bench
  }
  // The run that was asked for, and the one that follows edits.
  const simulating = useRef<AbortController>(undefined)
  const following = useRef<AbortController>(undefined)
  /** Compile and run a testbench. */
  async function runBench(
    bench: string,
    print: (lines: string[]) => void,
    signal: AbortSignal,
    { view = true, cover = view }: { view?: boolean; cover?: boolean } = {},
  ) {
    const reader = diagnosticReader(diagnose)
    const start = performance.now()
    const sources = await verilogSources()
    const { files } = current.current
    const { stopped, waves, covered, circuits } = await runSimulation(
      await prepare(sources, bench),
      (lines) => {
        lines.forEach(reader.read)
        print(lines)
      },
      signal,
      cover,
    )
    const ms = Math.round(performance.now() - start)
    const failed = stopped === 'failed' || reader.found.some((d) => d.severity !== 'warning')
    if (stopped === 'compile') print(['Simulation stopped · Check the code.'])
    else {
      const took = (waves ? formatTime(waves.end, waves.unit) + ' · ' : '') + ms + ' ms'
      if (stopped === 'full')
        print([`Simulation stopped at 64 MB of waves · ${took}. Call $finish to end it.`])
      else print([(failed ? 'Simulation failed · ' : '✓ Simulated ') + took])
    }
    if (files === current.current.files) setCompilerErrors(reader.found)
    if (view && waves?.scopes.length) {
      present({ bench, waves, files, exact: true }, sources)
      coverage.show(covered && coverageReport(circuits, [covered]).report, sources)
    }
    const status = stopped === 'compile' ? 'broken' : failed ? 'failed' : 'passed'
    return { status, ms, shown: !!waves?.scopes.length, covered, circuits } as const
  }
  useFollow(
    ws.files,
    follow && simulation?.bench && !running && !busy ? simulation.files : undefined,
    async () => {
      const bench = simulation!.bench!
      if (!taken(bench) || simulating.current) return
      const output = ['Simulating ' + bench]
      setRerun((old) => ({ output, ms: old?.ms, status: 'running' }))
      const stop = (following.current = new AbortController())
      const slow = setTimeout(() => stop.abort(canceled()), longest)
      try {
        const { status, ms } = await runBench(bench, (lines) => output.push(...lines), stop.signal)
        setRerun({ status, ms, output })
      } catch (e) {
        output.push('Simulation stopped · ' + (e as Error).message)
        setRerun({ status: 'slow', output })
      } finally {
        clearTimeout(slow)
      }
    },
    { benches: true },
  )
  useFollow(ws.files, desktop || circuit?.loading ? undefined : circuit?.drawn, async () => {
    const snapshot = current.current
    try {
      const drawing = await draw(snapshot)
      setCircuit(
        (old) =>
          old?.report && {
            ...old,
            report: { ...old.report, ...drawing },
            drawn: snapshot.files,
          },
      )
    } catch {
      // Problems lists what is wrong with the code.
    }
  })
  /** Run a PIOC program in the simulator, and show its waves. */
  function presentProgram(files: ProjectFiles, done: PiocRun) {
    const { path, lines, program: name } = done
    const waves = parse(new TextEncoder().encode(done.waves))
    const wires = wireDecoders(done.wires, name)
    present({ program: { name, path, lines }, waves, files, exact: true, wires })
  }
  function runProgram(path: string, name?: string) {
    const start = performance.now()
    const { files } = current.current
    const output = ['Simulating ' + (name ?? path)]
    const reader = diagnosticReader(diagnose)
    const print = (lines: string[]) => {
      output.push(...lines)
      lines.join('\n').split('\n').forEach(reader.read)
    }
    let status: Live['status'] = 'broken'
    try {
      const done = runPioc(files, path, cursorLine(), name)
      print([...done.report, ...done.errors])
      presentProgram(files, done)
      status = done.errors.length ? 'failed' : 'passed'
    } catch (e) {
      print([(e as Error).message])
    }
    const ms = Math.round(performance.now() - start)
    output.push(status === 'passed' ? `✓ Simulated in ${ms} ms` : 'Simulation failed')
    setCompilerErrors(reader.found)
    setRerun({ status, ms, output })
    return { status, output }
  }
  async function simulateProgram(path: string) {
    show('Output')
    await loadCli()
    coverage.show(undefined)
    const { status, output } = runProgram(path, pane === 'waves' ? program?.name : undefined)
    setLines(output)
    if (status === 'broken') return output
    setPane('waves')
    setSettingUp(false)
    setExpanded(false)
    return output
  }
  const tried = useRef<ProjectFiles>(undefined)
  useEffect(() => {
    if (!follow || !program || running || busy || rerun?.status === 'slow') return
    if (samePrograms(tried.current ?? simulation!.files, ws.files)) return
    const timer = setTimeout(() => {
      tried.current = current.current.files
      if (simulation!.pins) void compareProgram(current.current.files)
      else runProgram(program.path, program.name)
    }, 200)
    return () => clearTimeout(timer)
  }, [ws.files, program, follow, running, busy])
  async function simulate(create = true, stay = false): Promise<string[] | undefined> {
    if (running || busy || settingUp) return
    if (programFile) return simulateProgram(programFile)
    const names = [...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})]
    const bench =
      chooseBench(names, activeFile, lastBench.current) ??
      (names.some(isBench) && !(activeFile && isUnit(activeFile))
        ? void notifyError(Error('Open the testbench to run.'))
        : create && newBench())
    if (!bench) return
    lastBench.current = bench
    show('Output')
    setRunning(true)
    setLines([])
    setCompilerErrors([])
    following.current?.abort(canceled())
    const stop = (simulating.current = new AbortController())
    const output: string[] = []
    const print = (lines: string[]) => {
      output.push(...lines)
      setLines((old) => [...old, ...lines].slice(-500))
    }
    try {
      print(['Simulating ' + bench])
      const { status, ms, shown } = await runBench(bench, print, stop.signal)
      setRerun({ status, ms, output })
      if (shown) {
        if (!stay) setPane('waves')
        setSettingUp(false)
        setExpanded(false)
      }
    } catch (e) {
      print(['Simulation stopped · ' + (e as Error).message])
    } finally {
      simulating.current = undefined
      setRunning(false)
    }
    return output
  }
  useEffect(() => {
    proof.follow(ws.files)
    coverage.follow(ws.files)
  }, [ws.files])
  const placed = circuit?.files && sameCircuit(circuit.files, ws.files) ? circuit.report : undefined
  useEffect(() => {
    spare.set({
      signals: placed?.chip?.signals ?? [],
      period: 1000 / Math.min(...(placed?.clocks.map((clock) => clock.target) ?? [])),
      all: localStorage.getItem('weirdo:spare') === 'true',
    })
  }, [placed])
  /** Prove the assertions in a file, or in every file. Returns whether nothing fails. */
  async function runProof(
    file: string | undefined,
    clocks: number | undefined,
    print: (line: string) => void,
    signal: AbortSignal,
  ) {
    const start = performance.now()
    const reader = diagnosticReader(diagnose)
    const report = (line: string) => {
      reader.read(line)
      print(line)
    }
    setCompilerErrors([])
    setProving('')
    const what = file === 'weird.toml' ? 'the timing rules' : file
    print('Proving ' + (what ?? 'the assertions of every file'))
    try {
      if (desktop) await ready()
      const { files } = current.current
      proof.start(files)
      const circuit = (found: ProofCircuit) => proof.add(found)
      const check = (found: Check) => {
        proof.show(found)
        if (good(found)) print('✓ ' + found.print)
        else report(found.print)
      }
      const listener = { progress: setProving, print: report, circuit, check }
      await prove(current.current, file, clocks, listener, signal)
      const took = ((performance.now() - start) / 1000).toFixed(1) + ' s'
      const failed = reader.found.some((d) => d.severity !== 'warning')
      if (failed) print('Proof failed · ' + took)
      else if (reader.found.length)
        print('Found no failure, but not everything is proved · ' + took)
      else print('✓ Proved · ' + took)
      if (files === current.current.files) setCompilerErrors(reader.found)
      return { failed, trace: proof.checks.find((c) => c.trace && bad(c)) }
    } finally {
      setProving(undefined)
    }
  }
  /** Change a timing rule, then see whether the circuit keeps to it. */
  async function changeRule(rule: Omit<TimingRule, 'line'>, remove = false) {
    try {
      update(editRule(ws.files, { ...rule, environment: config.environment!, remove }))
      if (!remove && rule.clocks && rule.clocks > 1 && !running && !busy) await checkRules()
    } catch (e) {
      notifyError(e)
    }
  }
  async function checkRules() {
    setRunning(true)
    setLines([])
    following.current?.abort(canceled())
    const stop = (simulating.current = new AbortController())
    try {
      await runProof('weird.toml', undefined, log, stop.signal)
    } catch (e) {
      log('Check stopped · ' + (e as Error).message)
    } finally {
      simulating.current = undefined
      setRunning(false)
    }
  }
  async function startProof() {
    if (running || busy || settingUp) return
    show('Output')
    setRunning(true)
    setLines([])
    following.current?.abort(canceled())
    const stop = (simulating.current = new AbortController())
    // From the waves of a failure, prove the same file again.
    const seen = pane === 'waves' ? simulation?.proof?.at.path : undefined
    const at = activeFile ?? seen ?? ''
    const file = provable(at, ws.files[at] ?? '') ? at : undefined
    try {
      const { trace } = await runProof(file, undefined, log, stop.signal)
      if (trace) await openProof(trace)
      else if (seen) closeWaves()
    } catch (e) {
      log('Proof stopped · ' + (e as Error).message)
    } finally {
      simulating.current = undefined
      setRunning(false)
    }
  }
  function cancel() {
    compiler.cancel()
    simulating.current?.abort(canceled(proving === undefined ? 'Simulation' : 'Proof'))
  }
  async function attempt(fn: () => Promise<void>) {
    setMenu(false)
    clearErrors()
    try {
      await fn()
    } catch (e) {
      if ((e as Error).name !== 'AbortError') notifyError(e)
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
        if (!disposed) notifyError(e)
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
    notify('Saved to ' + dir.name)
  }
  async function saveDraft() {
    if (desktop || current.current.folder) return save()
    await last.current
    if (saveError.current) throw Error('Export the draft before closing this tab.')
    notify(
      'Draft saved in this browser.',
      folderAccess
        ? { label: 'Save in new folder', run: () => void attempt(save) }
        : { label: 'Export ZIP', run: () => void attempt(() => exportZip(current.current)) },
    )
  }
  function newProject(target: Target = board.id, selection: Starter['runtime'] = 'arduino') {
    setMenu(false)
    const id = starterBoards.find((b) => b.id === target)?.id ?? starterBoards[0].id
    const choices = available(id)
    setStarter({ target: id, runtime: choices.includes(selection) ? selection : choices[0] })
    setSettingUp(true)
    setPane(undefined)
    if (innerWidth <= 760) setSide(false)
    setExpanded(false)
    setSetupPanel(false)
    setFocus('project')
  }
  const editable = (file: string) =>
    isSource(file) && file !== main && Object.hasOwn(ws.files, file)
  const taken = (file: string) =>
    [...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})].some(
      (k) => k.toLowerCase() === file.toLowerCase(),
    )
  /** Add a PIOC program, and what the project needs to run it. */
  function newProgram({ path, text, sketch }: (typeof readyPrograms)[number]) {
    if (!taken(path)) {
      const changes: ProjectFiles = { [path]: text }
      const definition = ws.files[board.path]
      if (config.pioc === false && definition !== undefined)
        changes[board.path] = definition.trimEnd() + '\n\n' + piocSection
      // Your own sketch stays as it is. The program says what to add.
      if (ws.files[main] === board.sketch) {
        changes[main] = sketch
        if (config.environment)
          Object.assign(changes, setTool(ws.files, config.environment, 'live', true))
      }
      update(changes)
    }
    open(path)
  }
  function moveFile(file: string, to: string) {
    if (file === to) return
    if (file === main) throw Error('Keep the project entry point.')
    if (!Object.hasOwn(ws.files, file) || !validFile(board.runtime, to) || !isSource(to))
      throw Error('Use a name such as ' + runtime.example + '.')
    if (taken(to) && to.toLowerCase() !== file.toLowerCase())
      throw Error('That filename already exists.')
    update({ [to]: ws.files[file] }, [file])
    open(to)
  }
  function removeFile(file: string) {
    const text = ws.files[file]
    try {
      update({}, [file])
    } catch (e) {
      return notifyError(e)
    }
    notify('Deleted ' + file, {
      label: 'Undo',
      run: () => {
        if (Object.hasOwn(current.current.files, file)) return
        update({ [file]: text })
        open(file)
      },
    })
  }
  function duplicateFile(file: string) {
    const dot = file.lastIndexOf('.')
    const copy = (n: number) => file.slice(0, dot) + '_copy' + (n > 1 ? n : '') + file.slice(dot)
    let n = 1
    while (taken(copy(n))) n++
    try {
      update({ [copy(n)]: ws.files[file] })
      open(copy(n))
    } catch (e) {
      notifyError(e)
    }
  }
  function openSide(file: string) {
    if (!activeFile || !Object.hasOwn(ws.files, file)) open(file)
    if (Object.hasOwn(ws.files, file)) setSplit(file)
  }
  function editName(state?: Editing) {
    if (state) {
      setMenu(false)
      setSide(true)
      setView('explorer')
    }
    setEditing(state)
  }
  const canAddProgram = board.id === 'logica' && board.runtime === 'arduino'
  const canAddCircuit = board.id === 'diretta' && !custom
  const inSimulation =
    !!activeFile && (isHdl(activeFile) || isPython(activeFile) || activeFile === program?.path)
  const newFile = () => editName({ dir: 'src' })
  const example = (state?: Editing) =>
    state && 'dir' in state && state.dir.startsWith('fabric')
      ? state.vhdl
        ? 'blinker.vhd'
        : 'blinker.v'
      : runtime.example
  function submitName(name: string) {
    if (!editing) return
    if ('rename' in editing) {
      moveFile(editing.rename, editing.rename.split('/').slice(0, -1).join('/') + '/' + name)
      return setEditing(undefined)
    }
    // A path from the project's root works in any folder. Verilog belongs in fabric.
    const rooted = /^(src|fabric|libraries|boards)\//.test(name)
    const inFabric = isCircuit('fabric/' + name) || (canAddCircuit && isBench('fabric/' + name))
    const verilog = inFabric && !editing.dir.startsWith('fabric')
    const dir = verilog ? 'fabric' : editing.dir
    const file =
      (rooted ? name : dir + '/' + name) + (editing.vhdl && !/\./.test(name) ? '.vhd' : '')
    if ((isCircuit(file) || isPython(file)) && board.id !== 'diretta')
      throw Error('Create a Diretta project to edit circuits.')
    if (taken(file)) throw Error('That filename already exists.')
    if (!validFile(board.runtime, file))
      throw Error(
        'Use a name such as ' +
          example(editing) +
          (canAddCircuit && !editing.dir.startsWith('fabric') ? ' or fabric/blinker.v' : '') +
          '.',
      )
    if (isHdl(file) && !isBench(file)) update(addCircuit(ws.files, config.environment, file))
    else edit(file, '')
    setEditing(undefined)
    open(file)
  }
  const actions: Actions = {
    workspace: ws,
    update,
    // A shell command reveals the file without moving the prompt into Monaco.
    open(file) {
      setSettingUp(false)
      setPane(undefined)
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
    async simulate(io, testbench, { waves, coverage: cover }) {
      if (running || busy) throw Error('Finish the current operation first.')
      const names = [...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})]
      const benches = matchBenches(names, testbench)
      const failed: string[] = []
      const reached: Covered[] = []
      let circuits: ProjectFiles = {}
      setRunning(true)
      setCompilerErrors([])
      try {
        for (const bench of benches) {
          io.print('Simulating ' + bench)
          const print = (lines: string[]) => io.print(lines.join('\n'))
          const { status, shown, ...run } = await runBench(bench, print, io.signal, {
            view: waves,
            cover: cover || waves,
          })
          circuits = run.circuits
          if (run.covered) reached.push(run.covered)
          if (status !== 'passed') failed.push(bench)
          if (waves && shown) setPane('waves')
        }
      } finally {
        setRunning(false)
      }
      if (cover) io.print(coverageReport(circuits, reached).text)
      if (benches.length > 1 && !failed.length) io.print(benches.length + ' testbenches passed')
      if (benches.length > 1 && failed.length)
        throw Error(
          `${failed.length} of ${benches.length} testbenches failed: ${failed.join(', ')}`,
        )
    },
    async showProgram(io, done, waves) {
      if (done.report.length) io.print(done.report.join('\n'))
      if (waves) {
        presentProgram(current.current.files, done)
        setRerun({ status: done.errors.length ? 'failed' : 'passed', output: done.report })
        setPane('waves')
      }
      if (done.errors.length) throw Error(done.errors.join('\n'))
    },
    async checkBuilt(io, testbench) {
      if (running || busy) throw Error('Finish the current operation first.')
      const names = [...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})]
      const benches = matchBenches(names, testbench)
      const { files } = ws
      let same = true
      setRunning(true)
      try {
        if (desktop) await ready()
        const sources = await verilogSources()
        for (const bench of benches) {
          io.print('Checking ' + bench)
          const result = await checkBuilt(ws, sources, bench, io.print, io.signal)
          io.print(result.text)
          if (!result.waves) continue
          same = false
          presentBuilt(bench, result, files, sources)
          setPane('waves')
        }
      } finally {
        setRunning(false)
      }
      if (!same) throw Error('The built circuit does not do the same as its source.')
    },
    async prove(io, file, clocks) {
      if (running || busy) throw Error('Finish the current operation first.')
      setRunning(true)
      try {
        const { failed } = await runProof(file, clocks, io.print, io.signal)
        if (failed) throw Error('Not everything could be proved.')
      } finally {
        setRunning(false)
      }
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
  function closeCurrent() {
    if (comparing) closeCompare()
    else if (pane === 'circuit') closeCircuit()
    else if (pane) closeWaves()
    else if (settingUp) closeSetup()
    else close(path)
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
  const cursorLine = () => +(cursor.match(/\d+/)?.[0] ?? 1)
  const toggleBreakpoint = () => breakpoints.toggle(path, cursorLine())
  function resumeOrPause() {
    if (debug?.session.read().status === 'stopped') void debug.session.resume()
    else void debug?.session.pause()
  }
  const revealFolder = () => void attempt(() => command<void>('reveal_project', { id: ws.id }))
  const commands: Command[] = [
    { label: 'File: Go to File', keys: shortcut('Mod+P'), run: () => picker() },
    { label: 'File: New Source File', keys: shortcut('Mod+Alt+N'), run: newFile },
    {
      label: 'File: New Project',
      keys: desktop ? shortcut('Mod+Shift+N') : undefined,
      run: () => newProject(),
      disabled: busy || running,
    },
    {
      label: 'File: Open Folder',
      keys: desktop ? shortcut('Mod+O') : undefined,
      run: () => void attempt(folder),
      disabled: !folderAccess || busy || running,
    },
    {
      label: desktop || ws.folder || !folderAccess ? 'File: Save' : 'File: Save in New Folder',
      keys: desktop || ws.folder || !folderAccess ? shortcut('Mod+S') : undefined,
      run: () => void attempt(folderAccess ? save : saveDraft),
    },
    {
      label: 'File: Open Waves (VCD)',
      run: () => void attempt(async () => openVcd(await chooseWaves())),
    },
    { label: 'File: Export ZIP', run: () => void attempt(() => exportZip(ws)) },
    {
      label: 'File: Rename Source File',
      disabled: !activeFile || !editable(path),
      run: () => editName({ rename: path }),
    },
    {
      label: 'File: Duplicate Source File',
      disabled: !activeFile || !isSource(activeFile),
      run: () => duplicateFile(path),
    },
    {
      label: 'File: Delete Source File',
      disabled: !activeFile || !editable(path),
      run: () => removeFile(path),
    },
    { label: 'File: Local History', run: () => reveal('history') },
    ...(desktop
      ? [{ label: 'File: Reveal Project Folder', run: revealFolder }]
      : [{ label: 'File: Rename Project', run: () => setRenaming(true) }]),
    { label: 'File: Show Welcome', run: welcome, disabled: busy || running },
    {
      label: 'File: Close Editor',
      keys: desktop ? shortcut('Mod+W') : undefined,
      run: closeCurrent,
      disabled: !activeFile && !settingUp && !pane,
    },
    {
      label: 'Go to Line',
      keys: shortcut('Ctrl+G'),
      run: () => picker(':'),
      disabled: !activeFile,
    },
    {
      label: 'Go to Symbol',
      keys: shortcut('Mod+Shift+O'),
      run: () => picker('@'),
      disabled: !definitions.length,
    },
    {
      label: 'Go to Next Problem',
      keys: 'F8',
      run: () => nextProblem(1),
      disabled: !problems.length,
    },
    {
      label: 'Go to Previous Problem',
      keys: shortcut('Shift+F8'),
      run: () => nextProblem(-1),
      disabled: !problems.length,
    },
    { label: 'Search: Find in Files', keys: shortcut('Mod+Shift+F'), run: () => reveal('search') },
    { label: 'View: Show Explorer', keys: shortcut('Mod+Shift+E'), run: () => reveal('explorer') },
    { label: 'View: Source Control', keys: shortcut('Ctrl+Shift+G'), run: () => reveal('git') },
    { label: 'View: Assistant (MCP)', run: () => reveal('assistant') },
    { label: 'View: Board Pinout', run: () => reveal('pins'), disabled: !!custom },
    { label: 'View: Toggle Side Bar', keys: shortcut('Mod+B'), run: () => setSide(!side) },
    { label: 'View: Toggle Panel', keys: shortcut('Mod+J'), run: togglePanel },
    { label: 'View: Show Terminal', keys: shortcut('Ctrl+`'), run: () => show('Terminal') },
    { label: 'View: Show Problems', keys: shortcut('Mod+Shift+M'), run: () => show('Problems') },
    { label: 'View: Show Output', run: () => show('Output') },
    { label: 'View: Show Serial', run: () => show('Serial') },
    {
      label: 'View: Toggle Split Editor',
      keys: shortcut('Mod+\\'),
      disabled: !activeFile,
      run: () => setSplit(split ? undefined : path),
    },
    { label: 'View: Toggle Word Wrap', keys: shortcut('Alt+Z'), run: () => setWrap(!wrap) },
    {
      label: 'View: Next Editor',
      keys: shortcut('Mod+Shift+]'),
      run: () => neighbor(1),
      disabled: tabs.length < 2,
    },
    {
      label: 'View: Previous Editor',
      keys: shortcut('Mod+Shift+['),
      run: () => neighbor(-1),
      disabled: tabs.length < 2,
    },
    {
      label: 'View: Reopen Closed Editor',
      run: () => open(editors.lastClosed),
      disabled: !editors.lastClosed,
    },
    {
      label: 'View: Keep Editor Open',
      run: () => editors.pin(path),
      disabled: !activeFile || preview !== path,
    },
    ...colorModes.map((value) => ({
      label: 'View: Color Mode: ' + modeNames[value],
      run: () => setMode(value),
    })),
    {
      label: 'Weirdo: Build Project',
      keys: shortcut('Mod+Shift+' + binding.toUpperCase()),
      run: () => void build(),
      disabled: running || busy || settingUp,
    },
    {
      label: 'Weirdo: Cancel Build',
      run: cancel,
      disabled: !running,
    },
    {
      label: 'Weirdo: Review Upload',
      keys: desktop ? shortcut('Mod+Shift+U') : undefined,
      run: () => device.current?.review(),
      disabled: busy || running || settingUp || !result || !live(),
    },
    {
      label: 'Debug: Start Debugging',
      disabled: !canDebug || running || busy || settingUp,
      run: () => void startDebug(),
    },
    {
      label: 'Debug: Stop Debugging',
      keys: shortcut('Shift+F5'),
      disabled: !debug,
      run: () => void debug?.session.detach(),
    },
    {
      label: 'Debug: Continue or Pause',
      keys: 'F5',
      disabled: !debug,
      run: resumeOrPause,
    },
    { label: 'Debug: Step Over', keys: 'F10', disabled: !debug, run: () => debug?.session.over() },
    { label: 'Debug: Step Into', keys: 'F11', disabled: !debug, run: () => debug?.session.into() },
    {
      label: 'Debug: Step Out',
      keys: shortcut('Shift+F11'),
      disabled: !debug,
      run: () => debug?.session.out(),
    },
    {
      label: 'Debug: Toggle Breakpoint',
      keys: 'F9',
      disabled: !canDebug || !activeFile || !isCode(activeFile),
      run: toggleBreakpoint,
    },
    {
      label: 'Debug: Run to the Cursor',
      disabled: !debug || !activeFile || !isCode(activeFile),
      run: () => void debug?.session.to(path, cursorLine()),
    },
    {
      label: 'Weirdo: Choose Board and Runtime',
      run: () => newProject(board.id, board.runtime),
      disabled: busy || running,
    },
    {
      label: 'FPGA: New Verilog Circuit',
      disabled: !canAddCircuit,
      run: () => editName({ dir: 'fabric' }),
    },
    {
      label: 'FPGA: New VHDL Circuit',
      disabled: !canAddCircuit,
      run: () => editName({ dir: 'fabric', vhdl: true }),
    },
    {
      label: 'FPGA: Add a Block…',
      disabled: !canAddCircuit,
      run: () => picker('>FPGA: Add Block '),
    },
    ...library.map(({ name, path, summary, text }) => ({
      label: 'FPGA: Add Block ' + name,
      detail: summary,
      disabled: !canAddCircuit,
      extra: true,
      run() {
        if (!taken(path)) edit(path, text)
        open(path)
      },
    })),
    {
      label: 'FPGA: Format Verilog',
      keys: shortcut('Shift+Alt+F'),
      disabled: !activeFile || !isHdl(activeFile) || isVhdl(activeFile),
      run: () => editor.current?.format(),
    },
    { label: 'FPGA: New Testbench', disabled: !hasCircuit, run: () => void newBench() },
    {
      label: 'FPGA: New Python Testbench',
      disabled: !hasCircuit,
      run: () => void newBench(true),
    },
    {
      label: 'FPGA: Simulate',
      disabled: !hasCircuit || running || busy || settingUp,
      run: () => void simulate(),
    },
    {
      label: 'PIOC: New Program…',
      detail: 'Add a program for the second processor',
      disabled: !canAddProgram,
      run: () => picker('>PIOC: New Program '),
    },
    ...readyPrograms.map((program) => ({
      label: 'PIOC: New Program ' + program.name,
      detail: program.summary,
      disabled: !canAddProgram,
      extra: true,
      run: () => newProgram(program),
    })),
    {
      label: 'PIOC: Simulate Program',
      disabled: !programFile || running || busy || settingUp,
      run: () => void simulate(),
    },
    {
      label: 'PIOC: Change Program on the Board',
      disabled: !config.pioc,
      run: () => reveal('live'),
    },
    {
      label: clocks ? 'PIOC: Hide Clocks Beside Lines' : 'PIOC: Show Clocks Beside Lines',
      disabled: board.id !== 'logica',
      run: () => setClocks(!clocks),
    },
    {
      label: 'PIOC: Show Assembly',
      disabled: !config.pioc,
      run: () => reveal('live'),
    },
    {
      label: 'FPGA: Prove Assertions',
      disabled: !hasCircuit || running || busy || settingUp,
      run: () => void startProof(),
    },
    {
      label: 'FPGA: Play or Pause Waves',
      disabled: !simulation,
      run: () => moment.set({ playing: !moment.state.playing }),
    },
    { label: 'FPGA: Next Clock', keys: 'F10', disabled: !simulation, run: () => moment.step(1) },
    {
      label: 'FPGA: Previous Clock',
      keys: 'F9',
      disabled: !simulation,
      run: () => moment.step(-1),
    },
    { label: 'FPGA: Show Circuit', disabled: !canInspect || settingUp, run: showCircuit },
    {
      label: 'Preferences: Open Settings',
      keys: shortcut('Mod+,'),
      run: () => reveal('settings'),
    },
    { label: 'Help: Keyboard Shortcuts', run: () => setShortcuts(true) },
    { label: 'Help: Show All Commands', keys: shortcut('Mod+Shift+P'), run: () => picker('>') },
  ]
  useEffect(() => {
    if (!desktop) return
    return menuActions((name) => {
      if (name === 'palette') return picker('>')
      if (name === 'reveal') return revealFolder()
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
        simulate: 'FPGA: Simulate',
        prove: 'FPGA: Prove Assertions',
        cancel: 'Weirdo: Cancel Build',
        upload: 'Weirdo: Review Upload',
        serial: 'View: Show Serial',
        problems: 'View: Show Problems',
        terminal: 'View: Show Terminal',
        output: 'View: Show Output',
        settings: 'Preferences: Open Settings',
        shortcuts: 'Help: Keyboard Shortcuts',
        close: 'File: Close Editor',
        export: 'File: Export ZIP',
        waves: 'File: Open Waves (VCD)',
        welcome: 'File: Show Welcome',
        explorer: 'View: Show Explorer',
        search: 'Search: Find in Files',
        source: 'View: Source Control',
        assistant: 'View: Assistant (MCP)',
        history: 'File: Local History',
        pinout: 'View: Board Pinout',
        sidebar: 'View: Toggle Side Bar',
        panel: 'View: Toggle Panel',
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
    if (e.isComposing || document.querySelector('dialog[open], .context-menu')) return
    const k = e.key.toLowerCase()
    if (k === 'escape' && quick === undefined) {
      setMenu(false)
      clearErrors()
      if (side && innerWidth <= 760 && !menu && !editing && !e.defaultPrevented) {
        closeSidebar()
        return
      }
      if (settingUp && (e.target as HTMLElement)?.closest?.('.new-project')) closeSetup()
      if (editing) setFocus('editor')
      return
    }
    const command = e.ctrlKey || e.metaKey
    const inTerminal = (e.target as HTMLElement)?.closest?.('.terminal-host')
    const shift = e.shiftKey
    if (inTerminal && e.ctrlKey && !e.metaKey && !shift && e.code !== 'Backquote') return
    if (k === 'f1' || (command && k === 'p' && !e.altKey)) picker(k === 'f1' || shift ? '>' : '')
    else if (quick !== undefined) return
    else if (k === 'f8') nextProblem(shift ? -1 : 1)
    else if (k === 'f9' && !shift && canDebug && activeFile && isCode(activeFile))
      toggleBreakpoint()
    else if (debug && k === 'f5' && shift) void debug.session.detach()
    else if (debug && k === 'f5') resumeOrPause()
    else if (debug && k === 'f11') void (shift ? debug.session.out() : debug.session.into())
    else if (debug && k === 'f10' && !(simulation && (pane || inSimulation)))
      void debug.session.over()
    else if ((k === 'f9' || k === 'f10') && simulation && !shift) moment.step(k === 'f9' ? -1 : 1)
    else if (e.ctrlKey && e.code === 'Backquote') {
      if (panelOpen && panel === 'Terminal' && inTerminal) togglePanel()
      else show('Terminal')
    } else if (e.altKey && !command && !shift && e.code === 'KeyZ' && !inTerminal) setWrap(!wrap)
    else if (!command) return
    else if (k === 's' && !e.altKey && !shift) void attempt(saveDraft)
    else if (e.code === 'KeyN' && e.altKey) newFile()
    else if ((k === binding && shift) || (k === 'enter' && !shift && !e.altKey)) void build()
    else if (k === ',') reveal('settings')
    else if (k === 'o' && shift) picker('@')
    else if (k === 'j' && !shift) togglePanel()
    else if (k === 'b' && !e.altKey && !shift) setSide(!side)
    else if (k === 'e' && shift) reveal('explorer')
    else if (k === 'f' && shift) reveal('search')
    else if (k === 'g' && shift && e.ctrlKey) reveal('git')
    else if (k === '\\' && !shift && activeFile) setSplit(split ? undefined : path)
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
      cancel()
      clearActions()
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
        (!panelOpen ? 'panel-hidden ' : '') +
        (dropping ? 'dropping' : '')
      }
      onDragOverCapture={(e) => {
        if (!e.dataTransfer.types.includes('Files')) return
        e.preventDefault()
        e.stopPropagation()
        setDropping(true)
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) setDropping(false)
      }}
      onDropCapture={(e) => {
        const [file] = e.dataTransfer.files
        if (!file) return
        e.preventDefault()
        e.stopPropagation()
        setDropping(false)
        void attempt(() => openVcd(file))
      }}
    >
      <header className={hasProof ? 'crowded' : undefined}>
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
            <ProjectMenu
              ws={ws}
              busy={busy || running}
              create={(target) => newProject(target)}
              openFolder={folderAccess ? () => void attempt(folder) : undefined}
              save={folderAccess ? () => void attempt(save) : undefined}
              rename={() => {
                setMenu(false)
                setRenaming(true)
              }}
              reveal={revealFolder}
              exportProject={() => void attempt(() => exportZip(ws))}
              welcome={welcome}
              go={(p) => void attempt(() => go(p))}
            />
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
          <kbd>{shortcut('Mod+P')}</kbd>
        </button>
        {quick !== undefined && (
          <QuickOpen
            key={quick}
            initial={quick}
            files={[...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})]}
            current={activeFile}
            commands={commands}
            symbols={definitions}
            open={open}
            go={jumpTo}
            close={closePicker}
          />
        )}
        <div className="grow" />
        <button
          className="layout-icon"
          aria-pressed={side}
          title={'Toggle side bar (' + shortcut('Mod+B') + ')'}
          onClick={() => setSide(!side)}
        >
          <PanelLeft size={16} />
        </button>
        <button
          className="layout-icon"
          aria-pressed={panelOpen}
          title={'Toggle panel (' + shortcut('Mod+J') + ')'}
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
          onDebug={(image, ask) => void attach(image, ask)}
          onSerial={setSerial}
          show={() => show('Serial')}
        />
        {canDebug && (
          <button
            className="tool"
            aria-label="Debug"
            disabled={running || busy || settingUp}
            onClick={() => void startDebug()}
            title="Run the program line by line on the board"
          >
            <Bug size={15} />
            <span>Debug</span>
          </button>
        )}
        {(hasCircuit || programFile) && (
          <button
            className="tool"
            aria-label="Simulate"
            disabled={running || busy || settingUp}
            onClick={() => void simulate()}
            title={
              programFile
                ? 'Run the PIOC program on your computer and show its waves'
                : 'Run the open testbench and show its waves'
            }
          >
            <AudioWaveform size={15} />
            <span>Simulate</span>
          </button>
        )}
        {hasProof && (
          <button
            className="tool"
            aria-label="Prove"
            disabled={running || busy || settingUp}
            onClick={() => void startProof()}
            title="Check the assertions for every possible input"
          >
            <ShieldCheck size={15} />
            <span>Prove</span>
          </button>
        )}
        <button
          className="primary tool"
          disabled={busy || settingUp}
          onClick={() => (running ? cancel() : void build())}
          title={'Build (' + shortcut('Mod+Shift+' + binding.toUpperCase()) + ')'}
        >
          {running ? (
            <>
              <Square size={14} />
              Cancel
            </>
          ) : (
            <>
              <Play size={14} fill="currentColor" />
              Build
            </>
          )}
        </button>
      </header>
      <nav ref={activity} className="activity" aria-label="Activity bar">
        {(
          [
            ['explorer', 'Explorer', Files, 'Mod+Shift+E'],
            ['search', 'Search', SearchIcon, 'Mod+Shift+F'],
            ['git', 'Source Control', GitBranch, 'Ctrl+Shift+G'],
            ...(config.pins ? ([['capture', 'Capture', Activity, '']] as const) : []),
            ...(config.pioc ? ([['live', 'PIOC', Radio, '']] as const) : []),
            ...(canDebug ? ([['debug', 'Debug', Bug, '']] as const) : []),
            ['assistant', 'Assistant (MCP)', Bot, ''],
          ] as const
        ).map(([key, label, Icon, keys]) => (
          <button
            key={key}
            title={label + (keys && ' (' + shortcut(keys) + ')')}
            aria-label={label}
            aria-pressed={side && view === key}
            onClick={() => toggleView(key)}
          >
            <Icon />
            {key === 'git' && pending > 0 && (
              <span className="badge" title={pending + ' changed files'}>
                {pending > 99 ? '99+' : pending}
              </span>
            )}
            {key === 'live' && livePioc.session && <span className="badge dot" title="Connected" />}
            {key === 'debug' && debug && <span className="badge dot" title="Debugging" />}
            {key === 'assistant' && paired && <span className="badge dot" title="Connected" />}
          </button>
        ))}
        <div className="grow" />
        <button
          aria-label="Command Palette"
          title={'Command Palette (' + shortcut('Mod+Shift+P') + ')'}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => picker('>')}
        >
          <SquareChevronRight />
        </button>
        <button
          title="Settings"
          aria-pressed={side && view === 'settings'}
          onClick={() => toggleView('settings')}
        >
          <SettingsIcon />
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
        <div className="side-view" ref={searchPane} hidden={view !== 'search'}>
          <Search files={ws.files} go={jumpTo} replace={(changes) => update(changes, [], true)} />
        </div>
        <div className="side-view" hidden={view === 'search'}>
          <Assistant
            ws={ws}
            current={() => current.current}
            problems={problems}
            visible={view === 'assistant'}
            paired={setPaired}
            compare={compare}
            closeCompare={closeCompare}
            reveal={() => reveal('assistant')}
            build={() => build()}
            simulate={async () => (hasCircuit ? simulate(false) : undefined)}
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
          {view === 'settings' ? (
            <>
              <div className="row">
                <h3>Settings</h3>
              </div>
              <Settings
                font={font}
                setFont={setFont}
                wrap={wrap}
                setWrap={setWrap}
                minimap={minimap}
                setMinimap={setMinimap}
                binding={binding}
                setBinding={setBinding}
                showShortcuts={() => setShortcuts(true)}
              />
            </>
          ) : view === 'git' ? (
            <Suspense fallback={<p className="p-3">Opening source control…</p>}>
              <Git
                ws={ws}
                current={() => current.current}
                compare={compare}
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
          ) : view === 'capture' && config.pins ? (
            <>
              <div className="row">
                <h3>Capture</h3>
              </div>
              <PinCapture
                project={ws.id}
                recorder={config.pins}
                setOn={(on) =>
                  attempt(async () => {
                    setCapturing({})
                    update(setTool(ws.files, config.environment!, 'capture', on))
                  })
                }
                {...capturing}
                start={(settings) => void capturePins(settings)}
                stop={() => capturing.stop?.abort()}
              />
            </>
          ) : view === 'live' && config.pioc ? (
            <>
              <div className="row">
                <h3>PIOC</h3>
              </div>
              <LivePanel
                on={!!config.live}
                setOn={(on) =>
                  attempt(async () => update(setTool(ws.files, config.environment!, 'live', on)))
                }
                serial={!!serial}
                connect={() => attempt(async () => device.current?.talk('live', async () => {}))}
                live={livePioc}
                programs={programs.programs}
                path={path}
                line={cursorLine()}
                go={jumpTo}
              />
            </>
          ) : view === 'debug' && canDebug ? (
            <DebugView
              session={debug?.session}
              limits={limits[board.id]!}
              breakpoints={breakpoints}
              watches={watches}
              watch={toggleWatch}
              start={running || busy || settingUp ? undefined : () => void startDebug()}
              go={jumpTo}
            />
          ) : view === 'pins' || view === 'history' ? (
            <>
              <div className="row">
                <h3>{view === 'pins' ? 'Pinout' : 'Local history'}</h3>
                <button title="Back to files" onClick={() => reveal('explorer')}>
                  <X size={16} />
                </button>
              </div>
              {view === 'pins' ? (
                <Pinout board={board} files={ws.files} go={jumpTo} />
              ) : (
                <History
                  ws={ws}
                  main={main}
                  compare={compare}
                  restore={(edits, remove) => {
                    update(edits, remove, true)
                    open(main)
                    reveal('explorer')
                    notify('Restored an earlier version.')
                  }}
                />
              )}
            </>
          ) : view === 'explorer' ? (
            <Explorer
              ws={ws}
              path={activeFile}
              problems={problems}
              open={open}
              openSide={openSide}
              editing={editing}
              edit={editName}
              submit={submitName}
              example={example(editing)}
              editable={editable}
              move={(file, to) => {
                try {
                  moveFile(file, to)
                } catch (e) {
                  notifyError(e)
                }
              }}
              remove={removeFile}
              duplicate={duplicateFile}
              reveal={desktop ? revealFolder : undefined}
              copied={(file) => notify('Copied ' + file)}
              go={jumpTo}
            />
          ) : null}
        </div>
        <section className="board">
          <div className="flex justify-between">
            <h3>Target board</h3>
            <button hidden={!!custom} onClick={() => reveal(view === 'pins' ? 'explorer' : 'pins')}>
              {view === 'pins' ? 'Files' : 'Pinout'}
            </button>
          </div>
          <div className="flex gap-4 items-center">
            {!custom && <img src={board.picture} alt={boardName} />}
            <div>
              <strong className="truncate block" title={boardName}>
                {boardName}
              </strong>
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
            onClick={openDocs(notifyError)}
            target="_blank"
            rel="noreferrer"
          >
            <BookOpen size={15} />
            {boardName} guide
          </a>
          {canInspect && (
            <button className="circuit-link" disabled={settingUp} onClick={showCircuit}>
              <Cpu size={15} />
              Circuit
            </button>
          )}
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
          {comparison && (
            <div ref={comparing ? activeTab : null} className={comparing ? 'active' : ''}>
              <button
                title={comparison.path}
                onClick={() => {
                  setSettingUp(false)
                  setPane('comparison')
                }}
              >
                <GitCompareArrows size={15} />
                {comparison.title}
              </button>
              <button title="Close comparison" onClick={closeCompare}>
                <X size={14} />
              </button>
            </div>
          )}
          {circuit && (
            <div
              ref={pane === 'circuit' ? activeTab : null}
              className={pane === 'circuit' ? 'active' : ''}
            >
              <button title="The circuit's pins, space, speed and schematic" onClick={showCircuit}>
                <Cpu size={15} />
                Circuit
              </button>
              <button title="Close circuit" onClick={closeCircuit}>
                <X size={14} />
              </button>
            </div>
          )}
          {simulation && (
            <div
              ref={pane === 'waves' ? activeTab : null}
              className={pane === 'waves' ? 'active' : ''}
            >
              <button
                title={
                  simulation.proof
                    ? `${simulation.proof.at.path}:${simulation.proof.at.line} ${simulation.proof.text}`
                    : 'Waves from ' + (wavesName || 'the board')
                }
                onClick={() => {
                  setSettingUp(false)
                  setPane('waves')
                }}
              >
                <AudioWaveform size={15} />
                {simulation.proof
                  ? proofName(simulation.proof)
                  : simulation.bench
                    ? stem(simulation.bench) + ' waves'
                    : simulation.program
                      ? simulation.program.name + ' waves'
                      : (simulation.opened ?? 'Captured waves')}
              </button>
              <button title="Close waves" onClick={closeWaves}>
                <X size={14} />
              </button>
            </div>
          )}
          {starter && (
            <div ref={settingUp ? activeTab : null} className={settingUp ? 'active' : ''}>
              <button
                onClick={() => {
                  setSettingUp(true)
                  setPane(undefined)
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
        {comparison && comparing && (
          <>
            <div className="crumb">
              <span>{comparison.path}</span>
              <button className="ml-auto mr-3" onClick={() => open(comparison.path)}>
                Open file
              </button>
            </div>
            <div className="flex grow min-h-0">
              <Suspense fallback={<p className="p-6">Opening comparison…</p>}>
                <Diff {...comparison} fontSize={font} />
              </Suspense>
            </div>
          </>
        )}
        {circuit && pane === 'circuit' && (
          <Suspense fallback={<p className="p-6">Opening the circuit…</p>}>
            <Circuit
              report={circuit.report}
              files={circuit.drawn ?? ws.files}
              file={path}
              stale={
                !circuit.files || sameCircuit(circuit.files, ws.files)
                  ? ''
                  : desktop
                    ? 'The circuit changed.'
                    : 'Speed and space are from before your edit.'
              }
              loading={!!circuit.loading}
              measuring={!!circuit.loading && !circuit.files}
              error={circuit.error ?? ''}
              progress={circuit.progress ?? ''}
              moment={moment}
              simulate={() => void simulate(true, true)}
              matches={
                (follow && !desktop) ||
                (!!simulation && !!circuit.drawn && sameCircuit(circuit.drawn, simulation.files))
              }
              exact={!!simulation?.exact}
              spare={spare}
              capture={{
                project: ws.id,
                signals: capturedSignals(ws.files, config.environment),
                setSignals: (signals) => {
                  setCapturing({})
                  update(captureSignals(ws.files, config.environment!, signals))
                },
                recorder: config.capture,
                problem: aboutControls ? undefined : captureProblem,
                ...capturing,
                start: (settings) => void capture(settings),
                stop: () => capturing.stop?.abort(),
              }}
              controls={{
                controls: controlled,
                setControls: (controls) => {
                  setCapturing({})
                  update(captureSignals(ws.files, config.environment!, controls, 'controls'))
                },
                recorder: config.capture,
                problem: aboutControls ? captureProblem : undefined,
                talk: async (use) => device.current?.talk('recorder', use),
              }}
              rules={{
                rules: config.rules ?? [],
                setRule: (rule, remove) => void changeRule(rule, remove),
                check: running || busy || settingUp ? undefined : () => void checkRules(),
                proof,
                open: (check) => void openProof(check),
                go: (line) => jumpTo({ path: 'weird.toml', line, column: 1, length: 0 }),
              }}
              refresh={() => void readCircuit()}
              go={jumpTo}
            />
          </Suspense>
        )}
        {simulation && pane === 'waves' && (
          <Suspense fallback={<p className="p-6">Opening waves…</p>}>
            <Waves
              key={wavesName + (simulation.check?.result?.waves ? ' compared' : '')}
              moment={moment}
              waves={simulation.waves}
              bench={wavesName}
              trigger={simulation.trigger}
              wires={simulation.wires}
              stale={
                simulation.bench || program
                  ? sameCircuit(simulation.files, ws.files, true) &&
                    samePrograms(simulation.files, ws.files)
                    ? ''
                    : follow
                      ? rerun?.status === 'broken'
                        ? 'From before the last edit.'
                        : ''
                      : 'Source changed. Simulate again.'
                  : simulation.opened || sameCircuit(simulation.files, ws.files)
                    ? ''
                    : 'The circuit changed since.'
              }
              check={
                simulation.recording && config.capture
                  ? {
                      ...simulation.check,
                      label: 'Compare',
                      title: 'See whether your code does the same in a simulation',
                      compare: () => void compareCapture(),
                      cancel: cancelCheck,
                      show: () => {
                        const result = simulation.check!.result as BoardComparison
                        const at = difference(result, config.capture!.hz)
                        if (at) moment.set({ time: at.trigger, signal: at.signal, playing: false })
                      },
                    }
                  : simulation.pins
                    ? {
                        ...simulation.check,
                        label: 'Compare',
                        title: 'See whether the PIOC program does the same in a simulation',
                        compare: () => void compareProgram(ws.files),
                        cancel: cancelCheck,
                        show: () => {
                          const result = simulation.check!.result as PinComparison
                          const signal = result.signals[0]?.name
                          moment.set({ time: result.time, signal, playing: false })
                        },
                      }
                    : simulation.bench && hasCircuit
                      ? {
                          ...simulation.check,
                          label: 'Check build',
                          title: 'See whether the circuit that the FPGA tools build does the same',
                          compare: () => void compareBuilt(),
                          cancel: cancelCheck,
                          show: () => {
                            const result = simulation.check!.result as BuiltComparison
                            const signal = builtSignal(result)
                            moment.set({ time: result.time, signal, playing: false })
                          },
                        }
                      : undefined
              }
              save={() =>
                download(
                  simulation.opened ??
                    (wavesName ? stem(wavesName).replaceAll(':', '-') : 'capture') + '.vcd',
                  simulation.waves.bytes,
                )
              }
            />
          </Suspense>
        )}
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
        {!settingUp && !pane && !tabs.length && (
          <div className="empty-editor">
            <button onClick={() => picker()}>
              Go to file <kbd>{shortcut('Mod+P')}</kbd>
            </button>
            <button onClick={newFile}>
              New source file <kbd>{shortcut('Mod+Alt+N')}</kbd>
            </button>
            <button onClick={() => picker('>')}>
              Show all commands <kbd>F1</kbd>
            </button>
          </div>
        )}
        {activeFile && (
          <div className="crumb">
            <button onClick={() => reveal('explorer')}>{ws.name}</button>
            <ChevronRight size={12} />
            <button title="Go to file" onClick={() => picker()}>
              {path.split('/').join(' / ')}
            </button>
            {readOnly(path) && (
              <span className="locked" title="The browser SDK pins this file">
                <LockKeyhole size={12} />
                Read-only
              </span>
            )}
            <button
              className="ml-auto mr-2"
              title="Toggle split editor"
              aria-pressed={!!split}
              onClick={() => setSplit(split ? undefined : path)}
            >
              <Columns2 size={15} />
            </button>
          </div>
        )}
        <div className="relative grow min-h-0" style={{ display: activeFile ? 'flex' : 'none' }}>
          <div className="relative flex-1 min-w-0">
            <Suspense fallback={<p className="p-6">Opening editor…</p>}>
              <Editor
                fontSize={font}
                wrap={wrap}
                minimap={minimap}
                dark={dark}
                symbols={definitions}
                go={jumpTo}
                ref={editor}
                path={path}
                files={ws.files}
                onEdit={edit}
                problems={problems}
                jump={jump}
                moment={moment}
                proof={proof}
                coverage={coverage}
                spare={spare}
                openProof={openProof}
                breakpoints={canDebug ? breakpoints : undefined}
                session={debug?.session}
                clocks={clocks ? programs : undefined}
                onCursor={setCursor}
              />
            </Suspense>
          </div>
          {split && (
            <div className="split-pane">
              <div className="split-title">
                <FileIcon path={split} />
                <span className="truncate">{split}</span>
                <button title="Close split" onClick={() => setSplit(undefined)}>
                  <X size={14} />
                </button>
              </div>
              <div className="relative grow">
                <Suspense>
                  <Editor
                    symbols={definitions}
                    go={jumpTo}
                    pane="right"
                    fontSize={font}
                    wrap={wrap}
                    minimap={minimap}
                    dark={dark}
                    path={split}
                    files={ws.files}
                    onEdit={edit}
                    problems={problems}
                    moment={moment}
                    proof={proof}
                    coverage={coverage}
                    spare={spare}
                    openProof={openProof}
                    breakpoints={canDebug ? breakpoints : undefined}
                    session={debug?.session}
                    clocks={clocks ? programs : undefined}
                    onCursor={setCursor}
                  />
                </Suspense>
              </div>
            </div>
          )}
        </div>
        {debug && (
          <DebugBar
            session={debug.session}
            stale={Object.keys({ ...debug.files, ...ws.files }).some(
              (file) => isCode(file) && debug.files[file] !== ws.files[file],
            )}
            stop={() => void debug.session.detach()}
            go={jumpTo}
          />
        )}
        {simulation && (pane ? pane !== 'comparison' : inSimulation) && (
          <MomentBar
            moment={moment}
            report={waveReport}
            reading={circuit?.loading ? circuit.progress || 'Reading the circuit…' : undefined}
            exact={simulation.exact}
            coverage={coverage}
            trigger={simulation.trigger}
            live={
              simulation.bench || program
                ? {
                    on: follow,
                    toggle: () => setFollow(!follow),
                    status: rerun?.status ?? 'passed',
                    ms: rerun?.ms,
                    open: () => {
                      if (rerun) setLines(rerun.output)
                      show('Output')
                    },
                  }
                : undefined
            }
            problem={circuit?.error}
            read={
              canInspect ? () => (circuit?.error ? showCircuit() : void readCircuit()) : undefined
            }
            waves={pane === 'waves' ? undefined : () => setPane('waves')}
            go={jumpTo}
          />
        )}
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
              {k === 'Problems' && problems.length > 0 && <small>{problems.length}</small>}
            </button>
          ))}
          <div className="grow" />
          {panel === 'Output' && (
            <>
              <button
                title="Copy output"
                disabled={!lines.length}
                onClick={() =>
                  void navigator.clipboard
                    .writeText(lines.join('\n'))
                    .then(() => notify('Copied the build output.'), notifyError)
                }
              >
                <Copy size={14} />
              </button>
              <button title="Clear output" disabled={!lines.length} onClick={() => setLines([])}>
                <Trash2 size={14} />
              </button>
            </>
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
                const point = line.startsWith('✓') ? undefined : diagnose(line)[0]
                const check = proof.checks.find((c) => c.trace && line.endsWith(c.print))
                const waves = check && (
                  <button className="line-waves" onClick={() => void openProof(check)}>
                    <AudioWaveform size={13} />
                    Waves
                  </button>
                )
                if (
                  point &&
                  (Object.hasOwn(ws.files, point.path) ||
                    Object.hasOwn(ws.native?.deferred ?? {}, point.path))
                )
                  return (
                    <div key={i} className="source-row">
                      <button
                        className={
                          'source-line ' + (point.severity === 'warning' ? 'warning' : 'failure')
                        }
                        title="Open this line"
                        onClick={() => jumpTo(point)}
                      >
                        {line}
                      </button>
                      {waves}
                    </div>
                  )
                return (
                  <div
                    key={i}
                    className={
                      line.startsWith('✓')
                        ? 'success source-row'
                        : /error(\[\w+\])?:|^(Build|Simulation|Proof) (stopped|failed)/.test(line)
                          ? 'failure'
                          : /warning(\[\w+\])?:/.test(line)
                            ? 'warning'
                            : ''
                    }
                  >
                    {line}
                    {waves}
                  </div>
                )
              })}
              {running && (
                <div className="progress">
                  <LoaderCircle size={15} className="animate-spin" /> {proving}
                </div>
              )}
              <div role="status">
                {result &&
                  !running &&
                  (!canProgram(board.id) ? (
                    desktopAvailable ? (
                      <>
                        Build complete. To upload, use {uploadBrowsers(board.id)} on a computer, or
                        import your project ZIP into <DesktopLink>Weirdo for desktop</DesktopLink>
                        {supportedOnWindows(board.id, board.runtime) ? '.' : ' on macOS or Linux.'}
                      </>
                    ) : (
                      `Build complete. To upload, export the project and open it in ${uploadBrowsers(board.id)} on a computer.`
                    )
                  ) : ram ? (
                    'Build complete. Select Run… to review a temporary upload.'
                  ) : (
                    'Build complete. Select Flash… to review what will be replaced.'
                  ))}
              </div>
              {result && (
                <div className="artifacts">
                  {canProgram(board.id) && (
                    <button
                      className="tool primary"
                      disabled={busy || running || !live()}
                      onClick={() => device.current?.review()}
                    >
                      Review upload <ArrowRight size={14} />
                    </button>
                  )}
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
          {panel === 'Problems' && <Problems problems={problems} go={jumpTo} />}
          {panel === 'Terminal' && ws.native && !ws.native.trusted && (
            <div className="output">
              <p>
                <LockKeyhole size={15} /> Trust this project to open a terminal
              </p>
              <span>Builds and shells can run code from this folder.</span>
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
          {errorCount}
          {warningCount > 0 && (
            <>
              <TriangleAlert size={13} />
              {warningCount}
            </>
          )}
        </button>
        <HardDrive size={13} />
        <div role="status" className="truncate" title={status}>
          {status}
        </div>
        {paired && <button onClick={() => reveal('assistant')}>MCP connected</button>}
        {changed(ws) && <button onClick={() => attempt(save)}>Save to folder</button>}
        <div className="grow" />
        {desktop ? (
          <Updates disabled={busy || running || settingUp} welcome={welcome} />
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
            <span>{languageOf(path).label}</span>
          </>
        )}
      </footer>
      {ws.recovery && desktop && (
        <Suspense>
          <Conflict
            ws={ws}
            finish={({ files, deferred }) => {
              saveError.current = false
              clearErrors()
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
      {shortcuts && <Shortcuts commands={commands} close={() => setShortcuts(false)} />}
      {renaming && (
        <RenameProject
          name={ws.name}
          save={(name) => persist({ ...current.current, name })}
          close={() => setRenaming(false)}
        />
      )}
    </main>
  )
}
