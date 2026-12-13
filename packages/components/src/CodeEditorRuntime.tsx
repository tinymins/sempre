import { json, jsonLanguage } from '@codemirror/lang-json'
import { linter, lintGutter } from '@codemirror/lint'
import CodeMirror, { EditorState, EditorView } from '@uiw/react-codemirror'
import { parse, printParseErrorCode, type ParseError } from 'jsonc-parser'
import { useEffect, useMemo, useState } from 'react'
import type { CodeEditorProps } from './CodeEditor'

const jsonc = [
  json(),
  jsonLanguage.data.of({ commentTokens: { line: '//', block: { open: '/*', close: '*/' } } }),
  lintGutter(),
  linter(view => {
    const errors: ParseError[] = []
    parse(view.state.doc.toString(), errors, { allowTrailingComma: true, allowEmptyContent: true })
    return errors.map(({ offset, length, error }) => ({
      from: offset,
      to: offset + length,
      severity: 'error' as const,
      message: printParseErrorCode(error).replace(/([a-z])([A-Z])/g, '$1 $2'),
    }))
  }),
]

export default function CodeEditorRuntime({ value, onChange, readOnly = false, language, ariaLabel, appearance }: CodeEditorProps) {
  const plain = appearance === 'plain'
  const [dark, setDark] = useState(() => document.documentElement.classList.contains('dark'))
  useEffect(() => {
    if (plain) return
    const root = document.documentElement
    const observer = new MutationObserver(() => setDark(root.classList.contains('dark')))
    observer.observe(root, { attributes: true, attributeFilter: ['class'] })
    return () => observer.disconnect()
  }, [plain])

  const extensions = useMemo(() => [
    EditorView.lineWrapping,
    EditorState.tabSize.of(2),
    EditorView.contentAttributes.of({ 'aria-label': ariaLabel ?? language ?? '', 'aria-readonly': String(readOnly) }),
    language === 'json' ? jsonc : [],
  ], [ariaLabel, language, readOnly])

  return <CodeMirror className="h-full" height="100%" theme={plain || dark ? 'dark' : 'light'}
    value={value} extensions={extensions} readOnly={readOnly} editable={!readOnly} onChange={readOnly ? undefined : onChange} />
}
