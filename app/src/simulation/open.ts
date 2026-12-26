import { parse } from './vcd'

/** Let someone choose a file with waves. */
export const chooseWaves = () =>
  new Promise<File | undefined>((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.accept = '.vcd'
    input.onchange = () => resolve(input.files?.[0])
    input.oncancel = () => resolve(undefined)
    input.click()
  })

export const isWaves = (name: string) => /\.vcd$/i.test(name)

/** Read the waves that another program or the CLI wrote. */
export async function openWaves(file: File) {
  if (!isWaves(file.name)) throw Error('Choose a .vcd file to see its waves.')
  if (file.size > 1e9) throw Error('Choose a VCD file up to 1 GB.')
  const waves = parse(new Uint8Array(await file.arrayBuffer()))
  if (!waves.scopes.length) throw Error(file.name + ' has no signals.')
  return waves
}
