import { useEffect, useRef, useState } from 'react'
import { CodePanel } from './CodePanel'
import { TextArea } from './Input'

export interface CodeEditorProps {
  value: string
  onChange?: (value: string) => void
  readOnly?: boolean
  height?: string | number
  language?: string
  ariaLabel?: string
  appearance?: 'panel' | 'plain'
}

export function CodeEditor(props: CodeEditorProps) {
  const { value, onChange, readOnly, height = 320, language = 'json', ariaLabel, appearance } = props
  const container = useRef<HTMLDivElement>(null)
  const [Runtime, setRuntime] = useState<typeof import('./CodeEditorRuntime').default>()
  const [focused, setFocused] = useState(false)

  useEffect(() => {
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return
      observer.disconnect()
      // A failed chunk request leaves the same controlled text field usable.
      void import('./CodeEditorRuntime').then(module => setRuntime(() => module.default)).catch(() => {})
    })
    observer.observe(container.current!)
    return () => observer.disconnect()
  }, [])

  const editor = <div ref={container} className={height === '100%' ? 'absolute inset-0' : undefined} style={{ height }}>
    {Runtime && !focused ? <Runtime {...props} language={language} /> :
      <TextArea className="block h-full resize-none border-0 font-mono" aria-label={ariaLabel} spellCheck={false}
        value={value} readOnly={readOnly} onChange={event => onChange?.(event.target.value)}
        onFocus={() => setFocused(true)} onBlur={() => setFocused(false)} />}
  </div>
  if (appearance === 'plain') return <div className={`overflow-hidden rounded border ${readOnly ? 'border-gray-500 opacity-60 dark:border-gray-500' : 'border-gray-300 dark:border-gray-600'}`}>{editor}</div>
  return <CodePanel language={language} padded={false} className={height === '100%' ? 'acme-code-panel--fill' : undefined}>{editor}</CodePanel>
}
