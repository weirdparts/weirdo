import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from 'react'

export type MenuItem =
  | { label: string; keys?: string; run: () => void; disabled?: boolean; danger?: boolean }
  | 'separator'
export type MenuAt = { x: number; y: number; items: MenuItem[] }

export default function ContextMenu({ x, y, items, close }: MenuAt & { close: () => void }) {
  const node = useRef<HTMLDivElement>(null)
  const previous = useRef(document.activeElement as HTMLElement | null)
  useLayoutEffect(() => {
    const menu = node.current!
    const { width, height } = menu.getBoundingClientRect()
    menu.style.left = Math.max(4, Math.min(x, innerWidth - width - 4)) + 'px'
    menu.style.top = Math.max(4, Math.min(y, innerHeight - height - 4)) + 'px'
    menu.querySelector<HTMLElement>('button:enabled')?.focus()
  }, [x, y])
  useEffect(() => {
    const outside = (e: Event) => {
      if (!node.current?.contains(e.target as Node)) close()
    }
    addEventListener('pointerdown', outside, true)
    addEventListener('blur', close)
    addEventListener('resize', close)
    return () => {
      removeEventListener('pointerdown', outside, true)
      removeEventListener('blur', close)
      removeEventListener('resize', close)
    }
  }, [])
  function keys(e: KeyboardEvent) {
    const rows = [...node.current!.querySelectorAll<HTMLElement>('button:enabled')]
    const index = rows.indexOf(document.activeElement as HTMLElement)
    if (e.key === 'ArrowDown') rows[(index + 1) % rows.length]?.focus()
    else if (e.key === 'ArrowUp') rows[(index - 1 + rows.length) % rows.length]?.focus()
    else if (e.key === 'Home') rows[0]?.focus()
    else if (e.key === 'End') rows.at(-1)?.focus()
    else if (e.key === 'Escape' || e.key === 'Tab') {
      close()
      previous.current?.focus()
    } else return
    e.preventDefault()
    e.stopPropagation()
  }
  return (
    <div
      ref={node}
      className="context-menu"
      role="menu"
      onKeyDown={keys}
      onContextMenu={(e) => e.preventDefault()}
    >
      {items.map((item, i) =>
        item === 'separator' ? (
          <hr key={i} />
        ) : (
          <button
            key={item.label}
            role="menuitem"
            disabled={item.disabled}
            className={item.danger ? 'danger' : ''}
            onClick={() => {
              close()
              item.run()
            }}
          >
            {item.label}
            {item.keys && <kbd>{item.keys}</kbd>}
          </button>
        ),
      )}
    </div>
  )
}
