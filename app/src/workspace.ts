import { desktop, openNative, command, type Folder, type Scan } from './desktop/bridge'
import { openDB } from 'idb'
import { zipSync, unzipSync, strToU8 } from 'fflate'
import sdkUrl from '../rust-sdk.zip?url'
import {
  available,
  boards,
  pack,
  type Profile,
  starter,
  runtimes,
  type Target,
  type Runtime,
} from './boards'
import { isCircuit } from './verilog/files'
import { loadCli, inspectProject, validateConfig } from './cli'
export type Files = Record<string, string>
export type Snapshot = { saved: number; files: Files; revision: number }
export type Workspace = {
  native?: Folder
  recovery?: boolean
  history?: Snapshot[]
  git?: import('./Git').Checkout
  id: string
  name: string
  files: Files
  profile: Profile
  saved: number
  revision: number
  folder?: FileSystemDirectoryHandle
  baseline?: Files
  sdk?: Blob
}

export const validSource = /^src\/(?:[a-zA-Z0-9_-]+\/){0,8}[a-zA-Z0-9_-]+\.(cpp|h|hpp|ino)$/
export const validLibrary =
  /^libraries\/[a-zA-Z0-9_-]+\/(?:(?:LICENSE|COPYING|NOTICE|License|license)(?:\.(?:txt|md|TXT|MD))?|library\.properties|src\/(?:[a-zA-Z0-9_-]+\/)*[a-zA-Z0-9_.-]+\.(?:cpp|h|hpp))$/
export const validPython = /^src\/[a-zA-Z_][a-zA-Z0-9_]*\.py$/
export const validVerilog =
  /^(?:src|fabric)\/(?:[a-zA-Z_][a-zA-Z_0-9]*\/){0,8}[a-zA-Z_][a-zA-Z_0-9]*\.(?:s?vh?|vhdl?|hex|mem)$|^fabric\/(?:[a-zA-Z_][a-zA-Z_0-9]*\/){0,8}[a-zA-Z_][a-zA-Z_0-9]*\.py$/
/** The project's own sources, which it can add, rename and delete. */
export const isSource = (path: string) => /^(src|fabric)\//.test(path)
export const validProjectFile = (k: string) =>
  validSource.test(k) ||
  /^src\/[a-zA-Z0-9_-]+\.(?:asm|rs|inc|txt)$/.test(k) ||
  validLibrary.test(k) ||
  k === 'weird.toml' ||
  k === 'weird.lock'
export const isConfig = (path: string) =>
  path === 'weird.toml' || /^boards\/(logica|diretta)\.toml$/.test(path)
export const readOnly = (path: string) =>
  !desktop &&
  !isConfig(path) &&
  (path.endsWith('.toml') || path.endsWith('.lock') || !path.includes('/'))
export function validFile(runtime: Runtime, path: string) {
  if (
    desktop &&
    ['Cargo.toml', 'Cargo.lock', 'build.rs', 'README.md', 'memory.x', 'link.x'].includes(path)
  )
    return true
  if (isConfig(path) || validVerilog.test(path)) return true
  if (runtime === 'micropython') return validPython.test(path)
  if (runtimes[runtime].cargo)
    return /^src\/(?:[A-Za-z_][A-Za-z_0-9]*\/){0,8}[A-Za-z_][A-Za-z_0-9]*\.rs$/.test(path)
  return validProjectFile(path)
}

