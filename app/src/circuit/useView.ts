import { useEffect, useRef, useState, type PointerEvent, type RefObject } from 'react'

type View = { x: number; y: number; scale: number }

/** Drag to move a drawing, hold Ctrl or ⌘ and scroll to zoom. */
export function useView(
  element: RefObject<Element | null>,
  size: { width: number; height: number } | undefined,
  { largest, shown }: { largest: number; shown?: unknown },
) {
  const [view, setView] = useState<View>()
  const drag = useRef<{ x: number; y: number; moved: boolean } | undefined>(undefined)

  function fit() {
    if (!size || !element.current) return
    const { clientWidth, clientHeight } = element.current
    const scale = Math.min(largest, clientWidth / size.width, clientHeight / size.height)
    setView({
      scale,
      x: (clientWidth - size.width * scale) / 2,
      y: (clientHeight - size.height * scale) / 2,
    })
  }
  useEffect(fit, [size])

  function zoom(factor: number, at?: { x: number; y: number }) {
    setView((old) => {
      if (!old) return old
      const { clientWidth, clientHeight } = element.current!
      const { x, y } = at ?? { x: clientWidth / 2, y: clientHeight / 2 }
      const scale = Math.max(0.05, Math.min(4, old.scale * factor))
      const by = scale / old.scale
      return { scale, x: x - (x - old.x) * by, y: y - (y - old.y) * by }
    })
  }
  // React's wheel listeners can't stop the page from zooming.
  useEffect(() => {
    const own = element.current as HTMLElement | null
    if (!own) return
    const wheel = (event: WheelEvent) => {
      event.preventDefault()
      const box = own.getBoundingClientRect()
      if (event.ctrlKey || event.metaKey)
        zoom(Math.exp(-event.deltaY / 200), {
          x: event.clientX - box.left,
          y: event.clientY - box.top,
        })
      else setView((old) => old && { ...old, x: old.x - event.deltaX, y: old.y - event.deltaY })
    }
    own.addEventListener('wheel', wheel, { passive: false })
    return () => own.removeEventListener('wheel', wheel)
  }, [shown])

  const handlers = {
    onPointerDown(e: PointerEvent) {
      if (e.button) return
      drag.current = { x: e.clientX, y: e.clientY, moved: false }
    },
    onPointerMove(e: PointerEvent) {
      const from = drag.current
      if (!from) return
      const [dx, dy] = [e.clientX - from.x, e.clientY - from.y]
      if (!from.moved && Math.hypot(dx, dy) < 4) return
      // Capturing a plain click would send it here instead of to a part.
      if (!from.moved) e.currentTarget.setPointerCapture(e.pointerId)
      drag.current = { x: e.clientX, y: e.clientY, moved: true }
      setView((old) => old && { ...old, x: old.x + dx, y: old.y + dy })
    },
    onPointerCancel: () => (drag.current = undefined),
  }
  return { view, fit, zoom, drag, handlers }
}
