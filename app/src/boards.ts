import rustStarters from '../rust-starters.json'
import pythonProject from '../../web/compiler/micropython/weird.toml?raw'
import pythonSketch from '../../crates/weirdo/src/templates/diretta.py?raw'
import chiareSketch from '../../web/tutorial/chiare.cpp?raw'
import chiareProject from '../../web/compiler/chiare/weird.toml?raw'
import chiareBoard from '../../web/compiler/chiare/boards/chiare.toml?raw'
import chiarePhoto from '../../docs/public/pinouts/chiare-v1.webp'
import direttaSketch from '../../web/compiler/diretta/src/main.cpp?raw'
import direttaProject from '../../web/compiler/diretta/weird.toml?raw'
import direttaBoard from '../../web/compiler/diretta/boards/diretta.toml?raw'
import direttaPhoto from '../../docs/public/pinouts/diretta-v1.webp'

export const boards = {
  chiare: {
    id: 'chiare',
    runtime: 'arduino',
    name: 'Chiare',
    chip: 'CH32X035G8U6',
    arch: 'RV32IMC',
    flashKiB: 60,
    picture: chiarePhoto,
    sketch: chiareSketch,
    project: chiareProject,
    path: 'boards/chiare.toml',
    config: chiareBoard,
  },
  diretta: {
    id: 'diretta',
    runtime: 'arduino',
    name: 'Diretta',
    chip: 'AG32VF303KCU6',
    arch: 'RV32IMAC',
    flashKiB: 36,
    picture: direttaPhoto,
    sketch: direttaSketch,
    project: direttaProject,
    path: 'boards/diretta.toml',
    config: direttaBoard,
  },
} as const
export type Target = keyof typeof boards
export const runtimes = {
  arduino: {
    label: 'Arduino',
    description: 'C++ sketches',
    main: 'src/main.cpp',
    example: 'helpers.h',
    cargo: false,
  },
  rust: {
    label: 'Rust',
    description: 'Bare-metal Rust',
    main: 'src/main.rs',
    example: 'helpers.rs',
    cargo: true,
  },
  embassy: {
    label: 'Embassy',
    description: 'Async Rust',
    main: 'src/main.rs',
    example: 'helpers.rs',
    cargo: true,
  },
  micropython: {
    label: 'MicroPython',
    description: 'Python scripts',
    main: 'src/main.py',
    example: 'helpers.py',
    cargo: false,
  },
} as const
export type Runtime = keyof typeof runtimes

export function available(target: Target) {
  return (Object.keys(runtimes) as Runtime[]).filter(
    (r) => r !== 'micropython' || target === 'diretta',
  )
}

// Keep every project readable, including browser ZIPs, but only offer new
// projects that the installed toolchain can build on this host.
export const windowsDesktop = import.meta.env.MODE === 'desktop' && navigator.platform === 'Win32'
export const starterBoards = Object.values(boards).filter(
  (b) => !windowsDesktop || b.id === 'chiare',
)
export function supportedOnWindows(target: Target, runtime: Runtime) {
  return target === 'chiare' && (runtime === 'rust' || runtime === 'embassy')
}
export function starterRuntimes(target: Target): Runtime[] {
  return available(target).filter(
    (runtime) => !windowsDesktop || supportedOnWindows(target, runtime),
  )
}

export function starter(target: Target, runtime: Runtime): Record<string, string> {
  const board = boards[target]
  if (runtime === 'rust' || runtime === 'embassy') return { ...rustStarters[target][runtime] }
  if (!available(target).includes(runtime)) throw Error('Unsupported board and runtime.')
  return {
    'weird.toml': runtime === 'micropython' ? pythonProject : board.project,
    [board.path]: board.config,
    [runtimes[runtime].main]: runtime === 'micropython' ? pythonSketch : board.sketch,
  }
}

export type Profile = { target: Target; runtime: Runtime }
export function pack({ target, runtime }: Profile) {
  const board = boards[target]
  const project = starter(target, runtime)['weird.toml']
  return { ...board, runtime, project }
}
export type Pack = ReturnType<typeof pack>

export function resolveBoard(ws: { profile: Profile }) {
  return pack(ws.profile)
}
