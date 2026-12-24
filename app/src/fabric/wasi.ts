import { Directory, File, OpenFile, PreopenDirectory, type Inode } from '@bjorn3/browser_wasi_shim'

export const encoder = new TextEncoder()
export const decoder = new TextDecoder()

// The library copies a file on every write. The device database is written in
// tens of thousands of them, so these files keep spare room to grow into.
class Growing extends File {
  private room = new Uint8Array()
  append(at: number, data: Uint8Array) {
    const end = at + data.length
    if (this.data.buffer !== this.room.buffer || end > this.room.length) {
      this.room = new Uint8Array(Math.max(end, this.data.length) * 2)
      this.room.set(this.data)
    }
    this.room.set(data, at)
    this.data = this.room.subarray(0, Math.max(end, this.data.length))
  }
  path_open(oflags: number, rights: bigint, flags: number) {
    const opened = super.path_open(oflags, rights, flags)
    if (opened.fd_obj) opened.fd_obj = new GrowingFile(this, opened.fd_obj as OpenFile)
    return opened
  }
}
class GrowingFile extends OpenFile {
  constructor(file: Growing, opened: OpenFile) {
    super(file)
    this.file_pos = opened.file_pos
  }
  fd_write(data: Uint8Array) {
    ;(this.file as Growing).append(Number(this.file_pos), data)
    this.file_pos += BigInt(data.length)
    return { ret: 0, nwritten: data.length }
  }
}
export class Folder extends Directory {
  create_entry_for_path(path: string, isDirectory: boolean) {
    const made = super.create_entry_for_path(path, isDirectory)
    if (!made.entry) return made
    const parts = path.split('/').filter((part) => part && part !== '.')
    const name = parts.pop()!
    let folder: Directory = this
    for (const part of parts) folder = folder.contents.get(part) as Directory
    made.entry = isDirectory ? new Folder([]) : new Growing([])
    folder.contents.set(name, made.entry)
    return made
  }
}

/** A folder as a program's root directory. */
export function mount(root: Folder) {
  const opened = new PreopenDirectory('/', root.contents)
  opened.dir = root
  return opened
}

export const folder = (files: Record<string, Uint8Array | string>) =>
  new Folder(
    Object.entries(files).map(([name, data]): [string, Inode] => [
      name,
      new File(typeof data === 'string' ? encoder.encode(data) : data),
    ]),
  )
export const read = (at: Directory, path: string) => {
  let entry: Inode | undefined = at
  for (const part of path.split('/').filter(Boolean))
    entry = entry instanceof Directory ? entry.contents.get(part) : undefined
  return entry instanceof File ? entry.data : undefined
}

/** Read files from a pack of `path length\n` lines, a blank line, then the bytes. */
export function unpack(bytes: Uint8Array): Directory {
  const root = new Folder([])
  const end = bytes.findIndex((byte, i) => byte === 10 && bytes[i + 1] === 10)
  let offset = end + 2
  for (const line of decoder.decode(bytes.subarray(0, end)).split('\n')) {
    const [path, size] = line.split(' ')
    const parts = path.split('/')
    const name = parts.pop()!
    let at: Directory = root
    for (const part of parts) {
      if (!at.contents.has(part)) at.contents.set(part, new Folder([]))
      at = at.contents.get(part) as Directory
    }
    const file = new File([], { readonly: true })
    file.data = bytes.subarray(offset, (offset += +size))
    at.contents.set(name, file)
  }
  return root
}
