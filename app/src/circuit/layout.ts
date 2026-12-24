import ELK, { type ElkNode } from 'elkjs/lib/elk-api'
import ElkWorker from 'elkjs/lib/elk-worker.min.js?worker'
import type { Graph } from './graph'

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
export async function layout({ parts, wires }: Graph): Promise<Layout> {
  elk ??= new ELK({ workerFactory: () => new ElkWorker() })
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
