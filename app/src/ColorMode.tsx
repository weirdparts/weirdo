import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import { ChevronDown, Monitor, Moon, Sun } from 'lucide-react'
import { colorModes, type ColorMode } from '../colorMode'

const storageKey = 'weirdo:theme'
const systemDark = window.matchMedia('(prefers-color-scheme: dark)')
const readSystem = () => systemDark.matches
function subscribeSystem(listener: () => void) {
  systemDark.addEventListener('change', listener)
  return () => systemDark.removeEventListener('change', listener)
}
function storedMode(): ColorMode {
  const saved = localStorage.getItem(storageKey)
  return saved === 'light' || saved === 'dark' ? saved : 'system'
}

const ModeContext = createContext<{
  mode: ColorMode
  dark: boolean
  setMode: (mode: ColorMode) => void
} | null>(null)
export function useColorMode() {
  const value = useContext(ModeContext)
  if (!value) throw Error('Missing ColorModeProvider')
  return value
}

export function ColorModeProvider({ children }: { children: ReactNode }) {
  const [mode, setChoice] = useState(storedMode)
  const prefersDark = useSyncExternalStore(subscribeSystem, readSystem)
  const dark = mode === 'dark' || (mode === 'system' && prefersDark)
  function setMode(value: ColorMode) {
    localStorage.setItem(storageKey, value)
    setChoice(value)
  }
  useLayoutEffect(() => {
    document.body.classList.toggle('dark', dark)
    document.documentElement.style.colorScheme = dark ? 'dark' : 'light'
  }, [dark])
  useEffect(() => {
    function update(event: StorageEvent) {
      if (event.key === storageKey || event.key === null) setChoice(storedMode())
    }
    window.addEventListener('storage', update)
    return () => window.removeEventListener('storage', update)
  }, [])
  return <ModeContext.Provider value={{ mode, dark, setMode }}>{children}</ModeContext.Provider>
}

export const modeNames = { system: 'System', light: 'Light', dark: 'Dark' }
export function ColorModeSelect() {
  const { mode, setMode } = useColorMode()
  const Icon = { system: Monitor, light: Sun, dark: Moon }[mode]
  return (
    <span className="color-mode">
      <Icon aria-hidden="true" size={16} />
      <select
        aria-label="Color mode"
        value={mode}
        onChange={(event) => setMode(event.target.value as ColorMode)}
      >
        {colorModes.map((value) => (
          <option value={value} key={value}>
            {modeNames[value]}
          </option>
        ))}
      </select>
      <ChevronDown aria-hidden="true" size={14} />
    </span>
  )
}
