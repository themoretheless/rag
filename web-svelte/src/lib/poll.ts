import { onMount } from 'svelte'
import { createRequestGate, type RequestTicket } from './async'

/**
 * Call `fn` every `ms` while the tab is visible. Ticks that fall into a hidden tab
 * are skipped; if any were skipped, `fn` runs once as soon as the tab is shown again
 * so the screen does not stay stale until the next interval. Returns the stop function.
 *
 * The first call is the caller's job (screens differ in what their initial load does).
 */
export function startPoll(fn: () => void, ms: number): () => void {
  let missed = false
  const hidden = () => document.visibilityState === 'hidden'
  const tick = () => {
    if (hidden()) missed = true
    else fn()
  }
  const onVisibility = () => {
    if (hidden() || !missed) return
    missed = false
    fn()
  }
  const timer = setInterval(tick, ms)
  document.addEventListener('visibilitychange', onVisibility)
  return () => {
    clearInterval(timer)
    document.removeEventListener('visibilitychange', onVisibility)
  }
}

/** Component-scoped `startPoll`: starts on mount, stops on destroy. */
export function usePoll(fn: () => void, ms: number): void {
  onMount(() => startPoll(fn, ms))
}

export interface PollTask {
  /** Explicit load (mount, button): supersedes whatever is in flight; rejects if `run` does. */
  refresh(): Promise<void>
  /** Poll tick: skipped while the previous tick is still running; never rejects. */
  poll(): Promise<void>
}

/**
 * Wrap a loader so ticks cannot overlap and a slow stale response cannot overwrite
 * newer state: `run` must apply its results only while `ticket.current` is true.
 */
export function createPollTask(run: (ticket: RequestTicket) => Promise<void>): PollTask {
  const gate = createRequestGate()
  let polling = false
  const refresh = () => run(gate.next())
  return {
    refresh,
    async poll() {
      if (polling) return
      polling = true
      try {
        await refresh()
      } catch {
        // `run` reports its own errors; a failed tick must not become an unhandled rejection.
      } finally {
        polling = false
      }
    },
  }
}
