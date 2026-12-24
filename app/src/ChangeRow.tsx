import { Minus, Plus } from 'lucide-react'
import { FileIcon, nameOf } from './Explorer'

const names = { A: 'Added', M: 'Modified', D: 'Deleted' }
export function ChangeRow({
  path,
  status,
  staged,
  disabled,
  open,
  toggle,
}: {
  path: string
  status: 'A' | 'M' | 'D'
  staged: boolean
  disabled?: boolean
  open: () => void
  toggle: () => void
}) {
  const dir = path.slice(0, -nameOf(path).length).replace(/\/$/, '')
  return (
    <div className="change-row">
      <button className="change" title={'Compare ' + path} onClick={open}>
        <FileIcon path={path} />
        <span className="truncate">
          {nameOf(path)} <small>{dir}</small>
        </span>
      </button>
      <button
        aria-label={(staged ? 'Unstage ' : 'Stage ') + path}
        title={staged ? 'Unstage' : 'Stage'}
        disabled={disabled}
        onClick={toggle}
      >
        {staged ? <Minus size={15} /> : <Plus size={15} />}
      </button>
      <small className={'status-' + status} title={names[status]}>
        {status}
      </small>
    </div>
  )
}
