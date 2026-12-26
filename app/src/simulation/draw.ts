import { itemAt, itemText, type Item } from './decode'
import { bits, changeAt, type Radix, type Signal, type Waves } from './vcd'

export type Colors = Record<
  'ink' | 'line' | 'muted' | 'green' | 'danger' | 'warn' | 'selection' | 'surface',
  string
>
export function colors(): Colors {
  const style = getComputedStyle(document.body)
  const read = (name: string) => style.getPropertyValue('--' + name).trim()
  return {
    ink: read('ink'),
    line: read('line'),
    muted: read('muted'),
    green: read('green'),
    danger: read('danger'),
    warn: read('warn'),
    selection: read('selection'),
    surface: read('surface'),
  }
}

/** Size a canvas for the screen's pixels. Returns undefined while it is hidden. */
export function prepare(canvas: HTMLCanvasElement, width: number, height: number) {
  canvas.width = width * devicePixelRatio
  canvas.height = height * devicePixelRatio
  const draw = canvas.getContext('2d')
  if (!draw || !width) return
  draw.scale(devicePixelRatio, devicePixelRatio)
  draw.font = '11px "Sometype Mono", monospace'
  draw.textBaseline = 'middle'
  return draw
}

type Area = {
  from: number
  scale: number
  width: number
  top: number
  bottom: number
  color: Colors
}

/** Draw what a decoder read between two heights. */
export function drawItems(
  draw: CanvasRenderingContext2D,
  items: Item[],
  { from, scale, width, top, bottom, radix, color }: Area & { radix: Radix },
) {
  const middle = (top + bottom) / 2
  draw.lineWidth = 1.25
  draw.fillStyle = color.line
  draw.fillRect(0, Math.round(middle), width, 1)
  let drawn = -1
  for (let i = Math.max(0, itemAt(items, from)); i < items.length; i++) {
    const item = items[i]
    const left = (item.from - from) * scale
    const right = (item.to - from) * scale
    if (left > width) break
    // Too many to tell apart.
    if (right < drawn + 1) continue
    drawn = Math.max(right, left + 1)
    const paint = item.bad ? color.danger : item.value === undefined ? color.muted : color.green
    const slope = Math.max(0, Math.min(4, (right - left) / 2 - 1))
    draw.beginPath()
    draw.moveTo(left, middle)
    draw.lineTo(left + slope, top)
    draw.lineTo(right - slope, top)
    draw.lineTo(right, middle)
    draw.lineTo(right - slope, bottom)
    draw.lineTo(left + slope, bottom)
    draw.closePath()
    draw.fillStyle = color.surface
    draw.fill()
    draw.strokeStyle = draw.fillStyle = paint
    draw.globalAlpha = 0.16
    draw.fill()
    draw.globalAlpha = 1
    draw.stroke()
    const text = itemText(item, radix)
    const start = Math.max(left, 0)
    const room = Math.min(right, width) - start - 8
    const fits = Math.floor(room / 6.7)
    if (item.color) {
      draw.fillStyle = item.color
      if (fits < text.length) draw.fill()
      else draw.fillRect(left + slope, bottom - 4, Math.max(1, right - left - 2 * slope), 4)
    }
    if (fits < text.length && (fits < 2 || item.value === undefined || item.color)) continue
    const label = text.length > fits ? text.slice(0, fits - 1) + '…' : text
    draw.fillStyle = item.bad ? color.danger : color.ink
    draw.fillText(label, start + 4 + (room - label.length * 6.7) / 2, middle + 0.5)
  }
}

/** Draw a signal between two heights, `scale` pixels to a unit of time. */
export function drawSignal(
  draw: CanvasRenderingContext2D,
  waves: Waves,
  signal: Signal,
  { from, scale, width, top, bottom, text, color }: Area & { text: (value: string) => string },
) {
  const x = (time: number) => (time - from) * scale
  const middle = (top + bottom) / 2
  const wide = signal.width > 1 || signal.kind === 'real'
  const end = Math.max(waves.end, 1)
  let change = changeAt(signal, from)
  let level: number | undefined
  let left = 0
  while (left < width) {
    const next = signal.times[change + 1]
    const right = next === undefined ? x(end) : x(next)
    if (right - left < 2 && next !== undefined) {
      // Too many changes to tell apart. Skip to the first one after this pixel.
      const after = changeAt(signal, from + (left + 2) / scale)
      draw.fillStyle = color.green
      draw.globalAlpha = 0.55
      draw.fillRect(left, top, 2, bottom - top)
      draw.globalAlpha = 1
      change = Math.max(after, change + 1)
      left += 2
      level = undefined
      continue
    }
    const value = bits(waves, signal, change)
    const unknown = signal.kind !== 'real' && value.includes('x')
    const open = !unknown && signal.kind !== 'real' && value.includes('z')
    draw.strokeStyle = draw.fillStyle = unknown ? color.danger : open ? color.warn : color.green
    draw.lineWidth = 1.25
    draw.beginPath()
    if (!wide) {
      const y = unknown || open ? middle : value === '1' ? top : bottom
      if (level !== undefined && level !== y) {
        draw.moveTo(left, level)
        draw.lineTo(left, y)
      } else draw.moveTo(left, y)
      draw.lineTo(right, y)
      draw.stroke()
      if (unknown || value === '1') {
        draw.globalAlpha = 0.13
        draw.fillRect(left, top, right - left, bottom - top)
        draw.globalAlpha = 1
      }
      level = y
    } else {
      const slope = Math.min(3, (right - left) / 2)
      draw.moveTo(left, middle)
      draw.lineTo(left + slope, top)
      draw.lineTo(right - slope, top)
      draw.lineTo(right, middle)
      draw.lineTo(right - slope, bottom)
      draw.lineTo(left + slope, bottom)
      draw.closePath()
      draw.stroke()
      if (unknown) {
        draw.globalAlpha = 0.13
        draw.fill()
        draw.globalAlpha = 1
      }
      const room = Math.min(right, width) - left - 10
      if (room > 7) {
        const label = text(value)
        const fits = Math.floor(room / 6.7)
        draw.fillStyle = unknown ? color.danger : color.ink
        if (fits > 0)
          draw.fillText(
            label.length > fits ? label.slice(0, fits - 1) + '…' : label,
            left + 6,
            middle + 0.5,
          )
      }
    }
    if (next === undefined) break
    left = right
    change++
  }
}
