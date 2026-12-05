import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { codeApi } from './code'
beforeEach(() => {
  vi.stubGlobal('sessionStorage', { getItem: () => null })
  vi.stubGlobal(
    'fetch',
    vi.fn().mockResolvedValue(new Response('{}', { headers: { 'Content-Type': 'application/json' } })),
  )
})
afterEach(() => vi.unstubAllGlobals())
it('encodes exact source names and bounded read options without dropping false flags', async () => {
  await codeApi.codeMap({
    project: 'a & b',
    view: 'execution',
    symbol: 'User::save',
    include_ambiguous: false,
    limit: 80,
  })
  const call = vi.mocked(fetch).mock.calls[0]
  if (!call) throw new Error('fetch was not called')
  const input = call[0]
  const url = input instanceof Request ? input.url : input.toString()
  expect(url).toContain(
    '/v1/code/map?project=a+%26+b&view=execution&symbol=User%3A%3Asave&include_ambiguous=false&limit=80',
  )
})

it('encodes Git repository and commit selectors as reader query parameters', async () => {
  await codeApi.codeChanges({
    repository: '/repo with space',
    scope: 'commits',
    before: 'HEAD~1',
    after: 'HEAD',
    include_tests: true,
  })
  const call = vi.mocked(fetch).mock.calls[0]
  if (!call) throw new Error('fetch was not called')
  const input = call[0]
  const url = input instanceof Request ? input.url : input.toString()
  expect(url).toContain(
    '/v1/code/changes?repository=%2Frepo+with+space&scope=commits&before=HEAD%7E1&after=HEAD&include_tests=true',
  )
})
