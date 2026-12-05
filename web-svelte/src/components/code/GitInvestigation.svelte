<script lang="ts">
  import { onDestroy } from 'svelte'
  import { api } from '@/api/client'
  import type { CodeGitScope, CodeGitReport, CodeGitChange, CodeEvidence, CodeWitness } from '@/api/types'
  import { errorMessage } from '@/lib/async'
  let { project = '' }: { project?: string } = $props()
  let repository = $state('')
  let scope = $state<CodeGitScope>('working_tree')
  let before = $state('')
  let after = $state('')
  let result = $state<CodeGitReport | null>(null)
  let busy = $state(false)
  let message = $state('')
  let request: AbortController | null = null
  let epoch = 0
  onDestroy(() => request?.abort())
  function invalidate() {
    ++epoch
    request?.abort()
    busy = false
    result = null
    message = ''
  }
  function location(value?: CodeEvidence) {
    const evidence = value?.reference ?? value
    return evidence?.path ? `${evidence.path}:${evidence.line ?? '?'}` : 'Позиция не указана'
  }
  function witnessName(path: CodeWitness, id: string) {
    const symbol = path.symbols.find((symbol) => symbol.id === id)
    return symbol?.qualified_name || symbol?.name || id
  }
  function label(change: CodeGitChange) {
    return change.after[0]?.qualified_name || change.before[0]?.qualified_name || change.change_key
  }
  const classifications: Record<string, string> = {
    added: 'Определение добавлено',
    removed: 'Определение удалено',
    signature_changed: 'Изменён текст сигнатуры',
    body_only: 'Изменено тело при том же тексте сигнатуры',
    same_signature: 'Текст сигнатуры не изменён',
    same_declaration_header: 'Заголовок объявления не изменился',
    signature_unverified: 'Сигнатура неполна или не проверена',
    ambiguous: 'Неоднозначное сопоставление',
    unavailable: 'Сопоставление недоступно',
  }
  const kinds: Record<string, string> = {
    added: 'Добавлено',
    removed: 'Удалено',
    modified: 'Изменено',
    configuration_changed: 'Конфигурация изменена',
    binding_changed: 'Привязки изменены',
    ambiguous_changed: 'Неоднозначное изменение',
    unavailable: 'Сопоставление недоступно',
    unavailable_before: 'Недоступно для сопоставления до изменения',
    unavailable_after: 'Недоступно для сопоставления после изменения',
  }
  async function investigate() {
    request?.abort()
    request = new AbortController()
    const active = request
    const ticket = ++epoch
    busy = true
    message = ''
    result = null
    try {
      const value = await api.codeChanges(
        {
          repository: repository.trim(),
          scope,
          before: scope === 'commits' ? before.trim() : undefined,
          after: scope === 'commits' ? after.trim() : undefined,
          project: project.trim() || undefined,
          include_tests: true,
          limit: 100,
          depth: 5,
        },
        { signal: active.signal },
      )
      if (ticket === epoch) result = value
    } catch (cause) {
      if (ticket === epoch && !active.signal.aborted) message = errorMessage(cause)
    } finally {
      if (ticket === epoch) busy = false
    }
  }
</script>

