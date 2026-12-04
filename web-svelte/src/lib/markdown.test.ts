// @vitest-environment jsdom

import { describe, expect, it } from 'vitest'
import mermaid from 'mermaid'
import { renderWikiHtml } from './markdown'

const emptySet = new Set<string>()

describe('Mermaid wiki fences', () => {
  it('emits an escaped Mermaid render target instead of a code block', () => {
    const html = renderWikiHtml(
      ['```mermaid', 'flowchart LR', '  A[Input] --> B[Output]', '```'].join('\n'),
      emptySet,
      emptySet,
    )

    expect(html).toContain('class="mermaid-diagram"')
    expect(html).toContain('data-mermaid-source')
    expect(html).toContain('A[Input] --&gt; B[Output]')
    expect(html).not.toContain('<pre>')
  })

  it('recognizes the Mermaid language case-insensitively', () => {
    const html = renderWikiHtml('```MERMAID\nsequenceDiagram\nA->>B: Ping\n```', emptySet, emptySet)

    expect(html).toContain('class="mermaid-diagram"')
  })

  it('keeps non-Mermaid fences as syntax-labelled code', () => {
    const html = renderWikiHtml('```rust\nfn main() {}\n```', emptySet, emptySet)

    expect(html).toBe('<pre><code class="language-rust">fn main() {}</code></pre>')
  })

  it('never injects HTML from a diagram source', () => {
    const html = renderWikiHtml(
      '```mermaid\nflowchart LR\nA[<img src=x onerror=alert(1)>] --> B\n```',
      emptySet,
      emptySet,
    )

    expect(html).toContain('&lt;img src=x onerror=alert(1)&gt;')
    expect(html).not.toContain('<img')
  })
})

describe('Mermaid syntax used by the wiki', () => {
  const diagrams = {
    flowchart: 'flowchart LR\nClient --> API\nAPI --> DB[(MySQL)]',
    sequence: 'sequenceDiagram\nClient->>API: Redeem\nAPI-->>Client: Result',
    state: 'stateDiagram-v2\n[*] --> Pending\nPending --> Rewarded',
    er: 'erDiagram\nREFERRER ||--o{ REFERRAL : invites',
  }

  for (const [name, source] of Object.entries(diagrams)) {
    it(`parses the ${name} diagram`, async () => {
      await expect(mermaid.parse(source)).resolves.toBeTruthy()
    })
  }
})

describe('Inline escaping, headings, and lists', () => {
  it('resolves wikilinks with & without double-escaping and keeps #tags out of attributes', () => {
    const html = renderWikiHtml(
      'See [[R&D|R&D Team]] and [[Notes #v2]] plus `a #b *c*` and **ok**.',
      new Set(['R&D', 'Notes #v2']),
      new Set(),
    )
    expect(html).toContain('data-wikilink="R&amp;D">R&amp;D Team</a>')
    expect(html).not.toContain('&amp;amp;')
    expect(html).toContain('data-wikilink="Notes #v2"')
    expect(html).not.toContain('data-wikilink="Notes <span')
    expect(html).toContain('<code>a #b *c*</code>')
    expect(html).toContain('<strong>ok</strong>')
  })

  it('keeps unordered lists with value= separate from ordered lists', () => {
    const html = renderWikiHtml('- key value=1\n\n1. first', emptySet, emptySet)
    expect(html).toContain('<ul>\n<li>key value=1</li>\n</ul>')
    expect(html).toContain('<ol>\n<li value="1">first</li>\n</ol>')
  })
})
