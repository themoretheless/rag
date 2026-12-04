/** Notion/Obsidian-ish markdown → HTML for wiki article view. */

function escapeHtml(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
}

function linkResolved(key: string, titles: Set<string>, slugs: Set<string>): boolean {
  const k = key.trim()
  if (titles.has(k) || slugs.has(k)) return true
  const lower = k.toLowerCase()
  for (const t of titles) if (t.toLowerCase() === lower) return true
  for (const s of slugs) if (s.toLowerCase() === lower) return true
  return false
}

const TOKEN_SENTINEL = '\uE000'

function inlineFormat(text: string, titles: Set<string>, slugs: Set<string>): string {
  const tokens: string[] = []
  const stash = (html: string): string => {
    const idx = tokens.length
    tokens.push(html)
    return `${TOKEN_SENTINEL}TOK${idx}${TOKEN_SENTINEL}`
  }

  let s = text.replaceAll(TOKEN_SENTINEL, '')
  // Protect inline `code` spans before any wikilink / tag / emphasis parsing.
  s = s.replace(/`([^`]+)`/g, (_m, code: string) => stash(`<code>${escapeHtml(code)}</code>`))
  // Protect [[target|label]] / [[target]] using unescaped target keys and labels.
  s = s.replace(/\[\[([^\]]+)\]\]/g, (_m, inner: string) => {
    const parts = inner.split('|')
    const key = (parts[0] ?? '').trim()
    const label = (parts[1] ?? key).trim()
    const ok = linkResolved(key, titles, slugs)
    const cls = ok ? 'wikilink' : 'wikilink missing'
    return stash(
      `<a href="#" class="${cls}" data-wikilink="${escapeHtml(key)}">${escapeHtml(label)}</a>`,
    )
  })

  s = escapeHtml(s)
  // **bold**
  s = s.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
  // *italic*
  s = s.replace(/(^|[^*])\*([^*]+)\*(?!\*)/g, '$1<em>$2</em>')
  // #tags (only outside code and wikilink attributes)
  s = s.replace(/(^|\s)#([A-Za-z0-9_/-]+)/g, '$1<span class="tag">#$2</span>')
  return s.replace(/\uE000TOK(\d+)\uE000/g, (_m, idx: string) => tokens[Number(idx)] ?? '')
}

/**
 * Split a GFM pipe row into cell strings (outer pipes optional).
 * Pipes inside `[[wikilinks]]` or `code` are not cell separators.
 */
function splitPipeCells(line: string): string[] {
  let s = line.trim()
  if (s.startsWith('|')) s = s.slice(1)
  if (s.endsWith('|')) s = s.slice(0, -1)

  const cells: string[] = []
  let cur = ''
  let i = 0
  while (i < s.length) {
    // wikilink: [[...]] (may contain |)
    if (s[i] === '[' && s[i + 1] === '[') {
      const end = s.indexOf(']]', i + 2)
      if (end !== -1) {
        cur += s.slice(i, end + 2)
        i = end + 2
        continue
      }
    }
    // inline code: `...`
    if (s[i] === '`') {
      const end = s.indexOf('`', i + 1)
      if (end !== -1) {
        cur += s.slice(i, end + 1)
        i = end + 1
        continue
      }
    }
    if (s[i] === '|') {
      cells.push(cur.trim())
      cur = ''
      i++
      continue
    }
    cur += s.charAt(i)
    i++
  }
  cells.push(cur.trim())
  return cells
}

/** GFM separator: | --- | :---: | ---: | (colons set alignment). */
function isSeparatorRow(line: string): boolean {
  const t = line.trim()
  if (!t || !t.includes('-')) return false
  // Only pipes, dashes, colons, spaces
  if (!/^[\s|:-]+$/.test(t)) return false
  const cells = splitPipeCells(t)
  if (cells.length === 0) return false
  return cells.every((c) => /^:?-{1,}:?$/.test(c))
}

/** A pipe row with at least one cell separator (not a bare paragraph). */
function isPipeRow(line: string): boolean {
  const t = line.trim()
  if (!t.includes('|')) return false
  // Avoid treating bare | or non-tabular lines as rows
  const cells = splitPipeCells(t)
  return cells.length >= 1 && (t.match(/\|/g) ?? []).length >= 1
}

type CellAlign = 'left' | 'center' | 'right' | null

