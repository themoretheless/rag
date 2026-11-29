// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { flushSync } from 'svelte'
import { goWiki } from '@/lib/router.svelte'
import { ui } from '@/lib/state/ui.svelte'
import { wiki } from '@/lib/state/wiki.svelte'
import { wikiLinks } from '@/lib/state/wikiLinks.svelte'
import { api } from '@/api/client'
import { doc, meta } from '@/test/fixtures'
import WikiArticle from './WikiArticle.svelte'

vi.mock('@/api/client', () => ({ api: { wikiList: vi.fn(), document: vi.fn() } }))
vi.mock('@/lib/router.svelte', () => ({ goWiki: vi.fn(), goGraph: vi.fn(), route: { name: 'wiki', query: {} } }))
vi.mock('./WikiHome.svelte', async () => ({ default: (await import('../../test/Stub.svelte')).default }))

beforeEach(() => {
  vi.clearAllMocks()
  wikiLinks.clear()
  vi.mocked(api.wikiList).mockResolvedValue({ ok: true, count: 0, pages: [] })
  ui.locale = 'en'
  wiki.editing = false
  wiki.pages = [meta('b', 'Beta Page', { slug: 'beta' })]
  wiki.current = doc('a', '# Heading\n\nSee [[Beta Page]] and [[Missing]].', { title: 'Alpha', uri: 'wiki://alpha' })
})

describe('WikiArticle', () => {
  it('renders WikiHome when no page is open', () => {
    wiki.current = null
    render(WikiArticle)
    expect(screen.getByTestId('stub')).toBeInTheDocument()
  })

  it('renders title, meta and markdown body', () => {
    render(WikiArticle)
    expect(screen.getByRole('heading', { level: 1, name: 'Alpha' })).toBeInTheDocument()
    expect(screen.getByText('wiki://alpha')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Heading' })).toBeInTheDocument()
    expect(screen.getByRole('navigation', { name: ui.t('outline') })).toBeInTheDocument()
  })

  it('marks missing wikilinks and routes known ones', async () => {
    const { container } = render(WikiArticle)
    const links = () => container.querySelectorAll<HTMLAnchorElement>('a[data-wikilink]')
    expect(links()).toHaveLength(2)
    // Not in the loaded catalog page: unverified until the server answers, then missing.
    expect(links()[1]).toHaveClass('unverified')
    expect(links()[1]).not.toHaveClass('missing')
    await waitFor(() => expect(links()[1]).toHaveClass('missing'))
    expect(api.wikiList).toHaveBeenCalledWith({ q: 'missing', limit: 50 })
    await fireEvent.click(links()[0]!)
    expect(goWiki).toHaveBeenCalledWith('b')
    await fireEvent.click(links()[1]!)
    await waitFor(() => expect(api.wikiList).toHaveBeenCalledTimes(2))
    expect(goWiki).toHaveBeenCalledTimes(1)
  })

  it('resolves links outside the loaded catalog page through the API and navigates', async () => {
    vi.mocked(api.wikiList).mockResolvedValue({
      ok: true,
      count: 2,
      pages: [meta('m2', 'Missing Parts'), meta('m', 'missing')],
    })
    const { container } = render(WikiArticle)
    const link = () => container.querySelectorAll<HTMLAnchorElement>('a[data-wikilink]')[1]!
    expect(link()).toHaveClass('unverified')
    await waitFor(() => expect(link()).not.toHaveClass('unverified'))
    expect(link()).not.toHaveClass('missing')
    await fireEvent.click(link())
    await waitFor(() => expect(goWiki).toHaveBeenCalledWith('m'))
    // Cached: neither the re-render nor the click asked the server again.
    expect(api.wikiList).toHaveBeenCalledOnce()
  })

  it('keeps a link unverified when the lookup fails and retries on click', async () => {
    vi.mocked(api.wikiList).mockRejectedValueOnce(new Error('offline'))
    const { container } = render(WikiArticle)
    const link = () => container.querySelectorAll<HTMLAnchorElement>('a[data-wikilink]')[1]!
    await waitFor(() => expect(api.wikiList).toHaveBeenCalledOnce())
    await new Promise((resolve) => setTimeout(resolve, 0))
    flushSync()
    expect(link()).toHaveClass('unverified')
    vi.mocked(api.wikiList).mockResolvedValue({ ok: true, count: 1, pages: [meta('m', 'Missing')] })
    await fireEvent.click(link())
    await waitFor(() => expect(goWiki).toHaveBeenCalledWith('m'))
  })

  it('activates wikilinks from the keyboard', async () => {
    const { container } = render(WikiArticle)
    const link = container.querySelector<HTMLAnchorElement>('a[data-wikilink]')!
    await fireEvent.keyDown(link, { key: 'Enter' })
    expect(goWiki).toHaveBeenCalledOnce()
    expect(goWiki).toHaveBeenCalledWith('b')
  })

  it('activates wikilinks with the Space key exactly once', async () => {
    const { container } = render(WikiArticle)
    const link = container.querySelector<HTMLAnchorElement>('a[data-wikilink]')!
    await fireEvent.keyDown(link, { key: ' ' })
    expect(goWiki).toHaveBeenCalledOnce()
    expect(goWiki).toHaveBeenCalledWith('b')
  })

  it('ignores other keys on wikilinks', async () => {
    const { container } = render(WikiArticle)
    const link = container.querySelector<HTMLAnchorElement>('a[data-wikilink]')!
    await fireEvent.keyDown(link, { key: 'a' })
    expect(goWiki).not.toHaveBeenCalled()
  })

  it('re-renders when the open page changes', () => {
    render(WikiArticle)
    wiki.current = doc('c', 'Plain body', { title: 'Gamma' })
    flushSync()
    expect(screen.getByRole('heading', { level: 1, name: 'Gamma' })).toBeInTheDocument()
    expect(screen.getByText('Plain body')).toBeInTheDocument()
  })
})
