// @vitest-environment jsdom
import { render, screen, fireEvent, waitFor } from '@testing-library/svelte'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { api } from '@/api/client'
import CodeExplorerView from './CodeExplorerView.svelte'
import type { CodeSymbol, CodeSource } from '@/api/types'

vi.mock('@/api/client', () => ({
  api: { codeMap: vi.fn(), codeSource: vi.fn(), codeImpact: vi.fn(), codePath: vi.fn() },
}))
const mocked = vi.mocked(api)
const start: CodeSymbol = {
  id: 'start-id',
  project: 'demo',
  name: 'start',
  qualified_name: 'start',
  path: '/src/lib.rs',
  start_line: 1,
  end_line: 1,
  kind: 'function',
}
const leaf: CodeSymbol = {
  ...start,
  id: 'leaf-id',
  name: 'leaf',
  qualified_name: 'leaf',
  start_line: 2,
  end_line: 2,
}
const source = (symbol: CodeSymbol): CodeSource => ({
  found: true,
  code: `fn ${symbol.name}(){}`,
  symbol,
  filesystem_read: false,
})
beforeEach(() => {
  vi.resetAllMocks()
  mocked.codeMap.mockResolvedValue({
    index_rev: 3,
    nodes: [start, leaf],
    edges: [
      {
        source: start.id,
        target: leaf.id,
        ambiguous: false,
        reference: { path: start.path, line: 1, column: 12 },
        resolution_basis: 'rust_ast',
      },
    ],
    components: [{ id: 'c1', symbol_ids: [start.id, leaf.id] }],
  })
  mocked.codeSource.mockImplementation(async (query) => source(query.symbol === start.id ? start : leaf))
  mocked.codeImpact.mockResolvedValue({
    items: [{ symbol: start, depth: 1 }],
    matched_symbols: 1,
    runtime_impact_proven: false,
  })
  mocked.codePath.mockResolvedValue({
    status: 'found',
    paths: [{ symbols: [start, leaf], steps: [] }],
    from: { candidates: [start], total: 1 },
    to: { candidates: [leaf], total: 1 },
    runtime_path_proven: false,
    absence_proven: false,
  })
})
describe('captured code explorer', () => {
  it('opens source, incoming dependencies and a static path with the exact project and symbol identity', async () => {
    render(CodeExplorerView)
    await screen.findByRole('button', { name: /leaf.*\/src\/lib.rs:2/ })
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть leaf' }))
    await screen.findByText('fn leaf(){}')
    expect(mocked.codeSource).toHaveBeenCalledWith(
      expect.objectContaining({ project: 'demo', symbol: 'leaf-id' }),
      expect.anything(),
    )
    await fireEvent.click(screen.getByRole('button', { name: 'Что зависит от символа' }))
    await screen.findByRole('region', { name: 'Влияние символа' })
    expect(mocked.codeImpact).toHaveBeenCalledWith(
      expect.objectContaining({ project: 'demo', symbol: 'leaf-id' }),
      expect.anything(),
    )
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть start' }))
    await screen.findByText('fn start(){}')
    await fireEvent.input(screen.getByRole('textbox', { name: 'Целевой символ' }), {
      target: { value: 'leaf' },
    })
    await fireEvent.click(screen.getByRole('button', { name: 'Найти путь' }))
    await screen.findByText('Это путь по статическим связям, не трасса исполнения.')
    expect(mocked.codePath).toHaveBeenCalledWith(
      expect.objectContaining({ project: 'demo', from: 'start-id', to: 'leaf' }),
      expect.anything(),
    )
  })
  it('sends the symbol and path filters and exposes seed ambiguity for explicit selection', async () => {
    mocked.codeMap.mockResolvedValueOnce({
      nodes: [],
      edges: [],
      seed_candidates: [start, { ...leaf, name: 'start', qualified_name: 'other::start' }],
    })
    render(CodeExplorerView)
    await screen.findByRole('region', { name: 'Выбор символа карты' })
    await fireEvent.input(screen.getByRole('textbox', { name: 'Фокус карты' }), {
      target: { value: 'price' },
    })
    await fireEvent.input(screen.getByRole('textbox', { name: 'Каталог кода' }), {
      target: { value: '/src' },
    })
    await fireEvent.click(screen.getByRole('button', { name: 'Загрузить карту' }))
    expect(mocked.codeMap).toHaveBeenLastCalledWith(
      expect.objectContaining({ symbol: 'price', path_prefix: '/src' }),
      expect.anything(),
    )
  })
  it('does not replace the selected source when an older request finishes late', async () => {
    let resolveOld!: (value: CodeSource) => void
    mocked.codeSource
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveOld = resolve
          }),
      )
      .mockResolvedValueOnce(source(leaf))
    render(CodeExplorerView)
    await screen.findByRole('button', { name: 'Открыть start' })
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть start' }))
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть leaf' }))
    await screen.findByText('fn leaf(){}')
    resolveOld(source(start))
    await waitFor(() => expect(screen.queryByText('fn start(){}')).not.toBeInTheDocument())
    expect(screen.getByText('fn leaf(){}')).toBeInTheDocument()
  })
  it('does not inherit a previous project when selecting an explicitly unprojected symbol', async () => {
    mocked.codeMap.mockResolvedValueOnce({ nodes: [start, { ...leaf, project: null }], edges: [] })
    render(CodeExplorerView)
    await screen.findByRole('button', { name: 'Открыть start' })
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть start' }))
    await screen.findByText('fn start(){}')
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть leaf' }))
    await screen.findByText('fn leaf(){}')
    expect(mocked.codeSource).toHaveBeenLastCalledWith(
      expect.objectContaining({ project: undefined, symbol: 'leaf-id' }),
      expect.anything(),
    )
  })
  it('shows incomplete state and escapes captured source HTML', async () => {
    mocked.codeMap.mockResolvedValueOnce({ nodes: [start], edges: [], stale_documents: ['old'] })
    mocked.codeSource.mockResolvedValueOnce({
      ...source(start),
      code: '<script>window.injected=true</script>',
      truncated: true,
      next_cursor: 'next',
    })
    const { container } = render(CodeExplorerView)
    await screen.findByText(/Карта неполная/)
    await fireEvent.click(screen.getByRole('button', { name: 'Открыть start' }))
    await screen.findByText('<script>window.injected=true</script>')
    expect(container.querySelector('article script')).toBeNull()
    await fireEvent.click(screen.getByRole('button', { name: 'Следующая часть исходника' }))
    expect(mocked.codeSource).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: 'next', project: 'demo', symbol: 'start-id' }),
      expect.anything(),
    )
  })
})
