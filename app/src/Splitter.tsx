import { useEffect, useState } from 'react'

type Pane = 'sidebar' | 'panel'
export default function Splitter({ pane }: { pane: Pane }) {
  const side = pane === 'sidebar'
  const key = 'weirdo:layout:' + pane
  const min = side ? 180 : 100
  const limit = () => Math.max(min, side ? Math.min(innerWidth - 410, 580) : innerHeight - 228)
  const [max, setMax] = useState(limit)
  const [size, setSize] = useState(() => Number(localStorage.getItem(key)) || 0)
  const clamp = (v: number) => Math.max(min, Math.min(v, max))
  useEffect(() => {
    const resize = () => setMax(limit())
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [])
  useEffect(() => {
    const root = document.documentElement.style
    const property = '--saved-' + pane
    if (size) {
      root.setProperty(property, clamp(size) + 'px')
      localStorage.setItem(key, String(size))
    } else localStorage.removeItem(key)
    return () => {
      root.removeProperty(property)
    }
  }, [size, max])
  function position(e: React.PointerEvent) {
    const rect = e.currentTarget.parentElement!.getBoundingClientRect()
    setSize(clamp(side ? e.clientX - rect.left : rect.bottom - e.clientY))
  }
  return (
    <div
      className={'splitter ' + pane + '-splitter'}
      role="separator"
      aria-label={side ? 'Explorer width' : 'Panel height'}
      aria-orientation={side ? 'vertical' : 'horizontal'}
      tabIndex={0}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={size ? clamp(size) : undefined}
      onDoubleClick={() => setSize(0)}
      onPointerDown={(e) => {
        if (e.button === 0) {
          e.preventDefault()
          e.currentTarget.setPointerCapture(e.pointerId)
        }
      }}
      onPointerMove={(e) => {
        if (e.currentTarget.hasPointerCapture(e.pointerId)) position(e)
      }}
      onKeyDown={(e) => {
        if (e.key === 'Enter') {
          setSize(0)
          return
        }
        const up = side ? 'ArrowRight' : 'ArrowUp',
          down = side ? 'ArrowLeft' : 'ArrowDown'
        if (e.key !== up && e.key !== down) return
        e.preventDefault()
        const rect = e.currentTarget.parentElement!.getBoundingClientRect()
        setSize(clamp((side ? rect.width : rect.height) + (e.key === up ? 16 : -16)))
      }}
    />
  )
}
