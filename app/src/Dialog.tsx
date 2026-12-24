import { useEffect, useRef, useState, type ReactNode } from 'react'
import { X } from 'lucide-react'

export default function Dialog({
  title,
  close,
  children,
  wide = false,
}: {
  title: string
  close: () => void
  children: ReactNode
  wide?: boolean
}) {
  const node = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = node.current!
    const previous = document.activeElement as HTMLElement | null
    dialog.showModal()
    return () => {
      dialog.close()
      previous?.focus()
    }
  }, [])
  return (
    <dialog
      ref={node}
      className={'dialog ' + (wide ? 'wide' : '')}
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault()
        close()
      }}
      onKeyDown={(e) => e.stopPropagation()}
      onPointerDown={(e) => {
        if (e.target === node.current) close()
      }}
    >
      <div>
        <div className="dialog-title">
          <h2>{title}</h2>
          <button type="button" aria-label="Close" title="Close" onClick={close}>
            <X size={17} />
          </button>
        </div>
        {children}
      </div>
    </dialog>
  )
}

export function Confirm({
  title,
  action,
  run,
  close,
  children,
}: {
  title: string
  action: string
  run: () => void
  close: () => void
  children: ReactNode
}) {
  return (
    <Dialog title={title} close={close}>
      <div className="dialog-text">{children}</div>
      <div className="dialog-actions">
        <button className="tool" autoFocus onClick={close}>
          Cancel
        </button>
        <button
          className="tool destructive"
          onClick={() => {
            close()
            run()
          }}
        >
          {action}
        </button>
      </div>
    </Dialog>
  )
}

export function RenameProject({
  name,
  save,
  close,
}: {
  name: string
  save: (name: string) => void
  close: () => void
}) {
  const [value, setValue] = useState(name)
  const invalid = !value.trim() || /[/\\]/.test(value)
  return (
    <Dialog title="Rename project" close={close}>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          if (invalid) return
          close()
          if (value.trim() !== name) save(value.trim())
        }}
      >
        <label className="dialog-text">
          Name
          <input
            autoFocus
            value={value}
            onFocus={(e) => e.target.select()}
            onChange={(e) => setValue(e.target.value)}
          />
        </label>
        <div className="dialog-actions">
          <button type="button" className="tool" onClick={close}>
            Cancel
          </button>
          <button className="tool primary" disabled={invalid}>
            Rename
          </button>
        </div>
      </form>
    </Dialog>
  )
}
