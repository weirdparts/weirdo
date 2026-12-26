/**
 * Verilog, SystemVerilog in a file that ends in .sv or .svh, or VHDL. Files in .vh and
 * .svh are included.
 */
export const isHdl = (path: string) => /^(src|fabric)\/.*\.(s?vh?|vhdl?)$/.test(path)
export const isVhdl = (path: string) => /\.vhdl?$/.test(path)
/** VHDL that is not translated for the simulator yet. */
export const isRaw = (path: string, text: string) => isVhdl(path) && !text.startsWith('`line ')
/** A file that compiles by itself, not a header. */
export const isUnit = (path: string) => /^(src|fabric)\/.*\.(s?v|vhdl?)$/.test(path)
/** Python for testbenches: them, and what they import. */
export const isPython = (path: string) => /^fabric\/.*\.py$/.test(path)
export const isBench = (path: string) =>
  /_tb\.(s?v|vhdl?)$/.test(path) || /^fabric\/.*_tb\.py$/.test(path)
/** Whether a circuit can use the file. Memories start with the numbers of .hex and .mem files. */
export const isCircuit = (path: string) => isHdl(path) || /^(src|fabric)\/.*\.(hex|mem)$/.test(path)
/** Whether a port gets the circuit's clock. VHDL can write it with capitals. */
export const isClock = (port: string) => port.toLowerCase() === 'clk'
/** The name of a file without its folder and extension. */
export const stem = (path: string) =>
  path
    .split('/')
    .at(-1)!
    .replace(/\.(s?vh?|vhdl?|py)$/, '')
