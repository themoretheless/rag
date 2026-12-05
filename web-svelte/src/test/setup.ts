import '@testing-library/jest-dom/vitest'

// Node ≥ 25 exposes an experimental global `localStorage`/`sessionStorage`
// getter that evaluates to `undefined` unless `--localstorage-file` is given.
// Vitest copies Node's own globals over the jsdom window, so the broken
// getter replaces jsdom's working storage and DOM tests see
// `localStorage === undefined`. Detect the getter-only descriptor and install
// a small in-memory Storage instead. On older Node (CI pins 22) the
// descriptors are plain values and this is a no-op.
class MemoryStorage implements Storage {
  private readonly data = new Map<string, string>()

  get length(): number {
    return this.data.size
  }

  clear(): void {
    this.data.clear()
  }

  getItem(key: string): string | null {
    return this.data.get(key) ?? null
  }

  key(index: number): string | null {
    return [...this.data.keys()][index] ?? null
  }

  removeItem(key: string): void {
    this.data.delete(key)
  }

  setItem(key: string, value: string): void {
    this.data.set(key, value)
  }
}

if (typeof window !== 'undefined') {
  const shadowed = (key: 'localStorage' | 'sessionStorage') => {
    const desc = Object.getOwnPropertyDescriptor(globalThis, key)
    return desc !== undefined && typeof desc.get === 'function'
  }
  for (const key of ['localStorage', 'sessionStorage'] as const) {
    if (shadowed(key)) {
      Object.defineProperty(globalThis, key, {
        value: new MemoryStorage(),
        configurable: true,
        writable: true,
      })
    }
  }
}
