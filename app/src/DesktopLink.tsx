import { ArrowUpRight, ChevronDown, Download } from 'lucide-react'
import { useState } from 'react'
import { desktop } from './desktop/bridge'

// Both sites use the same complete, published release selected by website.py.
const release =
  !desktop && import.meta.env.VITE_DESKTOP_DOWNLOADS
    ? (JSON.parse(import.meta.env.VITE_DESKTOP_DOWNLOADS) as Record<string, string>)
    : null
export const desktopAvailable = !!release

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

export function DesktopDownloads() {
  const [open, setOpen] = useState(false)
  if (!release) return null
  return (
    <>
      <button
        className="get-desktop"
        aria-expanded={open}
        aria-controls="installers"
        onClick={() => setOpen(!open)}
      >
        <Download size={16} aria-hidden /> Get Weirdo for desktop{' '}
        <ChevronDown size={14} aria-hidden />
      </button>
      <section id="installers" aria-label="Desktop downloads" hidden={!open}>
        <h2>Weirdo {release.version}</h2>
        <p>Open local projects, use the full terminal and upload over USB. The CLI is included.</p>
        <div className="installers">
          <div>
            <b>macOS 13+</b>
            <a href={release['darwin-aarch64']}>Apple silicon</a>
            <a href={release['darwin-x86_64']}>Intel</a>
            <p>Unzip and drag Weirdo.app into Applications.</p>
          </div>
          <div>
            <b>Windows</b>
            <a href={release['windows-x86_64']}>Windows x64 installer</a>
            <p>
              Build Chiare with Rust or Embassy. For Arduino or Diretta, keep using the browser.
            </p>
          </div>
          <div>
            <b>Debian / Ubuntu</b>
            <a href={release['linux-x86_64']}>x64 .deb</a>
            <a href={release['linux-aarch64']}>ARM64 .deb</a>
            <p>Open the package with your software installer.</p>
          </div>
        </div>
        <DesktopLink>Installation, Homebrew and project transfer</DesktopLink>
      </section>
    </>
  )
}
