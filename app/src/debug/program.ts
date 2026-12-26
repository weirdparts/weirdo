import wasm from '../../weirdo-debug.wasm?url'

type Api = {
  memory: WebAssembly.Memory
  input: (size: number) => number
  load: () => number
  ask: () => number
  output: () => number
}

export type Value = {
  name: string
  type: string
  /** None when the compiler kept no copy of it here. */
  value: string | null
  children?: Value[]
  /** The address and size of a number. */
  at?: [number, number]
  /** It has another value than at the last stop. */
  changed?: boolean
}
export type Call = {
  name: string
  pc: number
  /** The project's file, if the function is from the project. */
  path?: string | null
  file?: string | null
  line?: number
  column?: number
}
export type Step = 'begin' | 'over' | 'into' | 'out'
export type Question =
  | { files: string[] }
  | { breakpoint: { path: string; line: number } }
  | { stopped: number[] }
  | { panic: number }
  | 'running'
  | { memory: { at: number; words: (number | null)[] } }
  | 'stack'
  | { variables: number }
  | 'globals'
  | { step: Step }
  | 'stepped'
/** Memory that an answer needs first, as addresses and numbers of words. */
export type Want = { want: [number, number][] }

/** The debug information of a build, read by `crates/weirdo-debug`. */
export class Program {
  private api: Api
  constructor(api: Api, elf: Uint8Array) {
    this.api = api
    this.call(elf, () => api.load())
  }
  static async load(elf: Uint8Array, url: string = wasm) {
    const response = await fetch(url)
    if (!response.ok) throw Error('Missing the debugger. Reload the IDE.')
    const { instance } = await WebAssembly.instantiate(await response.arrayBuffer())
    return new Program(instance.exports as unknown as Api, elf)
  }
  ask<T>(question: Question): T {
    return this.call(new TextEncoder().encode(JSON.stringify(question)), () => this.api.ask()) as T
  }
  private call(input: Uint8Array, run: () => number) {
    const { memory } = this.api
    const at = this.api.input(input.length)
    new Uint8Array(memory.buffer, at, input.length).set(input)
    const size = run()
    const bytes = new Uint8Array(memory.buffer, this.api.output(), size)
    const answer = JSON.parse(new TextDecoder().decode(bytes))
    if (answer.error) throw Error(answer.error)
    return answer
  }
}
