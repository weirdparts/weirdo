const methods = [
  ['list_files', 'List source paths and workspace revision.'],
  ['read_file', 'Read one source file.', 'path'],
  [
    'replace_file',
    'Request replacement of an existing source file at a specific revision. Requires local approval.',
    'path',
    'revision',
    'text',
  ],
  ['build', 'Build in the open project.'],
  [
    'simulate',
    'Run the open Verilog testbench, or the only one in a Diretta project. Returns its output.',
  ],
  ['diagnostics', 'Read current IDE diagnostics.'],
  ['serial_tail', 'Request recent serial output. Requires local approval.'],
  [
    'request_program',
    'Ask the user to review a verified image. Only the user can program the board.',
  ],
]
export const tools = methods.map(([name, description, ...required]) => ({
  name,
  description,
  inputSchema: {
    type: 'object',
    additionalProperties: false,
    required,
    properties: Object.fromEntries(
      required.map((key) => [key, { type: key === 'revision' ? 'integer' : 'string' }]),
    ),
  },
}))

export type Rpc = {
  jsonrpc: string
  id?: number | string
  method: string
  params?: { name?: string; arguments?: Record<string, unknown>; protocolVersion?: string }
}

export function dispatch<T>(
  { method, params }: Rpc,
  result: (value: unknown) => T,
  fail: (code: number, message: string) => T,
  call: (name: string, args: Record<string, unknown>) => T,
): T {
  if (method === 'initialize') {
    const versions = ['2025-11-25', '2025-06-18', '2025-03-26']
    return result({
      protocolVersion: versions.find((v) => v === params?.protocolVersion) ?? versions[0],
      capabilities: { tools: {} },
      serverInfo: { name: 'weirdo', version: '0.1.1' },
    })
  }
  if (method === 'ping') return result({})
  if (method === 'tools/list') return result({ tools })
  if (method !== 'tools/call') return fail(-32601, 'Unknown method')
  const tool = tools.find((t) => t.name === params?.name)
  const args = params?.arguments ?? {}
  if (
    !tool ||
    typeof args !== 'object' ||
    Array.isArray(args) ||
    Object.keys(args).length !== tool.inputSchema.required.length ||
    tool.inputSchema.required.some((k) =>
      k === 'revision' ? !Number.isSafeInteger(args[k]) : typeof args[k] !== 'string',
    )
  )
    return fail(-32602, 'Invalid tool arguments')
  return call(tool.name, args)
}
