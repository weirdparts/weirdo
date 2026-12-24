import { useSyncExternalStore } from 'react'
import { CircleAlert, CircleCheck, X } from 'lucide-react'

type Toast = {
  id: number
  text: string
  error: boolean
  action?: { label: string; run: () => void }
}
let toasts: Toast[] = []
let next = 0
const listeners = new Set<() => void>()
function set(value: Toast[]) {
  toasts = value
  listeners.forEach((f) => f())
}
export function dismiss(id: number) {
  if (toasts.some((t) => t.id === id)) set(toasts.filter((t) => t.id !== id))
}
export const clearErrors = () => {
  if (toasts.some((t) => t.error)) set(toasts.filter((t) => !t.error))
}
// Actions refer to the open project, so they go when it does.
export const clearActions = () => set(toasts.filter((t) => !t.action))
/** Say something for a few seconds, or until it is closed with `keep`. */
export function notify(text: string, action?: Toast['action'], keep = false) {
  const id = ++next
  set([...toasts.filter((t) => t.text !== text), { id, text, error: false, action }].slice(-4))
  if (!keep) setTimeout(() => dismiss(id), action ? 10000 : 5000)
}
// Errors stay until someone reads them.
export function notifyError(error: unknown) {
  const text = (error instanceof Error ? error.message : String(error)).replace(/^Error: /, '')
  set([...toasts.filter((t) => t.text !== text), { id: ++next, text, error: true }].slice(-4))
}

export function Toasts() {
  const list = useSyncExternalStore(
    (f) => {
      listeners.add(f)
      return () => listeners.delete(f)
    },
    () => toasts,
  )
  return (
    <div className="toasts">
      {list.map((t) => (
        <div key={t.id} className={'toast ' + (t.error ? 'error' : '')}>
          {t.error ? <CircleAlert size={16} /> : <CircleCheck size={16} />}
          <span role={t.error ? 'alert' : 'status'}>{t.text}</span>
          {t.action && (
            <button
              className="toast-action"
              onClick={() => {
                dismiss(t.id)
                t.action!.run()
              }}
            >
              {t.action.label}
            </button>
          )}
          <button aria-label="Dismiss" title="Dismiss" onClick={() => dismiss(t.id)}>
            <X size={15} />
          </button>
        </div>
      ))}
    </div>
  )
}
