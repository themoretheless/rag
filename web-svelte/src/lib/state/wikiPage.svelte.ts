import { api } from '@/api/client'
import type { BacklinkItem, DocumentBody, WikiPutResult } from '@/api/types'
import { createRequestGate, debounce, errorMessage, type RequestTicket } from '@/lib/async'
import { ui } from './ui.svelte'
import type { WikiCatalog } from './wikiCatalog.svelte'
import type { WikiPrefs } from './wikiPrefs.svelte'

/** ASCII slug for wiki:// keys; mirrors gateway slugify defaults. */
export function slugifyTitle(title: string): string {
  let out = ''
  for (const c of title.trim()) {
    if (/[a-zA-Z0-9]/.test(c)) {
      out += c.toLowerCase()
    } else if (c === ' ' || c === '-' || c === '_') {
      if (out.length && !out.endsWith('-')) out += '-'
    }
  }
  out = out.replace(/^-+|-+$/g, '')
  return out || 'page'
}

/** Slug of a wiki document (`wiki://slug`), falling back to its id. */
function slugOf(doc: Pick<DocumentBody, 'uri' | 'id'>): string {
  return doc.uri.replace(/^wiki:\/\//, '') || doc.id
}

function isCasConflict(e: unknown): boolean {
  const msg = errorMessage(e)
  // api client throws `HTTP ${status}: …`; gateway may also say "conflict"
  return /\bHTTP 409\b/.test(msg) || /\bconflict\b/i.test(msg)
}

/** Unsaved editor text of one page; `base` is the revision it was written against. */
export interface WikiDraft {
  title: string
  content: string
  base: number | null
}

/** sessionStorage keys: dirty drafts, and drafts set aside (conflict / cancel) per page id. */
const DRAFTS_KEY = 'rag.wiki.drafts.v1'
const STASH_KEY = 'rag.wiki.draftStash.v1'

function loadDrafts(key: string): Map<string, WikiDraft> {
  const out = new Map<string, WikiDraft>()
  try {
    const parsed: unknown = JSON.parse(sessionStorage.getItem(key) ?? '{}')
    if (!parsed || typeof parsed !== 'object') return out
    for (const [id, raw] of Object.entries(parsed as Record<string, Partial<WikiDraft> | null>)) {
      if (typeof raw?.title !== 'string' || typeof raw.content !== 'string') continue
      out.set(id, { title: raw.title, content: raw.content, base: typeof raw.base === 'number' ? raw.base : null })
    }
  } catch {
    // Storage blocked or corrupt: start without restored drafts.
  }
  return out
}

function storeDrafts(key: string, drafts: Map<string, WikiDraft>) {
  try {
    if (drafts.size) sessionStorage.setItem(key, JSON.stringify(Object.fromEntries(drafts)))
    else sessionStorage.removeItem(key)
  } catch {
    // Quota or blocked storage: the draft still lives in memory.
  }
}

/**
 * The open wiki page and its editor: load, per-page drafts (mirrored to sessionStorage
 * and restored on load), create, and CAS saves (`if_match_revision` / `if_match_etag`).
 * A conflict never drops or blindly re-sends the draft: both versions are exposed via
 * `conflict` and the user picks `keepMine` or `takeRemote`.
 */
export class WikiPage {
  loading = $state(false)
  error = $state<string | null>(null)
  current = $state<DocumentBody | null>(null)
  backlinks = $state.raw<BacklinkItem[]>([])
  editing = $state(false)
  draftTitle = $state('')
  draftContent = $state('')
  dirty = $state(false)
  history = $state<string[]>([])
  /**
   * When set, openPage for this id enters edit mode (create flow).
   * Kept until cancel/save or navigation to another page so concurrent
   * route watchers (SideNav + WikiView) do not race out of the editor.
   */
  pendingEditId = $state<string | null>(null)
  creating = $state(false)
  saving = $state(false)
  /** Set while the draft is based on an older revision than `remote`; blocks saving until resolved. */
  conflict = $state.raw<{ remote: DocumentBody } | null>(null)
  /** A draft of the open page that was set aside (took remote / cancelled) and can be restored. */
  recoverable = $state.raw<WikiDraft | null>(null)

  /** One generation per opened (or closed) page. */
  private readonly gate = createRequestGate()
  private readonly drafts = loadDrafts(DRAFTS_KEY)
  private readonly stash = loadDrafts(STASH_KEY)
  /** Revision the editor's draft was written against. */
  private draftBase: number | null = null
  private unloadGuarded = false
  private readonly persistSoon = debounce(() => {
    storeDrafts(DRAFTS_KEY, this.drafts)
  }, 300)
  private readonly onBeforeUnload = (event: BeforeUnloadEvent) => {
    this.rememberDraft()
    event.preventDefault()
  }

  constructor(
    private readonly catalog: WikiCatalog,
    private readonly prefs: WikiPrefs,
  ) {
    this.syncUnloadGuard()
  }

  /** Ask before leaving the tab while any draft is unsaved; detached again once all are clean. */
  private syncUnloadGuard() {
    const dirty = this.dirty || this.drafts.size > 0
    if (dirty === this.unloadGuarded || typeof window === 'undefined') return
    this.unloadGuarded = dirty
    if (dirty) window.addEventListener('beforeunload', this.onBeforeUnload)
    else window.removeEventListener('beforeunload', this.onBeforeUnload)
  }

  private persistDrafts() {
    this.persistSoon.cancel()
    storeDrafts(DRAFTS_KEY, this.drafts)
  }

  /** Mirror the editor into the draft map; `soon` batches the storage write while typing. */
  private rememberDraft(soon = false) {
    if (this.current && this.editing && this.dirty) {
      this.drafts.set(this.current.id, {
        title: this.draftTitle,
        content: this.draftContent,
        base: this.draftBase,
      })
      if (soon) this.persistSoon()
      else this.persistDrafts()
    }
    this.syncUnloadGuard()
  }

  private dropDraft(id: string) {
    if (this.drafts.delete(id)) this.persistDrafts()
    this.syncUnloadGuard()
  }

  /** Set a draft aside instead of discarding it; `restoreDraft` brings it back. */
  private stashDraft(id: string, draft: WikiDraft) {
    this.stash.set(id, draft)
    storeDrafts(STASH_KEY, this.stash)
    if (this.current?.id === id) this.recoverable = draft
  }

  async openPage(id: string, pushHistory = true) {
    this.rememberDraft()
    const ticket = this.gate.next()
    const previousId = this.current?.id ?? null
    this.loading = true
    this.error = null
    // Re-read after every await: a newer openPage / closePage may have superseded this one.
    const alive = () => ticket.current
    try {
      const doc = await api.document({ id })
      if (!alive()) return
      if (pushHistory && previousId && previousId !== id) this.history.push(previousId)
      this.rememberDraft()
      this.current = doc
      const draft = this.drafts.get(id)
      this.draftTitle = draft?.title ?? doc.title
      this.draftContent = draft?.content ?? doc.content
      this.dirty = Boolean(draft && (draft.title !== doc.title || draft.content !== doc.content))
      this.draftBase = draft?.base ?? doc.revision ?? null
      // A draft written against an older revision must be compared before it can be saved.
      const stale = this.dirty && this.draftBase != null && doc.revision != null && this.draftBase !== doc.revision
      this.conflict = stale ? { remote: doc } : null
      this.recoverable = this.stash.get(id) ?? null
      if (draft && !this.dirty) this.dropDraft(id)
      if (this.pendingEditId && this.pendingEditId !== id) {
        this.pendingEditId = null
      }
      this.editing = Boolean(draft) || this.pendingEditId === id
      this.prefs.touchRecent({ id: doc.id, title: doc.title, slug: slugOf(doc) })
      try {
        const bl = await api.backlinks(id)
        if (!alive()) return
        this.backlinks = bl.backlinks
      } catch {
        if (alive()) this.backlinks = []
      }
    } catch (e) {
      if (ticket.current) {
        this.error = errorMessage(e)
        this.current = null
      }
    } finally {
      if (ticket.current) this.loading = false
    }
  }

  goBack() {
    const prev = this.history.pop()
    if (prev) void this.openPage(prev, false)
  }

  /** Leave the open page (route to /wiki root shows the home dashboard). */
  closePage() {
    this.rememberDraft()
    this.gate.cancel()
    this.loading = false
    this.current = null
    this.backlinks = []
    this.editing = false
    this.dirty = false
    this.pendingEditId = null
    this.error = null
    this.conflict = null
    this.recoverable = null
  }

  startEdit() {
    if (!this.current || this.saving || this.editing) return
    this.draftTitle = this.current.title
    this.draftContent = this.current.content
    this.draftBase = this.current.revision ?? null
    this.editing = true
    this.dirty = false
  }

  cancelEdit() {
    if (this.saving) return
    const cur = this.conflict?.remote ?? this.current
    // Cancelling unsaved text sets it aside rather than destroying it.
    if (cur && this.dirty) {
      this.stashDraft(cur.id, { title: this.draftTitle, content: this.draftContent, base: this.draftBase })
    }
    this.editing = false
    this.dirty = false
    this.pendingEditId = null
    this.conflict = null
    if (cur) {
      this.current = cur
      this.draftTitle = cur.title
      this.draftContent = cur.content
      this.dropDraft(cur.id)
    }
    this.syncUnloadGuard()
  }

  markDirty() {
    this.dirty = true
    this.rememberDraft(true)
  }

  /** Put the set-aside draft of the open page back into the editor, on top of the loaded revision. */
  restoreDraft() {
    const cur = this.current
    const draft = this.recoverable
    if (!cur || !draft || this.saving || this.editing) return
    this.stash.delete(cur.id)
    storeDrafts(STASH_KEY, this.stash)
    this.recoverable = null
    this.draftTitle = draft.title
    this.draftContent = draft.content
    this.draftBase = cur.revision ?? null
    this.editing = true
    this.dirty = draft.title !== cur.title || draft.content !== cur.content
    this.rememberDraft()
    ui.toast(ui.t('draftRestored'), 'info')
  }

  /** Conflict choice: keep the draft and continue editing on top of the remote revision. */
  keepMine() {
    const remote = this.conflict?.remote
    if (!remote || this.current?.id !== remote.id || this.saving) return
    this.current = remote
    this.draftBase = remote.revision ?? null
    this.conflict = null
    this.editing = true
    this.dirty = this.draftTitle !== remote.title || this.draftContent !== remote.content
    if (this.dirty) this.rememberDraft()
    else this.dropDraft(remote.id)
  }

  /** Conflict choice: show the remote page; the draft is set aside and stays recoverable. */
  takeRemote() {
    const remote = this.conflict?.remote
    if (!remote || this.current?.id !== remote.id || this.saving) return
    const ticket = this.gate.latest
    this.current = remote
    this.stashDraft(remote.id, { title: this.draftTitle, content: this.draftContent, base: this.draftBase })
    this.conflict = null
    this.pendingEditId = null
    this.draftTitle = remote.title
    this.draftContent = remote.content
    this.draftBase = remote.revision ?? null
    this.dirty = false
    this.editing = false
    this.dropDraft(remote.id)
    api.backlinks(remote.id).then(
      (bl) => {
        if (this.isCurrentPage(remote.id, ticket)) this.backlinks = bl.backlinks
      },
      () => {
        if (this.isCurrentPage(remote.id, ticket)) this.backlinks = []
      },
    )
    ui.toast(ui.t('saveConflictReloaded'), 'info')
  }

  /**
   * Prompt for a title (unless given), POST /v1/wiki to create, refresh catalog.
   * Returns the new document id; caller should route to /wiki/:id so openPage
   * enters the editor via pendingEditId.
   */
  async createPage(title?: string): Promise<string | null> {
    if (this.creating || this.saving) return null
    let t = title?.trim() ?? ''
    if (!t) {
      const raw = window.prompt(ui.t('createPrompt'))
      if (raw == null) return null
      t = raw.trim()
    }
    if (!t) {
      ui.toast(ui.t('createTitleRequired'), 'error')
      return null
    }
    const slug = this.catalog.uniqueSlug(slugifyTitle(t))
    this.creating = true
    try {
      const res = await api.createWiki({
        slug,
        title: t,
        content: `# ${t}\n\n`,
        kind: 'wiki',
      })
      const id = res.document_id
      if (!id) {
        ui.toast(ui.t('createNoId'), 'error')
        return null
      }
      this.pendingEditId = id
      // Clear filter/facet so the new page is visible in the catalog list.
      this.catalog.clearScope()
      await this.catalog.load()
      this.prefs.touchRecent({ id, title: t, slug })
      ui.toast(ui.t('pageCreated'), 'ok')
      return id
    } catch (e) {
      if (isCasConflict(e)) {
        ui.toast(
          ui.locale === 'ru'
            ? 'Страница с таким адресом уже существует. Выберите другое название.'
            : 'A page with this address already exists. Choose another title.',
          'error',
        )
        return null
      }
      ui.toast(errorMessage(e), 'error')
      throw e
    } finally {
      this.creating = false
    }
  }

  private isCurrentPage(id: string, ticket: RequestTicket): boolean {
    return ticket.current && this.current?.id === id
  }

  /** CAS write of a draft against the revision / ETag the editor started from. */
  private writeSnapshot(cur: DocumentBody, title: string, content: string) {
    return api.putWiki({
      slug: slugOf(cur),
      id: cur.id,
      uri: cur.uri,
      title,
      content,
      ...(cur.revision != null ? { if_match_revision: cur.revision } : {}),
      ...(cur.etag != null ? { if_match_etag: cur.etag } : {}),
    })
  }

  /** Advance only the saved baseline; newer keystrokes remain an editable draft. */
  private applySaved(
    cur: DocumentBody,
    ticket: RequestTicket,
    title: string,
    content: string,
    res: WikiPutResult,
  ) {
    const cached = this.drafts.get(cur.id)
    if (cached?.title === title && cached.content === content) this.dropDraft(cur.id)
    else if (cached) {
      // Later keystrokes now sit on top of the revision this save produced.
      cached.base = res.revision
      this.persistDrafts()
    }
    if (!this.isCurrentPage(cur.id, ticket)) return
    this.current = { ...cur, title, content, revision: res.revision, etag: res.etag }
    this.draftBase = res.revision
    this.pendingEditId = null
    this.dirty = this.draftTitle !== title || this.draftContent !== content
    this.editing = this.dirty
    if (this.dirty) this.rememberDraft()
    else this.dropDraft(cur.id)
    this.prefs.touchRecent({ id: cur.id, title, slug: res.slug })
  }

  /**
   * A conflict belongs only to the page where this save started. The draft is kept (and
   * persisted) and nothing is re-sent: `conflict` exposes the remote version next to the
   * draft until the user picks `keepMine` or `takeRemote`.
   */
  private async handleCasConflict(cur: DocumentBody, ticket: RequestTicket) {
    if (!this.isCurrentPage(cur.id, ticket)) return
    this.rememberDraft()
    ui.toast(ui.t('saveConflictToast'), 'error')
    const remote = await api.document({ id: cur.id })
    if (!this.isCurrentPage(cur.id, ticket)) return
    this.conflict = { remote }
  }

  async save() {
    const cur = this.current
    if (!cur || this.saving || !this.editing || !this.dirty || this.conflict) return
    const ticket = this.gate.latest
    const title = this.draftTitle
    const content = this.draftContent
    this.saving = true
    try {
      try {
        const res = await this.writeSnapshot(cur, title, content)
        this.applySaved(cur, ticket, title, content, res)
        await this.catalog.load()
        ui.toast(ui.t('saved'), 'ok')
      } catch (cause) {
        if (!isCasConflict(cause)) throw cause
        await this.handleCasConflict(cur, ticket)
      }
    } catch (cause) {
      ui.toast(errorMessage(cause), 'error')
      throw cause
    } finally {
      this.saving = false
    }
  }
}
