import type { ServerUser } from '../server-api'

const palette = {
  emerald: ['#10b981', '#059669', '16,185,129', '#047857', '#34d399'],
  amber: ['#f59e0b', '#d97706', '245,158,11', '#b45309', '#fbbf24'],
  rose: ['#f43f5e', '#e11d48', '244,63,94', '#be123c', '#fb7185'],
  violet: ['#8b5cf6', '#7c3aed', '139,92,246', '#6d28d9', '#a78bfa'],
  blue: ['#3b82f6', '#2563eb', '59,130,246', '#1d4ed8', '#60a5fa'],
  cyan: ['#06b6d4', '#0891b2', '6,182,212', '#0e7490', '#22d3ee'],
} as const

export function applyAppearance(user: ServerUser | null): () => void {
  const root = document.documentElement
  const settings = user?.settings ?? {}
  const mode = settings.themeMode
  const media = window.matchMedia?.('(prefers-color-scheme: dark)')
  const accent = settings.accentColor
  const [base, hover, rgb, lightText, darkText] = palette[typeof accent === 'string' && accent in palette ? accent as keyof typeof palette : 'emerald']
  const sync = () => {
    const dark = mode === 'dark' || (mode !== 'light' && media?.matches === true)
    root.classList.toggle('dark', dark)
    root.style.setProperty('--accent-subtle', `rgba(${rgb}, ${dark ? '0.12' : '0.1'})`)
    root.style.setProperty('--accent-text', dark ? darkText : lightText)
  }
  sync()
  if (mode !== 'dark' && mode !== 'light') media?.addEventListener('change', sync)
  root.style.setProperty('--accent', base)
  root.style.setProperty('--accent-hover', hover)
  root.style.setProperty('--accent-subtle-hover', `rgba(${rgb}, 0.18)`)
  root.style.setProperty('--accent-muted', `rgba(${rgb}, 0.5)`)
  return () => { media?.removeEventListener('change', sync) }
}
