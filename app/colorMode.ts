export const colorModes = ['system', 'light', 'dark'] as const
export type ColorMode = (typeof colorModes)[number]
