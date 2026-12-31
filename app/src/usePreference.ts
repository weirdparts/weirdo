import { useState } from 'react'

/** Warn before saving a program without USB. */
export const usbWarning = 'warn-usb'

export function usePreference<T extends string | number | boolean>(key: string, fallback: T) {
  const [value, set] = useState<T>(() => {
    const saved = localStorage.getItem('weirdo:' + key)
    if (saved === null) return fallback
    if (typeof fallback === 'number') return (Number(saved) || fallback) as T
    if (typeof fallback === 'boolean') return (saved === 'true') as T
    return saved as T
  })
  return [
    value,
    (next: T) => {
      localStorage.setItem('weirdo:' + key, String(next))
      set(next)
    },
  ] as const
}
