import { formatMessage, setActiveLocale, type Locale, type MessageKey } from '@/lib/i18n'

export type Theme = 'dark' | 'light' | 'system'

const THEME_KEY = 'rag-theme'
const LOCALE_KEY = 'rag-locale'

const VALID_THEMES: readonly Theme[] = ['dark', 'light', 'system']

function isTheme(value: unknown): value is Theme {
  return typeof value === 'string' && VALID_THEMES.includes(value as Theme)
}

function readStorage(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function writeStorage(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // Ignore storage failures in restricted contexts.
  }
}

/** Colour theme and interface language, persisted in localStorage. */
export class Appearance {
  theme = $state<Theme>('dark')
  locale = $state<Locale>('ru')

  /** Translate a shell/wiki UI string for the active locale. */
  t(key: MessageKey, params?: Record<string, string | number>): string {
    return formatMessage(this.locale, key, params)
  }

  /** Restore the saved theme and locale and apply them to the document. */
  hydrate() {
    const saved = readStorage(THEME_KEY)
    if (isTheme(saved)) this.theme = saved
    this.applyTheme()
    this.hydrateLocale()
  }

  hydrateLocale() {
    const saved = readStorage(LOCALE_KEY)
    if (saved === 'en' || saved === 'ru') this.locale = saved
    setActiveLocale(this.locale)
  }

  setLocale(next: Locale) {
    this.locale = next
    setActiveLocale(next)
    writeStorage(LOCALE_KEY, next)
  }

  setTheme(next: Theme) {
    const safeNext: Theme = isTheme(next) ? next : 'dark'
    this.theme = safeNext
    writeStorage(THEME_KEY, safeNext)
    this.applyTheme()
  }

  /** Write the effective mode (`system` resolved through the OS preference) to `<html data-theme>`. */
  applyTheme() {
    const mode =
      this.theme === 'system'
        ? window.matchMedia('(prefers-color-scheme: dark)').matches
          ? 'dark'
          : 'light'
        : this.theme
    document.documentElement.dataset.theme = mode
  }
}
