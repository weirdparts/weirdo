import { useEffect, useRef } from 'react'
import { useColorMode } from './ColorMode'
import { languageOf } from './language'
import { font, monaco, themeName } from './monaco'

export type Comparison = { title: string; path: string; before: string; after: string }

export default function Diff({
  path,
  before,
  after,
  fontSize = 13,
  inline = false,
}: Omit<Comparison, 'title'> & { fontSize?: number; inline?: boolean }) {
  const node = useRef<HTMLDivElement>(null)
  const viewer = useRef<monaco.editor.IStandaloneDiffEditor | null>(null)
  const { dark } = useColorMode()
  useEffect(() => {
    monaco.editor.setTheme(themeName(dark))
  }, [dark])
  useEffect(() => {
    const editor = monaco.editor.createDiffEditor(node.current!, {
      automaticLayout: true,
      readOnly: true,
      originalEditable: false,
      renderSideBySide: !inline,
      useInlineViewWhenSpaceIsLimited: true,
      renderSideBySideInlineBreakpoint: 700,
      hideUnchangedRegions: { enabled: true },
      renderOverviewRuler: false,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      fontFamily: font,
      lineNumbersMinChars: 3,
    })
    viewer.current = editor
    return () => {
      viewer.current = null
      editor.dispose()
    }
  }, [inline])
  useEffect(() => {
    viewer.current?.updateOptions({ fontSize, lineHeight: fontSize + 9 })
  }, [fontSize, inline])
  useEffect(() => {
    const { id } = languageOf(path)
    const original = monaco.editor.createModel(before, id)
    const modified = monaco.editor.createModel(after, id)
    viewer.current!.setModel({ original, modified })
    return () => {
      viewer.current?.setModel(null)
      original.dispose()
      modified.dispose()
    }
  }, [path, before, after, inline])
  return <div ref={node} className="min-h-0 flex-1" />
}
