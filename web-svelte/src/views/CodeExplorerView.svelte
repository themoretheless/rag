<script lang="ts">
  import { onDestroy, onMount } from 'svelte'
  import GitInvestigation from '@/components/code/GitInvestigation.svelte'
  import { api } from '@/api/client'
  import type { CodeSymbol, CodeMap, CodeSource, CodeImpact, CodePaths, CodeEvidence } from '@/api/types'
  import { directedEdge } from '@/lib/codeGraphGeometry'
  import { errorMessage } from '@/lib/async'

  let project = $state('')
  let loadedProject = $state('')
  let focusSymbol = $state('')
  let pathPrefix = $state('')
  let mode = $state<'execution' | 'subsystems'>('subsystems')
  let map = $state<CodeMap | null>(null)
  let selected = $state<CodeSymbol | null>(null)
  let source = $state<CodeSource | null>(null)
  let impact = $state<CodeImpact | null>(null)
  let paths = $state<CodePaths | null>(null)
  let target = $state('')
  let message = $state('')
  let busy = $state(false)
  let reading = $state(false)
  let investigating = $state(false)
  let finding = $state(false)
  let epoch = 0
  let selectionEpoch = 0
  let pathEpoch = 0
  const controllers = new Set<AbortController>()
  function controller() {
    const value = new AbortController()
    controllers.add(value)
    return value
  }
  function cancel() {
    for (const value of controllers) value.abort()
    controllers.clear()
  }
  onDestroy(cancel)
  onMount(() => {
    void reload()
  })
  const nodes = $derived(map?.nodes ?? [])
  const edges = $derived(map?.edges ?? [])
  const selectedEdges = $derived(
    edges.filter((edge) => edge.source === selected?.id || edge.target === selected?.id),
  )
  const columns = 3
  const layout = $derived.by(() => {
    const positions = new Map<string, { x: number; y: number }>()
    const known = new Set(nodes.map((node) => node.id))
    const groups: { label: string; y: number; height: number }[] = []
    let row = 0
    const partitions =
      map?.components?.map((component) => component.symbol_ids.filter((id) => known.has(id))) ?? []
    const assigned = new Set(partitions.flat())
    const remainder = nodes.filter((node) => !assigned.has(node.id)).map((node) => node.id)
    if (remainder.length) partitions.push(remainder)
    for (const [groupIndex, ids] of partitions.entries()) {
      if (!ids.length) continue
      const top = row * 82
      const groupRows = Math.ceil(ids.length / columns)
      groups.push({
        label:
          map?.view === 'subsystems'
            ? `Компонента ${groupIndex + 1} · ${ids.length} символов`
            : 'Статические связи',
        y: top,
        height: groupRows * 82 + 44,
      })
      for (const [index, id] of ids.entries())
        positions.set(id, {
          x: 130 + (index % columns) * 260,
          y: top + 70 + Math.floor(index / columns) * 82,
        })
      row += groupRows + 1
    }
    return { positions, groups, height: Math.max(180, row * 82) }
  })
  function position(id: string) {
    return layout.positions.get(id) ?? { x: 0, y: 0 }
  }
  function evidenceLocation(value?: CodeEvidence) {
    const evidence = value?.reference ?? value
    return evidence?.path ? `${evidence.path}:${evidence.line ?? '?'}` : 'Позиция не указана'
  }
  function scope() {
    return (selected?.project ?? loadedProject) || undefined
  }
  function incomplete(value: CodeMap | CodeSource | CodeImpact | CodePaths | null) {
    return (
      !!value &&
      (!!value.truncated ||
        !!value.work_exhausted ||
        !!value.nodes_truncated ||
        !!value.edges_truncated ||
        !!value.depth_limit_reached ||
        !!value.stale_documents?.length ||
        !!value.unindexed_documents?.length ||
        !!value.parse_errors?.length)
    )
  }
  async function reload() {
    cancel()
    const ticket = ++epoch
    ++selectionEpoch
    ++pathEpoch
    selected = null
    source = null
    impact = null
    paths = null
    map = null
    reading = false
    investigating = false
    finding = false
    busy = true
    message = ''
    const requestedProject = project.trim()
    const request = controller()
    try {
      const value = await api.codeMap(
        {
          project: requestedProject || undefined,
          view: mode,
          limit: 80,
          symbol: focusSymbol.trim() || undefined,
          path_prefix: pathPrefix.trim() || undefined,
        },
        { signal: request.signal },
      )
      if (ticket === epoch) {
        map = value
        loadedProject = requestedProject
      }
    } catch (cause) {
      if (ticket === epoch && !request.signal.aborted) message = errorMessage(cause)
    } finally {
      controllers.delete(request)
      if (ticket === epoch) busy = false
    }
  }
  async function choose(symbol: CodeSymbol, cursor?: string) {
    const ticket = ++selectionEpoch
    const mapTicket = epoch
    ++pathEpoch
    const symbolProject =
      symbol.project !== undefined ? (symbol.project ?? '') : (selected?.project ?? loadedProject)
    selected = { ...symbol, project: symbolProject }
    impact = null
    paths = null
    reading = true
    investigating = false
    finding = false
    message = ''
    if (!cursor) source = null
    const request = controller()
    try {
      const value = await api.codeSource(
        { project: symbolProject || undefined, symbol: symbol.id, max_chars: 12000, cursor },
        { signal: request.signal },
      )
      if (ticket === selectionEpoch && mapTicket === epoch) source = value
    } catch (cause) {
      if (ticket === selectionEpoch && mapTicket === epoch && !request.signal.aborted)
        message = errorMessage(cause)
    } finally {
      controllers.delete(request)
      if (ticket === selectionEpoch && mapTicket === epoch) reading = false
    }
  }
  async function investigate() {
    if (!selected) return
    const ticket = selectionEpoch
    const mapTicket = epoch
    const request = controller()
    investigating = true
    message = ''
    try {
      const value = await api.codeImpact(
        { project: scope(), symbol: selected.id, depth: 5, limit: 100, impact_relations: 'references' },
        { signal: request.signal },
      )
      if (ticket === selectionEpoch && mapTicket === epoch) impact = value
    } catch (cause) {
      if (ticket === selectionEpoch && mapTicket === epoch && !request.signal.aborted)
        message = errorMessage(cause)
    } finally {
      controllers.delete(request)
      if (ticket === selectionEpoch && mapTicket === epoch) investigating = false
    }
  }
  async function findPath(to = target) {
    if (!selected || !to.trim()) return
    const pathTicket = ++pathEpoch
    const ticket = selectionEpoch
    const mapTicket = epoch
    const request = controller()
    finding = true
    message = ''
    try {
      const value = await api.codePath(
        {
          project: scope(),
          from: selected.id,
          to: to.trim(),
          max_depth: 8,
          max_paths: 3,
          relations: 'references',
        },
        { signal: request.signal },
      )
      if (pathTicket === pathEpoch && ticket === selectionEpoch && mapTicket === epoch) paths = value
    } catch (cause) {
      if (
        pathTicket === pathEpoch &&
        ticket === selectionEpoch &&
        mapTicket === epoch &&
        !request.signal.aborted
      )
        message = errorMessage(cause)
    } finally {
      controllers.delete(request)
      if (pathTicket === pathEpoch && ticket === selectionEpoch && mapTicket === epoch) finding = false
    }
  }
