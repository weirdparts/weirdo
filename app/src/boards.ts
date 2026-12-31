import rustStarters from '../rust-starters.json'
import pythonProject from '../../web/compiler/micropython/weird.toml?raw'
import pythonSketch from '../../crates/weirdo/src/templates/diretta.py?raw'
import logicaSketch from '../../web/tutorial/logica.cpp?raw'
import logicaProject from '../../web/compiler/logica/weird.toml?raw'
import logicaBoard from '../../web/compiler/logica/boards/logica.toml?raw'
import logicaPhoto from '../../docs/public/pinouts/logica.webp'
import direttaSketch from '../../web/compiler/diretta/src/main.cpp?raw'
import direttaProject from '../../web/compiler/diretta/weird.toml?raw'
import direttaBoard from '../../web/compiler/diretta/boards/diretta.toml?raw'
import direttaPhoto from '../../docs/public/pinouts/diretta.webp'

export const boards = {
  logica: {
    id: 'logica',
    runtime: 'arduino',
    name: 'Logica',
    chip: 'CH32X035G8U6',
    arch: 'RV32IMC',
    flashKiB: 60,
    picture: logicaPhoto,
    sketch: logicaSketch,
    project: logicaProject,
    path: 'boards/logica.toml',
    config: logicaBoard,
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
/** Browsers that can upload. Logica's loader needs WebUSB, which Firefox lacks. */
export const uploadBrowsers = (target: Target) =>
  target === 'diretta' ? 'Chrome, Edge or Firefox 151 or later' : 'Chrome or Edge'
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

export const starterBoards = Object.values(boards)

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