export function entry(runtime: Runtime, files: Files) {
  if (runtime === 'arduino' && !Object.hasOwn(files, 'src/main.cpp')) {
    if (Object.hasOwn(files, 'src/main.ino')) return 'src/main.ino'
    const tab = Object.keys(files)
      .filter((p) => p.endsWith('.ino'))
      .sort()[0]
    if (tab) return tab
  }
  return runtimes[runtime].main
}
export function sources(files: Files, runtime: Runtime, roots: string[] = []) {
  if (runtimes[runtime].cargo)
    return Object.fromEntries(
      Object.entries(files).filter(([name]) => name.endsWith('.rs') && name.startsWith('src/')),
    )
  if (runtime === 'micropython')
    return Object.fromEntries(Object.entries(files).filter(([name]) => validPython.test(name)))
  const active = Object.entries(files).filter(
    ([k]) =>
      validSource.test(k) ||
      (validLibrary.test(k) && roots.some((root) => k.startsWith(root + '/src/'))),
  )
  for (const root of roots)
    if (!active.some(([path]) => path.startsWith(root + '/src/')))
      throw Error('Missing C++ sources in ' + root + '/src')
  return Object.fromEntries(active)
}
const db = openDB('weirdware-ide', 1, {
  upgrade(db) {
    db.createObjectStore('projects', { keyPath: 'id' })
  },
})
function supported(ws: Workspace) {
  const profile = ws.profile
  return (
    profile &&
    Object.hasOwn(boards, profile.target) &&
    available(profile.target).includes(profile.runtime)
  )
}
export const recent = async (): Promise<Workspace[]> =>
  (await (await db).getAll('projects')).filter(supported).sort((a, b) => b.saved - a.saved)
export async function load(id: string): Promise<Workspace> {
  await loadCli()
  const stored = await (await db).get('projects', id)
  if (!stored)
    throw Error('This project is not in this browser. Open the folder or choose a recent project.')
  if (!supported(stored))
    throw Error('This draft has no supported board and runtime. Open a current project folder.')
  if (desktop) {
    const disk = await openNative({ id })
    if (stored.recovery) return { ...stored, native: disk.native }
    const live = { ...stored, ...disk, revision: stored.revision, saved: stored.saved }
    await (await db).put('projects', live)
    return live
  }
  return stored
}
export async function desktopProject(
  options: Parameters<typeof openNative>[0],
  persistent = false,
) {
  const ws = await openNative(options)
  const database = await db
  const prev: Workspace | undefined = await database.get('projects', ws.id)
  if (prev?.recovery) return { ...prev, native: ws.native }
  if (persistent) {
    const files = {
      ...ws.files,
      'weird.toml': ws.files['weird.toml'].replace(
        '[env.prototype]',
        '[env.prototype]\nboot = "ag32-usb"',
      ),
    }
    await command('save_project', { id: ws.id, files, base: ws.files })
    ws.files = ws.baseline = files
    ws.native.board = await command<Folder['board']>('inspect_project', { id: ws.id })
  }
  const next = { ...ws, revision: (prev?.revision ?? 0) + 1, history: prev?.history }
  await database.put('projects', next)
  return next
}
export async function refreshDesktop(ws: Workspace) {
  const { files, deferred } = await command<Scan>('disk_files', {
    id: ws.id,
    loaded: Object.keys(ws.files),
  })
  if (
    JSON.stringify(deferred) === JSON.stringify(ws.native?.deferred) &&
    Object.keys(files).length === Object.keys(ws.files).length &&
    Object.entries(files).every(([k, v]) => ws.files[k] === v)
  )
    return
  return {
    ...ws,
    native: { ...ws.native!, deferred },
    files,
    baseline: files,
    revision: ws.revision + 1,
    saved: Date.now(),
  }
}

export class DiskConflict extends Error {
  constructor(
    readonly base: Files | undefined,
    cause: unknown,
  ) {
    super(String(cause))
  }
}
export async function store(ws: Workspace) {
  const tx = (await db).transaction('projects', 'readwrite')
  const current: Workspace | undefined = await tx.store.get(ws.id)
  if (current && current.revision !== ws.revision - 1)
    throw Error('Newer changes in another tab. Export a copy before reloading.')
  if (ws.native && current) {
    // Keep a recovery journal across a crash, failed write or conflicting edit.
    const base = current.recovery ? current.baseline : current.files
    const changed = ws.files !== ws.baseline
    if (changed) {
      await tx.store.put({ ...ws, baseline: base, recovery: true })
      await tx.done
      try {
        await command('save_project', { id: ws.id, files: ws.files, base })
      } catch (error) {
        // The queued revision may have been created before earlier writes
        // finished. Use the exact baseline checked by the native writer.
        throw new DiskConflict(base, error)
      }
      await (await db).put('projects', { ...ws, baseline: ws.files, recovery: false })
      return
    }
  }
  await tx.store.put(ws)
  await tx.done
}

