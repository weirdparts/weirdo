/** Verilog, or SystemVerilog in a file that ends in .sv. */
export const isVerilog = (path: string) => /^(src|fabric)\/.*\.s?v$/.test(path)
export const isBench = (path: string) => /_tb\.s?v$/.test(path)
/** The name of a file without its folder and extension. */
export const stem = (path: string) =>
  path
    .split('/')
    .at(-1)!
    .replace(/\.s?v$/, '')
