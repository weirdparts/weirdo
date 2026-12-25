import { stem } from './verilog/files.ts'
import type { Files } from './workspace'

const template = (module: string) => `module ${module} (
  input wire clk,
  output wire out
);
  reg [23:0] count = 0;

  always @(posedge clk)
    count <= count + 1'b1;

  // The top bit is high for half of every 16,777,216 clocks.
  assign out = count[23];
endmodule
`

const guarded = (name: string) => `\`ifndef ${name}
\`define ${name}

\`endif
`

/**
 * A new Verilog file. One in fabric/ itself becomes a core of the circuit in weird.toml.
 * Those in its folders are for other modules to use.
 */
export function addCircuit(files: Files, environment: string | undefined, path: string): Files {
  const module = stem(path)
  if (/h$/.test(path)) return { [path]: guarded(module.toUpperCase() + '_VH') }
  if (/_pkg\.sv$/.test(path)) return { [path]: `package ${module};\n\nendpackage\n` }
  if (path.split('/').length > 2)
    return { [path]: `module ${module} (\n  input wire clk\n);\n\nendmodule\n` }
  const manifest = files['weird.toml']
  const added = { [path]: template(module) }
  if (!environment || manifest.includes('"' + path + '"')) return added
  // D2 when no other circuit drives it, then pins on the headers.
  const pin = ['IO18', 'IO7', 'IO8', 'IO9', 'IO10', 'IO5'].find((p) => !manifest.includes(`"${p}"`))
  return {
    ...added,
    'weird.toml':
      manifest.trimEnd() +
      `

[env.${environment}.fabric.cores.${module.toLowerCase()}]
source = "${path}"
module = "${module}"
outputs = { out = "${pin ?? 'IO26'}" }
`,
  }
}