// Checkpoint before the first edit in each burst. Explicit batch operations
// always create a recovery point. Keep source only, never copies of the SDK.
export function checkpoints(ws: Workspace, force: boolean) {
  const prior = ws.history ?? []
  if (!force && prior.length && Date.now() - ws.saved < 3000 && Date.now() - prior[0].saved < 30000)
    return prior
  const next = [{ files: ws.files, saved: ws.saved, revision: ws.revision }, ...prior].slice(0, 30)
  let size = 0
  return next.filter((item, index) => {
    size += Object.values(item.files).reduce((n, f) => n + f.length, 0)
    return index === 0 || size <= 4 * 1024 * 1024
  })
}
export function changed(ws: Workspace) {
  return (
    !!ws.folder &&
    [...Object.keys(ws.files), ...Object.keys(ws.baseline ?? {})].some(
      (k) => ws.baseline?.[k] !== ws.files[k],
    )
  )
}

/** A project came with another SDK than `sdk`, which this browser builds with. */
export class OldSdk extends Error {
  constructor(
    readonly sdk: Blob,
    message: string,
  ) {
    super(message)
  }
}
export async function checkRustSdk(ws: Workspace) {
  const { target, runtime } = ws.profile
  const base = starter(target, runtime)
  for (const path of ['Cargo.toml', 'build.rs', '.cargo/config.toml']) {
    if (ws.files[path] !== base[path])
      throw Error(
        path + ' differs from the browser SDK. Export the project to build with desktop Weirdo.',
      )
  }
  if (ws.files['Cargo.lock'] !== undefined)
    throw Error(
      'The browser SDK cannot verify Cargo.lock. Use desktop Weirdo for pinned Cargo projects.',
    )
  const response = await fetch(sdkUrl)
  if (!response.ok || !ws.sdk) throw Error('Missing Rust SDK. Reload the IDE.')
  const sdk = await response.blob()
  const current = new Uint8Array(await sdk.arrayBuffer())
  const saved = new Uint8Array(await ws.sdk.arrayBuffer())
  if (saved.length === current.length && saved.every((v, i) => v === current[i])) return
  // The folder has its own copy of the SDK, which the browser never overwrites.
  if (ws.folder)
    throw Error(
      'This folder uses another Rust SDK. Build it with desktop Weirdo or create a new project.',
    )
  throw new OldSdk(
    sdk,
    'This draft uses another Rust SDK. Update its SDK to build here, or export it for desktop Weirdo.',
  )
}

