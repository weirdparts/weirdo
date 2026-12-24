import { useState } from 'react'
import { useColorMode } from './ColorMode'

const light = {
  background: '#ffffff',
  foreground: '#27332c',
  cursor: '#12734b',
  selectionBackground: '#c9e8d7',
  black: '#27332c',
  red: '#ab321c',
  green: '#12734b',
  yellow: '#8a5a00',
  blue: '#356185',
  magenta: '#8b4693',
  cyan: '#00787b',
  white: '#6b766f',
  brightBlack: '#69756f',
  brightRed: '#c23c25',
  brightGreen: '#12734b',
  brightYellow: '#a06a06',
  brightBlue: '#2c6fa6',
  brightMagenta: '#a254ab',
  brightCyan: '#0b8b8e',
  brightWhite: '#27332c',
}
const dark = {
  background: '#1a1e1c',
  foreground: '#dfe8e3',
  cursor: '#74d3a4',
  selectionBackground: '#2a5744',
  black: '#2b332f',
  red: '#ff9d97',
  green: '#74d3a4',
  yellow: '#e3b662',
  blue: '#8fbfe6',
  magenta: '#d3a0db',
  cyan: '#7ccfcf',
  white: '#c5d0ca',
  brightBlack: '#83948b',
  brightRed: '#ffb8b3',
  brightGreen: '#9be5bf',
  brightYellow: '#f2cd8a',
  brightBlue: '#b0d5f2',
  brightMagenta: '#e4bfea',
  brightCyan: '#a3e2e2',
  brightWhite: '#f2f7f4',
}

// Ghostty resolves cell colors when a session starts. A session that outlives
// a color mode change is recolored until the next one opens.
export function useTerminalTheme() {
  const mode = useColorMode()
  const [startedDark] = useState(mode.dark)
  return {
    theme: startedDark ? dark : light,
    style:
      startedDark === mode.dark
        ? undefined
        : {
            filter: startedDark
              ? 'invert(1) hue-rotate(180deg) brightness(1.13)'
              : 'invert(0.89) hue-rotate(180deg)',
          },
  }
}
