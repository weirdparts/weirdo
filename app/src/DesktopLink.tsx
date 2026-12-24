import { ArrowUpRight } from 'lucide-react'
import { desktop } from './desktop/bridge'

export const desktopAvailable = !desktop && import.meta.env.VITE_DESKTOP_AVAILABLE === 'true'

export function DesktopLink({ children = 'Get Weirdo for desktop' }: { children?: string }) {
  return (
    <a
      className="desktop-link"
      href="https://docs.weirdware.net/start/install/#desktop"
      target="_blank"
      rel="noreferrer"
    >
      {children} <ArrowUpRight aria-hidden size={14} />
    </a>
  )
}
