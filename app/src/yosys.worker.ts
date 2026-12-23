// A fixed script and fixed virtual input name. No paths or commands from the project.
self.onmessage = async ({ data }: MessageEvent<string>) => {
  let log = ''
  const decoder = new TextDecoder()
  const write = (bytes: Uint8Array | null) => {
    log = (log + decoder.decode(bytes ?? undefined, { stream: !!bytes })).slice(-8192)
  }
  try {
    const url = new URL('/yosys/bundle.js', self.location.origin).href
    const { runYosys } = await import(/* @vite-ignore */ url)
    const output = await runYosys(
      ['-q', '-p', 'read_verilog circuit.v; synth -top top -lut 4; write_json result.json'],
      { 'circuit.v': data },
      { stdout: write, stderr: write },
    )
    const text = output['result.json']
    const cells = Object.keys(JSON.parse(text).modules.top.cells).length
    self.postMessage({ text, cells })
  } catch (e) {
    self.postMessage({ error: log || String(e) })
  }
}