</script>

<section class="explorer">
  <header>
    <div>
      <h1>Обозреватель кода</h1>
      <p>Исходники и статические связи из сохранённого индекса.</p>
    </div>
    <form
      onsubmit={(event) => {
        event.preventDefault()
        void reload()
      }}
    >
      <label>Проект<input aria-label="Проект кода" bind:value={project} placeholder="Все проекты" /></label>
      <label
        >Символ<input
          aria-label="Фокус карты"
          bind:value={focusSymbol}
          placeholder="Имя или точный ID"
        /></label
      >
      <label
        >Каталог<input
          aria-label="Каталог кода"
          bind:value={pathPrefix}
          placeholder="Префикс сохранённого пути"
        /></label
      >
      <label
        >Представление<select aria-label="Представление кода" bind:value={mode}
          ><option value="subsystems">Компоненты связей</option><option value="execution">Вызовы</option
          ></select
        ></label
      >
      <button disabled={busy}>{busy ? 'Загрузка…' : 'Загрузить карту'}</button>
    </form>
  </header>
  {#if message}<p class="error" role="alert">{message}</p>{/if}
  <p class="scope">
    {loadedProject || 'Все проекты'} · ревизия {map?.index_rev ?? '—'} · {nodes.length} символов · {edges.length}
    связей. Компоненты обозначают связность, а не подтверждённую архитектуру или исполнение.
  </p>
  {#if incomplete(map)}<p class="notice" role="status">
      Карта неполная: проверьте лимиты, устаревшие или неиндексированные исходники.
    </p>{/if}
  {#if (map?.seed_candidates?.length ?? 0) > 1}<section aria-label="Выбор символа карты">
      <p>Есть одноимённые символы. Выберите точное определение:</p>
      {#each map?.seed_candidates ?? [] as candidate}<button
          onclick={() => {
            focusSymbol = candidate.id
            project = candidate.project ?? loadedProject
            void reload()
          }}>{candidate.qualified_name} · {candidate.path}:{candidate.start_line}</button
        >{/each}
    </section>{/if}
  <div class="workspace">
    <aside aria-label="Символы кода">
      {#each nodes as node (node.id)}<button
          class:active={selected?.id === node.id}
          onclick={() => choose(node)}
          ><strong>{node.qualified_name || node.name}</strong><small>{node.path}:{node.start_line}</small
          ></button
        >{/each}
      {#if !busy && !nodes.length}<p>
          Нет свежих символов для заданных фильтров. Уточните проект или символ либо обновите индекс кода.
        </p>{/if}
      {#if map?.components?.length}<p>{map.components.length} компонент связности</p>{/if}
    </aside>
    <main>
      {#if nodes.length}
        <div class="diagram">
          <svg viewBox={`0 0 800 ${layout.height}`} aria-label="Граф статических связей">
            <defs
              ><marker
                id="code-arrow"
                viewBox="0 0 10 10"
                refX="8"
                refY="5"
                markerWidth="6"
                markerHeight="6"
                orient="auto-start-reverse"><path d="M 0 0 L 10 5 L 0 10 z" /></marker
              ></defs
            >
            {#each layout.groups as group}<rect
                class="component-boundary"
                x="5"
                y={group.y + 5}
                width="790"
                height={group.height}
                rx="8"
              /><text class="component-label" x="20" y={group.y + 28}>{group.label}</text>{/each}
            {#each edges as edge}{@const geometry = directedEdge(
                position(edge.source),
                position(edge.target),
              )}<path
                class="code-edge"
                d={geometry.path}
                class:ambiguous={edge.ambiguous}
                marker-end="url(#code-arrow)"
              />{/each}
            {#each nodes as node (node.id)}{@const p = position(node.id)}<g
                role="button"
                tabindex="0"
                aria-label={`Открыть ${node.name}`}
                onclick={() => choose(node)}
                onkeydown={(event) => {
                  if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault()
                    void choose(node)
                  }
                }}
                transform={`translate(${p.x},${p.y})`}
                class:chosen={selected?.id === node.id}
                ><rect x="-103" y="-21" width="206" height="42" rx="8" /><text text-anchor="middle" y="5"
                  >{node.name.slice(0, 27)}</text
                ><title>{node.path}:{node.start_line}</title></g
              >{/each}
          </svg>
        </div>
      {/if}
      {#if selected}
        <article id="code-source">
          <h2>{selected.qualified_name || selected.name}</h2>
          <p>{selected.path}:{selected.start_line} · {selected.kind}</p>
          {#if source?.index_rev != null && map?.index_rev != null && source.index_rev !== map.index_rev}<p
              class="notice"
            >
              Индекс изменился после загрузки карты. Обновите карту для согласованного представления.
            </p>{/if}
          {#if reading}<p role="status">Чтение исходника…</p>{/if}
          {#if source?.ambiguous}<p class="notice">Нужно выбрать точный символ.</p>
            {#each source.candidates ?? [] as candidate}<button onclick={() => choose(candidate)}
                >{candidate.path}:{candidate.start_line} {candidate.name}</button
              >{/each}{/if}
          {#if source?.code}<pre><code>{source.code}</code
              ></pre>{:else if source?.items}{#each source.items as item}{#each item.segments as segment}<p
                  class="range"
                >
                  Строки {segment.start_line}–{segment.end_line}
                </p>
                <pre><code>{segment.code}</code></pre>{/each}{/each}{:else if source && !source.found}<p>
              Исходник недоступен в свежем индексе.
            </p>{/if}
          {#if incomplete(source)}<p class="notice">
              Показана часть сохранённого исходника; доступность ограничена состоянием индекса или бюджетом.
            </p>{/if}
          {#if source?.next_cursor}<button
              disabled={reading}
              onclick={() => selected && choose(selected, source?.next_cursor ?? undefined)}
              >Следующая часть исходника</button
            >{/if}
          <h3>Связи с доказательствами</h3>
          {#each selectedEdges as edge}{@const other = nodes.find(
              (node) => node.id === (edge.source === selected?.id ? edge.target : edge.source),
            )}
            <p>
              {edge.source === selected.id ? '→' : '←'}
              {#if other}<button onclick={() => choose(other)}>{other.name}</button>{/if}
              <small
                >{edge.reference.path}:{edge.reference.line} · {edge.resolution_basis ??
                  edge.provenance ??
                  'статическая связь'}{edge.ambiguous ? ' · неоднозначно' : ''}</small
              >
            </p>{/each}
          <button disabled={investigating} onclick={investigate}
            >{investigating ? 'Поиск зависимостей…' : 'Что зависит от символа'}</button
          >
          {#if impact}<section aria-label="Влияние символа">
              <h3>Зависимые символы</h3>
              {#each impact.items as item}<button onclick={() => choose(item.symbol)}
                  >{item.symbol.qualified_name || item.symbol.name} · {item.symbol.path}:{item.symbol
                    .start_line} · глубина {item.depth}</button
                ><small>{item.via_kind ?? 'связь'} · {evidenceLocation(item.via)}</small
                >{/each}{#if !impact.items.length}<p>
                  В пределах проверенного индекса зависимости не найдены.
                </p>{/if}
              <p class="notice">
                Статические кандидаты; полнота влияния на программу не доказана.{incomplete(impact)
                  ? ' Результат ограничен.'
                  : ''}
              </p>
            </section>{/if}
          <form
            class="path-form"
            onsubmit={(event) => {
              event.preventDefault()
              void findPath()
            }}
          >
            <label
              >Путь от {selected.name} до<input
                aria-label="Целевой символ"
                bind:value={target}
                oninput={() => {
                  ++pathEpoch
                  paths = null
                  finding = false
                }}
                placeholder="Имя или точный ID символа"
              /></label
            ><button disabled={finding || !target.trim()}>{finding ? 'Поиск пути…' : 'Найти путь'}</button>
          </form>
          {#if paths}<section aria-label="Пути между символами">
              <h3>Пути</h3>
              {#each paths.paths as path}<div class="path">
                  {#each path.symbols as symbol, index}{#if index}
                      →
                    {/if}<button onclick={() => choose(symbol)}>{symbol.name}</button>{/each}
                </div>
                <ul>
                  {#each path.steps as step}<li>
                      {step.source.name} → {step.target.name} · {step.relation}{step.reversed
                        ? ' · обратный обход'
                        : ''}{step.ambiguous_target ? ' · неоднозначный кандидат' : ''}<small
                        >{evidenceLocation(step.evidence)}</small
                      >
                    </li>{/each}
                </ul>{/each}{#if !paths.paths.length}<p>
                  Путь не найден ({paths.status}); отсутствие связи не доказано.
                </p>{/if}{#if paths.to.total > 1}<p>Выберите цель:</p>
                {#each paths.to.candidates as candidate}<button onclick={() => findPath(candidate.id)}
                    >{candidate.qualified_name} · {candidate.path}:{candidate.start_line}</button
                  >{/each}{/if}{#if incomplete(paths)}<p class="notice">
                  Поиск ограничен состоянием индекса или бюджетом.
                </p>{/if}
              <p>Это путь по статическим связям, не трасса исполнения.</p>
            </section>{/if}
        </article>
      {:else}<p class="select-hint">
          Выберите символ на карте или в списке, чтобы открыть исходник, зависимости и пути.
        </p>{/if}
    </main>
  </div>
  <GitInvestigation {project} />
</section>

<style>
  .explorer {
    padding: 24px;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 20px;
  }
  h1 {
    margin: 0 0 8px;
  }
  h2 {
    overflow-wrap: anywhere;
  }
  p {
    color: var(--text-muted);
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
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--text);
    background: var(--surface);
  }
  button {
    cursor: pointer;
    padding: 8px 12px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface);
    color: var(--text);
  }
  button:disabled {
    cursor: wait;
    opacity: 0.6;
  }
  .workspace {
    display: grid;
    grid-template-columns: minmax(180px, 260px) minmax(0, 1fr);
    gap: 20px;
  }
  aside {
    max-height: 80vh;
    overflow: auto;
  }
  aside button {
    display: block;
    width: 100%;
    text-align: left;
    margin: 5px 0;
  }
  small {
    display: block;
    color: var(--text-muted);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .active {
    border-color: var(--accent);
  }
  .scope {
    font-size: 12px;
  }
  .notice {
    padding: 10px;
    border-left: 3px solid var(--warning, #d9a441);
    background: var(--surface);
    font-size: 13px;
  }
  .error {
    color: var(--danger, #e56b6f);
  }
  .diagram {
    max-height: 420px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: 10px;
  }
  svg {
    display: block;
    width: 100%;
    min-width: 650px;
  }
  svg .code-edge {
    fill: none;
    stroke: var(--text-muted);
    stroke-opacity: 0.4;
  }
  marker path {
    fill: var(--text-muted);
  }
  .ambiguous {
    stroke-dasharray: 5 4;
  }
  svg .component-boundary {
    fill: none;
    stroke: var(--border);
    stroke-dasharray: 4 3;
  }
  svg .component-label {
    fill: var(--text-muted);
    font-size: 11px;
  }
  svg rect {
    fill: var(--surface);
    stroke: var(--border);
  }
  svg text {
    fill: var(--text);
    font-size: 13px;
  }
  svg g {
    cursor: pointer;
  }
  svg g:focus rect,
  .chosen rect {
    stroke: var(--accent);
    stroke-width: 2px;
  }
  article {
    margin-top: 24px;
  }
  pre {
    padding: 16px;
    overflow: auto;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 8px;
    font-size: 12px;
    line-height: 1.6;
  }
  .path-form {
    margin-top: 24px;
  }
  .path {
    padding: 12px 0;
  }
  .select-hint {
    padding: 24px;
  }
  .range {
    font-size: 12px;
  }
  @media (max-width: 800px) {
    .workspace {
      grid-template-columns: 1fr;
    }
    aside {
      max-height: 200px;
    }
  }
</style>