<section class="git-investigation" aria-label="Исследование Git diff">
  <h2>Изменения Git → влияние → тесты</h2>
  <p>
    Отдельный анализ разрешённого репозитория: Git-объекты и рабочие файлы, а не сохранённый индекс.
    Исходники, индекс Git и ветки не изменяются.
  </p>
  <form
    onsubmit={(event) => {
      event.preventDefault()
      void investigate()
    }}
  >
    <label
      >Корень Git-репозитория<input
        aria-label="Git-репозиторий"
        bind:value={repository}
        oninput={invalidate}
        placeholder="Абсолютный разрешённый путь"
      /></label
    >
    <label
      >Сравнение<select aria-label="Область Git diff" bind:value={scope} onchange={invalidate}
        ><option value="working_tree">Index → рабочие файлы</option><option value="staged"
          >HEAD → index</option
        ><option value="all">HEAD → рабочие файлы</option><option value="commits">Два коммита</option></select
      ></label
    >
    {#if scope === 'commits'}<label
        >До<input aria-label="Коммит до" bind:value={before} oninput={invalidate} /></label
      ><label>После<input aria-label="Коммит после" bind:value={after} oninput={invalidate} /></label>{/if}
    <button
      disabled={busy || !repository.trim() || (scope === 'commits' && (!before.trim() || !after.trim()))}
      >{busy ? 'Анализ Git…' : 'Исследовать изменения'}</button
    >
  </form>
  {#if message}<p class="error" role="alert">{message}</p>{/if}
  {#if result}
    <p>
      Репозиторий: {result.repository} · {result.scope} · {result.project ?? 'Git-снимок'} · {result.changed_symbol_groups_total}
      групп изменений.
    </p>
    {#if result.before?.git?.commit || result.after?.git?.commit}<p class="identity">
        Снимки: {result.before?.git?.commit ?? 'index/рабочие файлы'} → {result.after?.git?.commit ??
          'index/рабочие файлы'}
      </p>{/if}
    <p class="notice">
      Статическое влияние и совместимость API не доказаны для всей программы. Неперечисленные тесты пропускать
      нельзя. Команды ниже не выполнялись и требуют исходников соответствующего снимка.
    </p>
    {#if result.changes_truncated || result.files_truncated}<p class="notice">
        Список изменений ограничен бюджетом.
      </p>{/if}
    {#each result.changes as change (change.change_key)}
      <article>
        <h3>{label(change)}</h3>
        <p>
          {kinds[change.kind] ?? 'Изменение определения'} · {classifications[
            change.api_change?.status ?? ''
          ] ?? 'Классификация API недоступна'}
        </p>
        <div class="signatures">
          {#each ['before', 'after'] as side}<section>
              <h4>{side === 'before' ? 'До' : 'После'}</h4>
              {#each side === 'before' ? change.before : change.after as symbol}<p>
                  {symbol.path}:{symbol.start_line}–{symbol.end_line}
                </p>
                {#if symbol.signature}<pre><code>{symbol.signature}</code></pre>{/if}{/each}
            </section>{/each}
        </div>
        {#if change.candidates_truncated}<p class="notice">Кандидаты сопоставления усечены.</p>{/if}
      </article>
    {/each}
    {#if !result.changes.length}<p>
        В проверенных поддерживаемых исходниках изменений символов не найдено.
      </p>{/if}
    <details>
      <summary>Идентичность и непроверенная область снимков</summary
      >{#each [{ name: 'До', capture: result.before, graph: result.before_graph }, { name: 'После', capture: result.after, graph: result.after_graph }] as side}<p
        >
          {side.name}: <code>{side.capture?.capture_id ?? 'ID не предоставлен'}</code>
        </p>
        <p>
          Недоступные входы: {side.capture?.unavailable_inputs_total ?? 'неизвестно'}; неподдерживаемые пути: {side
            .capture?.unsupported_paths_total ?? 'неизвестно'}; ошибки разбора: {side.graph
            ?.parse_error_documents_total ?? 'неизвестно'}; диагностики связывания: {side.graph
            ?.binding_diagnostics_total ?? 'неизвестно'}.
        </p>
        {#if side.graph?.source_mapping_complete_within_supported_inputs === false}<p class="notice">
            Сопоставление исходников неполно даже в поддерживаемой области.
          </p>{/if}{/each}
    </details>
    <div class="sides">
      {#each [{ name: 'До', data: result.before_impact }, { name: 'После', data: result.after_impact }] as side}
        <section aria-label={`Влияние и тесты: ${side.name}`}>
          <h3>{side.name}: влияние</h3>
          {#each side.data.items as item}<details>
              <summary>{item.symbol.qualified_name} · глубина {item.depth}</summary>
              <p>{item.symbol.path}:{item.symbol.start_line}</p>
              <p>{item.path.symbols.map((symbol) => symbol.qualified_name || symbol.name).join(' → ')}</p>
              {#each item.path.steps as step}<p>
                  {witnessName(item.path, step.source_symbol_id)} → {witnessName(
                    item.path,
                    step.target_symbol_id,
                  )}<small>{location(step.evidence)}</small>
                </p>{/each}{#if item.path.complete_to_seed === false}<p class="notice">
                  Путь до изменения неполный.
                </p>{/if}
            </details>{/each}
          {#if side.data.truncated || side.data.work_exhausted || side.data.depth_limited || side.data.seeds_truncated}<p
              class="notice"
            >
              Обход влияния ограничен.
            </p>{/if}
          {#if side.data.affected_tests}{@const tests = side.data.affected_tests}
            <h4>Связанные тесты</h4>
            {#each tests.items as item}<details open>
                <summary>{item.symbol.qualified_name}</summary>
                <p>{item.symbol.path}:{item.symbol.start_line}</p>
                {#if item.path}<p>
                    {item.path.symbols.map((symbol) => symbol.qualified_name || symbol.name).join(' → ')}
                  </p>{/if}{#each item.commands as command}<pre><code>{JSON.stringify(command.argv)}</code
                    ></pre>{/each}
              </details>{/each}{#if !tests.items.length}<p>
                Тесты не найдены в проверенной части графа; это не доказывает их отсутствие.
              </p>{/if}
            <h4>Более широкий запуск</h4>
            {#each tests.fallback_commands ?? [] as command}<pre><code>{JSON.stringify(command.argv)}</code
                ></pre>{/each}
            <p class="notice">
              {tests.coverage_complete ? 'Указанное покрытие проверено.' : 'Полное покрытие не подтверждено.'}
              {tests.safe_to_skip_unlisted_tests
                ? 'Проверьте условия рекомендации.'
                : 'Не пропускайте неперечисленные тесты.'}{tests.truncated ||
              tests.work_exhausted ||
              tests.depth_limited
                ? ' Рекомендации ограничены бюджетом.'
                : ''}
            </p>
          {/if}
        </section>
      {/each}
    </div>
    {#if result.limitations?.length}<details>
        <summary>Непроверенная область</summary>
        <ul>
          {#each result.limitations as limitation}<li>{limitation}</li>{/each}
        </ul>
      </details>{/if}
  {/if}
</section>

<style>
  .git-investigation {
    margin-top: 32px;
    padding-top: 24px;
    border-top: 1px solid var(--border);
  }
  form {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 12px;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 13px;
  }
  input,
  select {
    padding: 9px;
    color: var(--text);
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  button {
    padding: 9px 12px;
    color: var(--text);
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 6px;
    cursor: pointer;
  }
  button:disabled {
    opacity: 0.6;
  }
  p,
  small {
    overflow-wrap: anywhere;
    color: var(--text-muted);
  }
  small {
    display: block;
  }
  article,
  details {
    margin: 14px 0;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
  }
  .sides,
  .signatures {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 16px;
  }
  .sides > section, .signatures > section { min-width: 0; }
  pre {
    max-width: 100%;
    max-height: 180px;
    overflow: auto;
    padding: 10px;
    background: var(--surface);
    font-size: 12px;
  }
  .notice {
    border-left: 3px solid var(--warning, #d9a441);
    padding: 10px;
    font-size: 13px;
  }
  .error {
    color: var(--danger);
  }
  .identity {
    overflow-wrap: anywhere;
    font-size: 12px;
  }
  @media (max-width: 850px) {
    .sides,
    .signatures {
      grid-template-columns: 1fr;
    }
  }
</style>
