/** Verilog, or SystemVerilog in a file that ends in .sv or .svh. Files in .vh and .svh are included. */
export const isVerilog = (path: string) => /^(src|fabric)\/.*\.s?vh?$/.test(path)
/** A file that compiles by itself, not a header. */
export const isUnit = (path: string) => /^(src|fabric)\/.*\.s?v$/.test(path)
/** Python for testbenches: them, and what they import. */
export const isPython = (path: string) => /^fabric\/.*\.py$/.test(path)
export const isBench = (path: string) => /_tb\.s?v$/.test(path) || /^fabric\/.*_tb\.py$/.test(path)
/** Whether a circuit can use the file. Memories start with the numbers of .hex and .mem files. */
export const isCircuit = (path: string) =>
  isVerilog(path) || /^(src|fabric)\/.*\.(hex|mem)$/.test(path)
/** The name of a file without its folder and extension. */
export const stem = (path: string) =>
  path
    .split('/')
    .at(-1)!
    .replace(/\.(s?vh?|py)$/, '')
