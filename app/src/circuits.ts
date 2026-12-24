import { stem } from './verilog/files'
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

/** A new Verilog file, and the core in weird.toml that puts its module in the circuit. */
export function addCircuit(files: Files, environment: string | undefined, path: string): Files {
  const module = stem(path)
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
