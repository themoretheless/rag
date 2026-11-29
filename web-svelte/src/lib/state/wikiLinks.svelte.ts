import { SvelteMap } from 'svelte/reactivity'
import { api } from '@/api/client'
import { ApiError } from '@/api/http'
import { slugifyTitle } from './wikiPage.svelte'

export type WikiLinkStatus = 'known' | 'missing' | 'unverified'

/** Page id, `null` when the server confirmed the page is absent, `undefined` when it could not say. */
type Lookup = string | null | undefined

const LOOKUP_LIMIT = 50
const CONCURRENCY = 4
/** Links `renderWikiHtml` could not find in the loaded catalog page. */
const LOCAL_MISS = /class="wikilink missing" data-wikilink="([^"]*)"/g

function unescapeAttr(s: string): string {
  return s
    .replace(/&quot;/g, '"')
    .replace(/&gt;/g, '>')
    .replace(/&lt;/g, '<')
    .replace(/&amp;/g, '&')
}

const norm = (key: string) => key.trim().toLowerCase()

/**
 * Server-side resolution of wiki links the loaded catalog page does not contain
 * (the catalog is one cursor page, narrowed by the sidebar filter). Results are cached
 * for the session; a link stays "unverified" until the server has answered.
 */
export class WikiLinkResolver {
  /** Normalized link key → page id, or `null` once the server confirmed it is missing. */
  private readonly resolved = new SvelteMap<string, string | null>()
  private readonly inFlight = new Map<string, Promise<Lookup>>()

  status(key: string): WikiLinkStatus {
    const k = norm(key)
    if (!k) return 'missing'
    const id = this.resolved.get(k)
    if (id === undefined) return 'unverified'
    return id === null ? 'missing' : 'known'
  }

  private async lookup(key: string): Promise<Lookup> {
    const wanted = norm(key)
    const list = await api.wikiList({ q: key.trim(), limit: LOOKUP_LIMIT })
    const hit = list.pages.find((p) => p.title.toLowerCase() === wanted || p.slug.toLowerCase() === wanted)
    if (hit) return hit.id
    // A complete result set without an exact match means the page does not exist.
    if (list.pages.length < LOOKUP_LIMIT) return null
    // Truncated result set: try the slug directly; a 404 here still proves nothing about titles.
    try {
      return (await api.document({ uri: `wiki://${slugifyTitle(key)}` })).id
    } catch (cause) {
      if (cause instanceof ApiError && cause.status === 404) return undefined
      throw cause
    }
  }

  /** One request per key at a time; a failed lookup is not cached, so it can be retried. */
  private fetch(key: string): Promise<Lookup> {
    const k = norm(key)
    let pending = this.inFlight.get(k)
    if (!pending) {
      pending = this.lookup(key)
        .catch(() => undefined)
        .finally(() => this.inFlight.delete(k))
      this.inFlight.set(k, pending)
    }
    return pending
  }

  /**
   * Page id for a link key, or `null` when it is missing or could not be verified.
   * `force` re-asks the server about a cached miss (the page may have been created since).
   */
  async resolve(key: string, force = false): Promise<string | null> {
    const k = norm(key)
    if (!k) return null
    const cached = this.resolved.get(k)
    if (cached !== undefined && !(force && cached === null)) return cached
    const id = await this.fetch(key)
    if (id !== undefined) this.resolved.set(k, id)
    return id ?? null
  }

  /** Resolve many keys with bounded concurrency and publish the answers in one batch. */
  async resolveAll(keys: readonly string[]): Promise<void> {
    const queue = [...new Set(keys.map(norm))].filter((k) => k && !this.resolved.has(k))
    const answers: [string, string | null][] = []
    const worker = async () => {
      for (let k = queue.shift(); k !== undefined; k = queue.shift()) {
        const id = await this.fetch(k)
        if (id !== undefined) answers.push([k, id])
      }
    }
    await Promise.all(Array.from({ length: Math.min(CONCURRENCY, queue.length) }, worker))
    for (const [k, id] of answers) this.resolved.set(k, id)
  }

  /** Keys of locally unresolved links in rendered wiki HTML that the server has not answered for. */
  unverifiedKeys(html: string): string[] {
    const keys = new Set<string>()
    for (const m of html.matchAll(LOCAL_MISS)) {
      const key = unescapeAttr(m[1] ?? '')
      if (this.status(key) === 'unverified') keys.add(key)
    }
    return [...keys]
  }

  /** Re-class locally unresolved links by what the server said: known, missing or still unverified. */
  annotate(html: string): string {
    return html.replace(LOCAL_MISS, (whole, raw: string) => {
      const status = this.status(unescapeAttr(raw))
      if (status === 'missing') return whole
      const cls = status === 'known' ? 'wikilink' : 'wikilink unverified'
      return `class="${cls}" data-wikilink="${raw}"`
    })
  }

  clear() {
    this.resolved.clear()
  }
}

export const wikiLinks = new WikiLinkResolver()
