import ELK, { type ElkNode } from 'elkjs/lib/elk-api'
import ElkWorker from 'elkjs/lib/elk-worker.min.js?worker'
import type { Graph } from './graph'
import type { Machine } from './machines'

type Point = { x: number; y: number }
export type Layout = {
  width: number
  height: number
  parts: Record<string, Point>
  wires: Record<string, { points: Point[]; label?: Point }>
  /** Where wires of one signal meet. */
  dots: Point[]
}

let elk: InstanceType<typeof ELK> | undefined

/** Place the parts from left to right and route the wires around them. */
export function layout({ parts, wires }: Graph): Promise<Layout> {
  const sides = { left: 'WEST', right: 'EAST', bottom: 'SOUTH' }
  const root: ElkNode = {
    id: 'root',
    layoutOptions: {
      'elk.algorithm': 'layered',
      'elk.direction': 'RIGHT',
      'elk.edgeRouting': 'ORTHOGONAL',
      'elk.padding': '[top=16,left=16,bottom=16,right=16]',
      'elk.spacing.nodeNode': '22',
      'elk.spacing.edgeNode': '14',
      'elk.spacing.edgeEdge': '9',
      'elk.spacing.edgeLabel': '2',
      'elk.spacing.componentComponent': '30',
      'elk.layered.spacing.nodeNodeBetweenLayers': '30',
      'elk.layered.spacing.edgeNodeBetweenLayers': '12',
      'elk.layered.spacing.edgeEdgeBetweenLayers': '9',
      'elk.layered.considerModelOrder.strategy': 'PREFER_NODES',
    },
    children: parts.map((part) => ({
      id: part.id,
      width: part.width,
      height: part.height,
      layoutOptions: {
        'elk.portConstraints': 'FIXED_POS',
        ...(part.shape === 'port' && {
          'elk.layered.layering.layerConstraint': part.output ? 'LAST' : 'FIRST',
        }),
      },
      ports: part.pins.map((pin) => ({
        id: pin.id,
        x: pin.x,
        y: pin.side === 'bottom' ? part.height : pin.y,
        width: 0,
        height: 0,
        layoutOptions: { 'elk.port.side': sides[pin.side] },
      })),
    })),
    edges: wires.map((wire) => ({
      id: wire.id,
      sources: [wire.from],
      targets: [wire.to],
      labels: wire.label
        ? [{ text: wire.label, width: wire.label.length * 6.3 + 6, height: 13 }]
        : [],
    })),
  }
  return place(root)
}

/** Where a move without a state to start from begins. */
export const anywhere = (index: number) => 'any' + index
/** The width of a state with this name. */
export const stateWidth = (name: string) => Math.max(64, name.length * 7.5 + 28)
export const stateHeight = 34
/** What a move says next to its line. */
export function moveLabel(when: string[]) {
  const text = when.filter(Boolean).join(' or ')
  return text.length > 30 ? text.slice(0, 29) + '…' : text
}

/** Place the states of a machine, with its start on the left. */
export function layoutStates({ states, moves }: Machine): Promise<Layout> {
  return place({
    id: 'root',
    layoutOptions: {
      'elk.algorithm': 'layered',
      'elk.direction': 'RIGHT',
      'elk.edgeRouting': 'ORTHOGONAL',
      'elk.padding': '[top=24,left=24,bottom=24,right=24]',
      'elk.spacing.nodeNode': '34',
      'elk.spacing.edgeNode': '18',
      'elk.spacing.edgeEdge': '14',
      'elk.spacing.edgeLabel': '4',
      'elk.layered.spacing.nodeNodeBetweenLayers': '34',
      'elk.layered.spacing.edgeNodeBetweenLayers': '18',
      'elk.layered.spacing.edgeEdgeBetweenLayers': '14',
      'elk.layered.considerModelOrder.strategy': 'NODES_AND_EDGES',
      'elk.layered.cycleBreaking.strategy': 'MODEL_ORDER',
    },
    children: [
      ...moves.flatMap(({ from }, i) =>
        from === undefined ? [{ id: anywhere(i), width: 10, height: 10 }] : [],
      ),
      ...states.map(({ value, name }) => ({
        id: value,
        width: stateWidth(name),
        height: stateHeight,
      })),
    ],
    edges: moves.map(({ from, to, when }, i) => {
      const text = moveLabel(when)
      return {
        id: String(i),
        sources: [from ?? anywhere(i)],
        targets: [to],
        labels: text ? [{ text, width: text.length * 6.3 + 6, height: 13 }] : [],
      }
    }),
  })
}

async function place(root: ElkNode): Promise<Layout> {
  elk ??= new ELK({ workerFactory: () => new ElkWorker() })
  const placed = await elk.layout(root)
  const dots = new Map<string, Point>()
  for (const edge of placed.edges ?? [])
    for (const point of edge.junctionPoints ?? []) dots.set(point.x + ',' + point.y, point)
  return {
    width: placed.width!,
    height: placed.height!,
    parts: Object.fromEntries(placed.children!.map(({ id, x, y }) => [id, { x: x!, y: y! }])),
    wires: Object.fromEntries(
      (placed.edges ?? []).map((edge) => {
        const { startPoint, bendPoints = [], endPoint } = edge.sections![0]
        const label = edge.labels?.[0]
        return [
          edge.id,
          {
            points: [startPoint, ...bendPoints, endPoint],
            label: label && { x: label.x!, y: label.y! },
          },
        ]
      }),
    ),
    dots: [...dots.values()],
  }
}
