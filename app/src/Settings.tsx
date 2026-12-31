import { useState } from 'react'
import { request } from './api'
import { ColorModeSelect, useColorMode } from './ColorMode'
import type { ColorMode } from '../colorMode'
import { desktop } from './desktop/bridge'
import { shortcut } from './keys'
import { usbWarning, usePreference } from './usePreference'

export type Preferences = {
  font: number
  setFont: (value: number) => void
  wrap: boolean
  setWrap: (value: boolean) => void
  minimap: boolean
  setMinimap: (value: boolean) => void
  binding: string
  setBinding: (value: string) => void
}

export default function Settings({
  font,
  setFont,
  wrap,
  setWrap,
  minimap,
  setMinimap,
  binding,
  setBinding,
  showShortcuts,
}: Preferences & { showShortcuts: () => void }) {
  const { mode, setMode } = useColorMode()
  const [message, setMessage] = useState('')
  const [syncing, setSyncing] = useState(false)
  const [warnUsb, setWarnUsb] = usePreference<boolean>(usbWarning, true)
  async function sync(save: boolean) {
    setSyncing(true)
    try {
      const value = await request<{ colorMode: ColorMode; font: number; binding: string } | null>(
        '/api/v1/preferences',
        save ? { colorMode: mode, font, binding } : undefined,
        save ? 'PUT' : 'GET',
      )
      if (!value) return setMessage('No settings saved to this account yet.')
      if (!save) {
        setFont(value.font)
        setMode(value.colorMode)
        setBinding(value.binding)
      }
      setMessage(save ? 'Saved to your account.' : 'Applied account settings.')
    } catch (e) {
      setMessage((e as Error).message)
    } finally {
      setSyncing(false)
    }
  }
  return (
    <section className="view settings">
      <h3>Appearance</h3>
      <label className="setting">
        Color mode
        <ColorModeSelect />
      </label>
      <h3>Editor</h3>
      <label className="setting">
        <span className="flex justify-between">
          Font size <output>{font} px</output>
        </span>
        <input
          type="range"
          min="11"
          max="24"
          aria-label="Editor font size"
          value={font}
          onChange={(e) => setFont(+e.target.value)}
        />
      </label>
      <label className="check">
        <input type="checkbox" checked={wrap} onChange={(e) => setWrap(e.target.checked)} />
        Wrap long lines
      </label>
      <label className="check">
        <input type="checkbox" checked={minimap} onChange={(e) => setMinimap(e.target.checked)} />
        Show minimap
      </label>
      <h3>Keyboard</h3>
      <label className="setting">
        Build shortcut
        <select value={binding} onChange={(e) => setBinding(e.target.value)}>
          {(desktop ? ['b', 'k', 'y'] : ['b', 'k', 'u', 'y']).map((k) => (
            <option key={k} value={k}>
              {shortcut('Mod+Shift+' + k.toUpperCase())}
            </option>
          ))}
        </select>
      </label>
      <button className="tool" onClick={showShortcuts}>
        View all shortcuts
      </button>
      <h3>Upload</h3>
      <label className="check">
        <input type="checkbox" checked={warnUsb} onChange={(e) => setWarnUsb(e.target.checked)} />
        Warn before flashing a program without USB
      </label>
      {!desktop && (
        <>
          <h3>Account</h3>
          <p>
            Sign in from Source Control to use the same color mode, font size and build shortcut on
            another device.
          </p>
          <div className="flex flex-wrap gap-2">
            <button className="tool" disabled={syncing} onClick={() => void sync(true)}>
              Save to account
            </button>
            <button className="tool" disabled={syncing} onClick={() => void sync(false)}>
              Load from account
            </button>
          </div>
          <p role="status">{message}</p>
        </>
      )}
    </section>
  )
}
