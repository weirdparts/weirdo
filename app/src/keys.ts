export const mac = /Mac|iPhone|iPad/.test(navigator.platform)
const symbols: Record<string, string> = { Ctrl: '⌃', Alt: '⌥', Shift: '⇧', Mod: '⌘' }

// "Mod+Shift+P" reads as ⇧⌘P on a Mac and Ctrl+Shift+P elsewhere.
export function shortcut(keys: string) {
  const parts = keys.split('+')
  const key = parts.pop()!
  if (!mac) return [...parts.map((p) => (p === 'Mod' ? 'Ctrl' : p)), key].join('+')
  return (
    Object.entries(symbols)
      .filter(([name]) => parts.includes(name))
      .map(([, symbol]) => symbol)
      .join('') + key
  )
}
