// @vitest-environment jsdom
import { render, screen, fireEvent, within, waitFor } from '@testing-library/svelte'
import { beforeEach, expect, it, vi } from 'vitest'
import { api } from '@/api/client'
import type { CodeGitChange, CodeGitReport, CodeSymbol } from '@/api/types'
import GitInvestigation from './GitInvestigation.svelte'
vi.mock('@/api/client', () => ({ api: { codeChanges: vi.fn() } }))
const mocked = vi.mocked(api)
const symbol: CodeSymbol = {
  id: 'api',
  name: 'price',
  qualified_name: 'price',
  path: '/repo/src/lib.rs',
  start_line: 1,
  end_line: 1,
  kind: 'function',
}
const change: CodeGitChange = {
  change_key: 'price',
  kind: 'modified',
  before: [{ ...symbol, signature: 'pub fn price()->i32' }],
  after: [{ ...symbol, signature: 'pub fn price()->i64' }],
  api_change: {
    status: 'signature_changed',
    signature_changed: true,
    body_changed: true,
    public_api_verified: false,
    breaking_change_proven: false,
  },
}
function report(repository = '/allowed/repo'): CodeGitReport {
  const caller = { ...symbol, id: 'entry', name: 'entry', qualified_name: 'entry' }
  const side = {
    items: [
      {
        symbol: caller,
        depth: 1,
        path: {
          symbols: [caller, symbol],
          steps: [
            {
              source_symbol_id: 'entry',
              target_symbol_id: 'api',
              relation: 'call',
              evidence: { reference: { path: '/repo/src/lib.rs', line: 2, column: 1 } },
            },
          ],
          complete_to_seed: true,
        },
      },
    ],
    affected_tests: {
      items: [
        {
          symbol: { ...symbol, name: 'smoke', qualified_name: 'smoke' },
          commands: [{ argv: ['cargo', 'test', 'smoke'], executed: false }],
        },
      ],
      coverage_complete: false,
      safe_to_skip_unlisted_tests: false,
      fallback_commands: [{ argv: ['cargo', 'test', '--workspace'], executed: false }],
    },
  }
  return {
    status: 'captured',
    repository,
    scope: 'working_tree',
    changes: [change],
    changed_symbol_groups_total: 1,
    changes_truncated: false,
    files_truncated: false,
    before_impact: side,
    after_impact: side,
    runtime_impact_proven: false,
    persistent_index_used: false,
    program_impact_complete: false,
    limitations: ['unsupported generated code'],
  }
}
beforeEach(() => {
  vi.resetAllMocks()
  mocked.codeChanges.mockResolvedValue(report())
})
it('combines declared API changes, before/after test candidates and broader fallback without executing commands', async () => {
  render(GitInvestigation, { project: 'demo' })
  expect(screen.getByRole('button', { name: 'Исследовать изменения' })).toBeDisabled()
  await fireEvent.input(screen.getByRole('textbox', { name: 'Git-репозиторий' }), {
    target: { value: '/allowed/repo' },
  })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  await screen.findByText(/Изменён текст сигнатуры/)
  expect(screen.getByText('pub fn price()->i32')).toBeInTheDocument()
  expect(screen.getByText('pub fn price()->i64')).toBeInTheDocument()
  const after = screen.getByRole('region', { name: 'Влияние и тесты: После' })
  expect(within(after).getByText('smoke')).toBeInTheDocument()
  expect(within(after).getAllByText('entry → price').length).toBeGreaterThan(0)
  expect(within(after).getByText('/repo/src/lib.rs:2')).toBeInTheDocument()
  expect(within(after).getByText('["cargo","test","--workspace"]')).toBeInTheDocument()
  expect(within(after).getByText(/Не пропускайте неперечисленные тесты/)).toBeInTheDocument()
  expect(mocked.codeChanges).toHaveBeenCalledWith(
    expect.objectContaining({
      repository: '/allowed/repo',
      scope: 'working_tree',
      project: 'demo',
      include_tests: true,
    }),
    expect.anything(),
  )
})
it('names each unavailable Git change side instead of the generic fallback label', async () => {
  const unavailable = report()
  unavailable.changes = [
    { ...change, kind: 'unavailable_before' },
    { ...change, change_key: 'gone', kind: 'unavailable_after' },
  ]
  mocked.codeChanges.mockResolvedValueOnce(unavailable)
  render(GitInvestigation)
  await fireEvent.input(screen.getByRole('textbox', { name: 'Git-репозиторий' }), {
    target: { value: '/allowed/repo' },
  })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  expect(await screen.findByText(/Недоступно для сопоставления до изменения/)).toBeInTheDocument()
  expect(screen.getByText(/Недоступно для сопоставления после изменения/)).toBeInTheDocument()
  expect(screen.queryByText(/Изменение определения/)).not.toBeInTheDocument()
})
it('requires both commit selectors and never sends stale commit fields for a working-tree request', async () => {
  render(GitInvestigation)
  await fireEvent.input(screen.getByRole('textbox', { name: 'Git-репозиторий' }), {
    target: { value: '/allowed/repo' },
  })
  await fireEvent.change(screen.getByRole('combobox', { name: 'Область Git diff' }), {
    target: { value: 'commits' },
  })
  expect(screen.getByRole('button', { name: 'Исследовать изменения' })).toBeDisabled()
  await fireEvent.input(screen.getByRole('textbox', { name: 'Коммит до' }), { target: { value: 'HEAD~1' } })
  await fireEvent.input(screen.getByRole('textbox', { name: 'Коммит после' }), { target: { value: 'HEAD' } })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  await waitFor(() =>
    expect(mocked.codeChanges).toHaveBeenCalledWith(
      expect.objectContaining({ scope: 'commits', before: 'HEAD~1', after: 'HEAD' }),
      expect.anything(),
    ),
  )
  await fireEvent.change(screen.getByRole('combobox', { name: 'Область Git diff' }), {
    target: { value: 'working_tree' },
  })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  expect(mocked.codeChanges).toHaveBeenLastCalledWith(
    expect.objectContaining({ scope: 'working_tree', before: undefined, after: undefined }),
    expect.anything(),
  )
})
it('keeps a delayed old repository report out after the repository selection changes', async () => {
  let resolveOld!: (value: CodeGitReport) => void
  mocked.codeChanges
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveOld = resolve
        }),
    )
    .mockResolvedValueOnce(report('/new/repo'))
  render(GitInvestigation)
  const input = screen.getByRole('textbox', { name: 'Git-репозиторий' })
  await fireEvent.input(input, { target: { value: '/old/repo' } })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  await fireEvent.input(input, { target: { value: '/new/repo' } })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  await screen.findByText(/Репозиторий: \/new\/repo/)
  resolveOld(report('/old/repo'))
  await waitFor(() => expect(screen.queryByText(/Репозиторий: \/old\/repo/)).not.toBeInTheDocument())
})
it('renders a rejected allowlist request as an error', async () => {
  mocked.codeChanges.mockRejectedValueOnce(new Error('outside ingest roots'))
  render(GitInvestigation)
  await fireEvent.input(screen.getByRole('textbox', { name: 'Git-репозиторий' }), {
    target: { value: '/denied/repo' },
  })
  await fireEvent.click(screen.getByRole('button', { name: 'Исследовать изменения' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('outside ingest roots')
})
