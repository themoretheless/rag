import { http, type RequestOptions } from '../http'
import type { CodeMap, CodeSource, CodeImpact, CodePaths, CodeGitScope, CodeGitReport } from '../types'

export interface CodeSelection {
  project?: string | undefined
  symbol?: string | undefined
  path?: string
  limit?: number
}
function query(values: object): string {
  const params = new URLSearchParams()
  for (const [key, value] of Object.entries(values)) {
    if (value !== undefined && value !== '') params.set(key, String(value))
  }
  return params.toString()
}
export const codeApi = {
  codeChanges: (
    values: {
      repository: string
      scope: CodeGitScope
      before?: string | undefined
      after?: string | undefined
      project?: string | undefined
      include_tests?: boolean
      limit?: number
      depth?: number
    },
    options?: RequestOptions,
  ) => http.get<CodeGitReport>(`/v1/code/changes?${query(values)}`, options),
  codeMap: (
    values: CodeSelection & {
      view?: 'outline' | 'execution' | 'subsystems'
      path_prefix?: string | undefined
      max_depth?: number
      include_ambiguous?: boolean
    },
    options?: RequestOptions,
  ) => http.get<CodeMap>(`/v1/code/map?${query(values)}`, options),
  codeSource: (
    values: CodeSelection & { max_chars?: number; start?: number; end?: number; cursor?: string | undefined },
    options?: RequestOptions,
  ) => http.get<CodeSource>(`/v1/code/source?${query(values)}`, options),
  codeImpact: (
    values: CodeSelection & { depth?: number; impact_relations?: 'calls' | 'references' | 'all' },
    options?: RequestOptions,
  ) => http.get<CodeImpact>(`/v1/code/impact?${query(values)}`, options),
  codePath: (
    values: {
      project?: string | undefined
      from: string
      to: string
      max_depth?: number
      max_paths?: number
      relations?: 'calls' | 'references' | 'all'
    },
    options?: RequestOptions,
  ) => http.get<CodePaths>(`/v1/code/path?${query(values)}`, options),
}