function parseAligns(sepCells: string[]): CellAlign[] {
  return sepCells.map((c) => {
    const left = c.startsWith(':')
    const right = c.endsWith(':')
    if (left && right) return 'center'
    if (right) return 'right'
    if (left) return 'left'
    return null
  })
}

function alignAttr(a: CellAlign | undefined): string {
  if (!a) return ''
  return ` align="${a}"`
}

export interface OutlineHeading {
  id: string
  level: 1 | 2 | 3
  text: string
}

/** Plain heading text for outline labels (strips common inline markdown). */
function plainHeadingText(raw: string): string {
  return raw
    .replace(/\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_m, t: string, l?: string) =>
      (l ?? t).trim(),
    )
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\*\*([^*]+)\*\*/g, '$1')
    .replace(/(^|[^*])\*([^*]+)\*(?!\*)/g, '$1$2')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .trim()
}

function slugifyHeading(text: string): string {
  const base = text
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/[^a-z0-9\s-]/g, '')
    .trim()
    .replace(/\s+/g, '-')
    .replace(/-+/g, '-')
  return base || 'section'
}

function parseFenceOpen(line: string): { ch: '`' | '~'; len: number; lang: string } | null {
  const m = line.match(/^ {0,3}(`{3,}|~{3,})(.*)$/)
  if (!m) return null
  const fence = m[1] ?? ''
  const ch = fence[0] as '`' | '~'
  const info = (m[2] ?? '').trim()
  if (ch === '`' && info.includes('`')) return null
  const langToken = info.split(/\s+/)[0] ?? ''
  const lang = /^[A-Za-z0-9_+-]+$/.test(langToken) ? langToken.toLowerCase() : ''
  return { ch, len: fence.length, lang }
}

function isFenceClose(line: string, ch: '`' | '~', openLen: number): boolean {
  const trimmed = line.replace(/^ {0,3}/, '')
  let count = 0
  while (count < trimmed.length && trimmed[count] === ch) count++
  if (count < openLen) return false
  return trimmed.slice(count).trim() === ''
}

function flushFence(codeBuf: string[], codeLanguage: string): string {
  const source = escapeHtml(codeBuf.join('\n'))
  if (codeLanguage === 'mermaid') {
    // Mermaid is rendered after Svelte mounts the escaped article HTML. Keeping the
    // source as text content makes the intermediate DOM safe and gives the renderer a
    // useful fallback when a diagram has invalid syntax.
    return `<div class="mermaid-diagram" data-mermaid-source>${source}</div>`
  }
  const languageClass = codeLanguage ? ` class="language-${escapeHtml(codeLanguage)}"` : ''
  return `<pre><code${languageClass}>${source}</code></pre>`
}

/**
 * Collect # / ## / ### headings from wiki markdown (skips fenced code).
 * Ids are unique per document and match renderWikiHtml anchors.
 */
export function extractHeadings(content: string): OutlineHeading[] {
  const lines = content.replace(/\r\n/g, '\n').split('\n')
  const out: OutlineHeading[] = []
  const used = new Map<string, number>()
  let activeFence: { ch: '`' | '~'; len: number } | null = null

  for (const line of lines) {
    if (activeFence) {
      if (isFenceClose(line, activeFence.ch, activeFence.len)) {
        activeFence = null
      }
      continue
    }
    const open = parseFenceOpen(line)
    if (open) {
      activeFence = { ch: open.ch, len: open.len }
      continue
    }
    const m = line.trimEnd().match(/^(#{1,3})\s+(.+)$/)
    if (!m) continue
    const level = (m[1] ?? '').length as 1 | 2 | 3
    const text = plainHeadingText(m[2] ?? '')
    if (!text) continue
    let id = slugifyHeading(text)
    const n = used.get(id) ?? 0
    used.set(id, n + 1)
    if (n > 0) id = `${id}-${n}`
    out.push({ id, level, text })
  }
  return out
}

function nextHeadingId(raw: string, usedIds: Map<string, number>): string {
  const text = plainHeadingText(raw)
  let id = slugifyHeading(text)
  const n = usedIds.get(id) ?? 0
  usedIds.set(id, n + 1)
  if (n > 0) id = `${id}-${n}`
  return id
}

function renderTable(
  header: string[],
  aligns: CellAlign[],
  body: string[][],
  titles: Set<string>,
  slugs: Set<string>,
): string {
  const th = header
    .map((cell, i) => {
      const a = aligns[i] ?? null
      return `<th${alignAttr(a)}>${inlineFormat(cell, titles, slugs)}</th>`
    })
    .join('')
  const rows = body
    .map((row) => {
      // Pad/truncate to header width for stable columns
      const cells: string[] = []
      for (let i = 0; i < header.length; i++) {
        cells.push(row[i] ?? '')
      }
      // Extra cells beyond header still render
      for (let i = header.length; i < row.length; i++) {
        cells.push(row[i] ?? '')
      }
      const tds = cells
        .map((cell, i) => {
          const a = aligns[i] ?? null
          return `<td${alignAttr(a)}>${inlineFormat(cell, titles, slugs)}</td>`
        })
        .join('')
      return `<tr>${tds}</tr>`
    })
    .join('')
  return `<table><thead><tr>${th}</tr></thead><tbody>${rows}</tbody></table>`
}

export function renderWikiHtml(
  content: string,
  titles: Set<string>,
  slugs: Set<string>,
): string {
  const lines = content.replace(/\r\n/g, '\n').split('\n')
  const out: string[] = []
  let activeFence: { ch: '`' | '~'; len: number; lang: string } | null = null
  let codeBuf: string[] = []
  let listKind: 'ul' | 'ol' | null = null
  let i = 0
  const usedIds = new Map<string, number>()

  const closeList = () => {
    if (listKind) {
      out.push(`</${listKind}>`)
      listKind = null
    }
  }

  while (i < lines.length) {
    const line = lines[i] ?? ''

    if (activeFence) {
      if (isFenceClose(line, activeFence.ch, activeFence.len)) {
        out.push(flushFence(codeBuf, activeFence.lang))
        codeBuf = []
        activeFence = null
      } else {
        codeBuf.push(line)
      }
      i++
      continue
    }

    const fence = parseFenceOpen(line)
    if (fence) {
      closeList()
      activeFence = fence
      codeBuf = []
      i++
      continue
    }

    // GFM pipe table: header + separator (+ body rows)
    if (
      i + 1 < lines.length &&
      isPipeRow(line) &&
      !isSeparatorRow(line) &&
      isSeparatorRow(lines[i + 1] ?? '')
    ) {
      closeList()
      const header = splitPipeCells(line)
      const aligns = parseAligns(splitPipeCells(lines[i + 1] ?? ''))
      i += 2
      const body: string[][] = []
      while (i < lines.length) {
        const rowLine = lines[i] ?? ''
        if (!rowLine.trim()) break
        if (!isPipeRow(rowLine) || isSeparatorRow(rowLine)) break
        body.push(splitPipeCells(rowLine))
        i++
      }
      out.push(renderTable(header, aligns, body, titles, slugs))
      continue
    }

    const t = line.trimEnd()
    if (!t.trim()) {
      closeList()
      out.push('')
      i++
      continue
    }
    const heading = t.match(/^(#{1,3})\s+(.+)$/)
    if (heading) {
      closeList()
      const level = (heading[1] ?? '#').length
      const raw = heading[2] ?? ''
      if (plainHeadingText(raw)) {
        const id = nextHeadingId(raw, usedIds)
        out.push(
          `<h${level} id="${escapeHtml(id)}">${inlineFormat(raw, titles, slugs)}</h${level}>`,
        )
      } else {
        out.push(`<h${level}>${inlineFormat(raw, titles, slugs)}</h${level}>`)
      }
      i++
      continue
    }
    if (t.startsWith('> ')) {
      closeList()
      out.push(`<blockquote>${inlineFormat(t.slice(2), titles, slugs)}</blockquote>`)
      i++
      continue
    }
    if (t.startsWith('- ') || t.startsWith('* ')) {
      if (listKind !== 'ul') {
        closeList()
        out.push('<ul>')
        listKind = 'ul'
      }
      out.push(`<li>${inlineFormat(t.slice(2), titles, slugs)}</li>`)
      i++
      continue
    }
    const num = t.match(/^(\d+)\.\s+(.*)$/)
    if (num) {
      if (listKind !== 'ol') {
        closeList()
        out.push('<ol>')
        listKind = 'ol'
      }
      out.push(`<li value="${num[1]}">${inlineFormat(num[2] ?? '', titles, slugs)}</li>`)
      i++
      continue
    }
    closeList()
    out.push(`<p>${inlineFormat(t, titles, slugs)}</p>`)
    i++
  }
  closeList()
  if (activeFence) {
    out.push(flushFence(codeBuf, activeFence.lang))
  }

  return out.join('\n')
}