async function* sourceFiles(
  dir: FileSystemDirectoryHandle,
  prefix: string,
  depth = 0,
): AsyncGenerator<[string, FileSystemFileHandle]> {
  for await (const [name, handle] of dir.entries()) {
    if (handle.kind === 'directory') {
      if (depth >= 8 || !/^[-A-Za-z0-9_]+$/.test(name))
        throw Error('Unsupported source directory: ' + prefix + name)
      yield* sourceFiles(handle, prefix + name + '/', depth + 1)
    } else yield [prefix + name, handle]
  }
}
async function* projectSources(root: FileSystemDirectoryHandle) {
  yield* sourceFiles(await root.getDirectoryHandle('src'), 'src/')
  const fabric = await root.getDirectoryHandle('fabric').catch((e) => {
    if (e.name !== 'NotFoundError') throw e
  })
  if (fabric) yield* sourceFiles(fabric, 'fabric/')
}
async function readFolder(folder: FileSystemDirectoryHandle) {
  const read = async (path: string) => (await (await fileAt(folder, path)).getFile()).text()
  const project = await read('weird.toml')
  await loadCli()
  const src = await folder.getDirectoryHandle('src')
  let profile: Profile
  try {
    const { target, runtime } = inspectProject(project)
    profile = { target, runtime }
  } catch (error) {
    // A broken manifest can still be repaired when its files identify
    // one unambiguous starter. Never follow a path from invalid TOML.
    const names = []
    for await (const name of (await folder.getDirectoryHandle('boards')).keys())
      if (name === 'logica.toml' || name === 'diretta.toml') names.push(name)
    if (names.length !== 1) throw error
    const target = names[0] === 'logica.toml' ? 'logica' : 'diretta'
    const candidates: Runtime[] = []
    for await (const name of src.keys()) {
      if ((name === 'main.cpp' || name.endsWith('.ino')) && !candidates.includes('arduino'))
        candidates.push('arduino')
      else if (name === 'main.py') candidates.push('micropython')
      else if (name === 'main.rs') {
        const cargo = await read('Cargo.toml')
        candidates.push(cargo === starter(target, 'embassy')['Cargo.toml'] ? 'embassy' : 'rust')
      }
    }
    if (candidates.length !== 1) throw error
    profile = { target, runtime: candidates[0] }
  }
  const board = pack(profile)
  const path = board.path
  const files: Files = { 'weird.toml': project, [path]: await read(path) }
  if (validateConfig(board, files).wrongBoard)
    throw Error('The board configuration must match the ' + board.name + ' starter chip and ID.')
  for await (const [key, handle] of projectSources(folder)) {
    if ((isCircuit(key) && board.id !== 'diretta') || !validFile(board.runtime, key))
      throw Error('Unsupported source file: ' + key)
    const file = await handle.getFile()
    if (file.size > 1024 * 1024 || Object.keys(files).length >= 66)
      throw Error('Limit of 64 source files up to 1 MiB each.')
    files[key] = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
  }
  const main = entry(board.runtime, files)
  if (!Object.hasOwn(files, main)) throw Error('Missing ' + main)
  async function optional(path: string) {
    try {
      return await read(path)
    } catch (e) {
      if (e instanceof DOMException && e.name === 'NotFoundError') return
      throw e
    }
  }
  if (runtimes[board.runtime].cargo) {
    for (const path of Object.keys(starter(board.id, board.runtime))) {
      if (!Object.hasOwn(files, path)) files[path] = await read(path)
    }
    const cargoLock = await optional('Cargo.lock')
    if (cargoLock !== undefined) files['Cargo.lock'] = cargoLock
    return { files, profile }
  }
  const lock = await optional('weird.lock')
  if (lock !== undefined) files['weird.lock'] = lock
  async function library(dir: FileSystemDirectoryHandle, prefix: string, depth: number) {
    if (depth > 12) throw Error('Library folders are nested too deeply.')
    for await (const [name, handle] of dir.entries()) {
      const path = prefix + '/' + name
      if (handle.kind === 'directory') {
        if (depth !== 1 || name === 'src') await library(handle, path, depth + 1)
      } else if (validLibrary.test(path)) {
        const file = await handle.getFile()
        if (file.size > 1024 * 1024 || Object.keys(files).length >= 256)
          throw Error('Library exceeds browser project limits.')
        files[path] = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
      } else if (depth >= 2) throw Error('Unsupported library source: ' + path)
    }
  }
  const libs = await folder.getDirectoryHandle('libraries').catch((e) => {
    if (e.name !== 'NotFoundError') throw e
  })
  if (board.runtime === 'micropython' && (libs || lock !== undefined))
    throw Error('Use flat Python modules under src/ without a library directory or lock.')
  if (libs) await library(libs, 'libraries', 0)
  if (new Set(Object.keys(files).map((k) => k.toLowerCase())).size !== Object.keys(files).length)
    throw Error('Project filenames must differ by more than case.')
  return { files, profile }
}

export async function importedProject(name: string, files: Files, git?: Workspace['git']) {
  await loadCli()
  const { target, runtime } = inspectProject(files['weird.toml'])
  const template = starter(target, runtime)
  if (!files['boards/' + target + '.toml'] || !(entry(runtime, files) in files))
    throw Error('Missing board file or main source at repository root.')
  if (
    Object.keys(files).some(
      (k) =>
        (isCircuit(k) && target !== 'diretta') ||
        (!validFile(runtime, k) && !Object.hasOwn(template, k)),
    )
  )
    throw Error('Unsupported project files. Use the desktop CLI.')
  if (
    Object.keys(files).length > 256 ||
    new Set(Object.keys(files).map((k) => k.toLowerCase())).size !== Object.keys(files).length
  )
    throw Error('Check project size and filenames.')
  return create(name, undefined, target, runtime, false, { files, git })
}
const zipLimit = 32 * 1024 * 1024
export async function importZip(file: File, updateSdk = false) {
  if (file.size > zipLimit) throw Error('Choose a project ZIP up to 32 MiB.')
  let size = 0
  let entries: Record<string, Uint8Array>
  try {
    entries = unzipSync(new Uint8Array(await file.arrayBuffer()), {
      filter: ({ name, originalSize }) => {
        if (name.endsWith('/') || /(^|\/)(__MACOSX|\.git|target|\.DS_Store)(\/|$)/.test(name))
          return false
        size += originalSize
        if (size > zipLimit) throw Error('This ZIP expands to more than 32 MiB.')
        return true
      },
    })
  } catch (e) {
    if ((e as Error).message.startsWith('This ZIP')) throw e
    throw Error('Could not read this ZIP. Choose a project exported from Weirdo.')
  }
  // GitHub and most archivers wrap a project in one folder.
  const manifest = Object.keys(entries)
    .filter((p) => /^(?:[^/]+\/)?weird\.toml$/.test(p))
    .sort((a, b) => a.length - b.length)[0]
  if (!manifest) throw Error('This ZIP has no weird.toml at the top of the project.')
  const root = manifest.slice(0, -'weird.toml'.length)
  const vendor: Record<string, Uint8Array> = {}
  const files: Files = {}
  const skipped: string[] = []
  for (const [name, bytes] of Object.entries(entries)) {
    if (!name.startsWith(root)) continue
    const path = name.slice(root.length)
    if (path.startsWith('vendor/weird-hal/')) vendor[path] = bytes
    else if (
      /^(src|fabric|libraries|boards|vendor)\//.test(path) ||
      ['weird.toml', 'weird.lock', 'Cargo.toml', 'Cargo.lock', 'build.rs'].includes(path) ||
      path === '.cargo/config.toml'
    )
      try {
        files[path] = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
      } catch {
        throw Error(path + ' is not a text file. Open this project in desktop Weirdo.')
      }
    else skipped.push(path)
  }
  if (Object.keys(vendor).length && !updateSdk) {
    const response = await fetch(sdkUrl)
    if (!response.ok) throw Error('Missing Rust starter SDK. Reload the IDE.')
    const sdk = await response.blob()
    const current = await sdkFiles(sdk)
    if (
      Object.keys(vendor).length !== Object.keys(current).length ||
      !Object.entries(current).every(
        ([path, bytes]) =>
          vendor[path]?.length === bytes.length && bytes.every((v, i) => vendor[path][i] === v),
      )
    )
      throw new OldSdk(
        sdk,
        'This project uses another Rust SDK. Update its SDK, which replaces vendor/weird-hal, or open it in desktop Weirdo.',
      )
  }
  const name = file.name.replace(/( \(\d+\))?\.zip$/i, '') || 'imported-project'
  return { ws: await importedProject(name, files), skipped }
}

export async function renameProject(id: string, name: string) {
  const tx = (await db).transaction('projects', 'readwrite')
  const ws: Workspace | undefined = await tx.store.get(id)
  if (!ws) throw Error('This project is no longer in the list.')
  await tx.store.put({ ...ws, name, revision: ws.revision + 1 })
  await tx.done
}
// Forgets the draft and its history. Files in a folder stay in place.
export async function removeProject(id: string) {
  await (await db).delete('projects', id)
  sessionStorage.removeItem('weirdo:tabs:' + id)
}

// One-click starters skip the project name field. Keep repeat visits distinguishable.
export async function createStarter(target: Target, runtime: Runtime) {
  const base = target + '-' + (runtime === 'arduino' ? 'blink' : runtime)
  const names = new Set((await recent()).map((ws) => ws.name))
  let name = base
  for (let suffix = 2; names.has(name); suffix++) name = base + '-' + suffix
  return create(name, undefined, target, runtime)
}

export async function create(
  name: string,
  folder?: FileSystemDirectoryHandle,
  target: Target = 'logica',
  runtime: Runtime = 'arduino',
  persistent = false,
  imported?: { files: Files; git?: Workspace['git'] },
  chooseParent = false,
) {
  if (desktop) return desktopProject({ starter: [name, target, runtime], chooseParent }, persistent)
  let files = imported?.files ?? starter(target, runtime)
  if (persistent && target === 'diretta' && runtime === 'rust')
    files['weird.toml'] = files['weird.toml'].replace(
      '[env.prototype]',
      '[env.prototype]\nboot = "ag32-usb"',
    )
  let profile: Profile = { target, runtime }
  let previous: Workspace | undefined
  if (folder) {
    for (const other of await recent())
      if (other.folder && (await folder.isSameEntry(other.folder))) {
        previous = other
        break
      }
    if (previous && changed(previous)) return previous
    ;({ files, profile } = await readFolder(folder))
  }
  // Pin the SDK in the draft. Updating the app must never change the SDK
  // that accompanies a previously created project on export.
  let sdk: Blob | undefined
  if (runtimes[profile.runtime].cargo) {
    const response = await fetch(sdkUrl)
    if (!response.ok) throw Error('Missing Rust starter SDK. Reload the IDE.')
    sdk = await response.blob()
    if (folder) {
      // Only import this SDK's files. Never overwrite local vendor edits.
      for (const [path, expected] of Object.entries(await sdkFiles(sdk))) {
        const actual = await (await fileAt(folder, path)).getFile()
        if (
          actual.size !== expected.length ||
          !new Uint8Array(await actual.arrayBuffer()).every((v, i) => expected[i] === v)
        )
          throw Error(
            'Local Rust SDK differs from the browser starter at ' +
              path +
              '. Open it in desktop Weirdo.',
          )
      }
    }
  }
  const ws: Workspace = {
    sdk,
    git: imported?.git ?? previous?.git,
    history: previous?.history,
    profile,
    id: previous?.id ?? crypto.randomUUID(),
    name,
    files,
    revision: (previous?.revision ?? 0) + 1,
    saved: Date.now(),
    folder,
    baseline: folder ? files : undefined,
  }
  await store(ws)
  return ws
}

async function sdkFiles(sdk: Blob) {
  const files = unzipSync(new Uint8Array(await sdk.arrayBuffer()))
  if (
    !files['vendor/weird-hal/Cargo.toml'] ||
    Object.keys(files).some(
      (path) =>
        !path.startsWith('vendor/weird-hal/') ||
        path.includes('\\') ||
        path.split('/').some((s) => !s || s === '..' || s === '.'),
    )
  )
    throw Error('Invalid Rust starter SDK.')
  return files
}

async function fileAt(root: FileSystemDirectoryHandle, path: string, create = false) {
  const parts = path.split('/')
  let dir = root
  for (const part of parts.slice(0, -1)) dir = await dir.getDirectoryHandle(part, { create })
  return dir.getFileHandle(parts.at(-1)!, { create })
}

export async function saveFolder(ws: Workspace, folder: FileSystemDirectoryHandle) {
  if ((await folder.requestPermission({ mode: 'readwrite' })) !== 'granted')
    throw Error('Folder access denied. Your draft is still here.')
  if (!ws.folder) {
    for await (const _ of folder.keys()) throw Error('Pick an empty folder for this new project.')
  }
  if (ws.folder) {
    for await (const [key] of projectSources(folder))
      if (!Object.hasOwn(ws.files, key) && !Object.hasOwn(ws.baseline ?? {}, key))
        throw Error('New source on disk. Reopen the folder before saving.')
  }
  // Check the full set before writing. A conflict in one file leaves the others alone.
  const removed = Object.keys(ws.baseline ?? {}).filter((path) => !Object.hasOwn(ws.files, path))
  async function checkRemoved(path: string) {
    if (!isSource(path) || !validFile(ws.profile.runtime, path))
      throw Error('Cannot remove ' + path)
    const file = await (await fileAt(folder, path)).getFile()
    if ((await file.text()) !== ws.baseline?.[path])
      throw Error(path + ' changed on disk. Draft kept.')
  }
  for (const path of removed) await checkRemoved(path)
  const pending: [string, string][] = []
  for (const [path, text] of Object.entries(ws.files)) {
    let previous: string | undefined
    try {
      previous = await (await (await fileAt(folder, path)).getFile()).text()
    } catch (e) {
      if (!(e instanceof DOMException && e.name === 'NotFoundError')) throw e
    }
    if (previous === text) continue
    if (previous !== ws.baseline?.[path])
      throw Error(path + ' changed on disk. Draft kept. Export a copy to compare.')
    pending.push([path, text])
  }
  if (ws.sdk && !ws.folder) {
    for (const [path, bytes] of Object.entries(await sdkFiles(ws.sdk))) {
      const file = await fileAt(folder, path, true)
      const writer = await file.createWritable()
      await writer.write(bytes.slice())
      await writer.close()
    }
  }
  for (const [path, text] of pending) {
    const file = await fileAt(folder, path, true)
    const writer = await file.createWritable()
    await writer.write(text)
    await writer.close()
    if ((await (await file.getFile()).text()) !== text) throw Error('Could not verify ' + path)
  }
  for (const path of removed) {
    await checkRemoved(path)
    const parts = path.split('/')
    const name = parts.pop()!
    let dir = folder
    for (const part of parts) dir = await dir.getDirectoryHandle(part)
    await dir.removeEntry(name)
  }
}

// Exactly one file chosen by the user. A command line path never grants
// directory access or changes the draft.
export async function chooseInput(filename: string, limit: number) {
  const name = filename.replace(/^\.\//, '')
  if (!/^[\w-][\w.-]*$/.test(name)) throw Error('Specify a filename without a directory.')
  if (!window.showOpenFilePicker) throw Error('This browser cannot choose local files.')
  const [handle] = await window.showOpenFilePicker({ multiple: false })
  const file = await handle.getFile()
  if (file.name !== name) throw Error('Expected ' + name + '.')
  if (!file.size || file.size > limit)
    throw Error('Choose a nonempty file up to ' + limit + ' bytes.')
  return new Uint8Array(await file.arrayBuffer())
}

export function download(name: string, data: Uint8Array) {
  const url = URL.createObjectURL(new Blob([data.slice()]))
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 30000)
}
export async function exportZip(ws: Workspace) {
  if (ws.native) return command<void>('export_project', { id: ws.id, files: ws.files })
  download(
    ws.name + '.zip',
    zipSync({
      ...(ws.sdk ? await sdkFiles(ws.sdk) : {}),
      ...Object.fromEntries(Object.entries(ws.files).map(([k, v]) => [k, strToU8(v)])),
    }),
  )
}
