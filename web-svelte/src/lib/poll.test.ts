// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { RequestTicket } from './async'
import { createPollTask, startPoll } from './poll'

let visibility: DocumentVisibilityState = 'visible'

function setVisibility(next: DocumentVisibilityState) {
  visibility = next
  document.dispatchEvent(new Event('visibilitychange'))
}

beforeEach(() => {
  vi.useFakeTimers()
  visibility = 'visible'
  vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => visibility)
})

afterEach(() => {
  vi.restoreAllMocks()
  vi.useRealTimers()
})

describe('startPoll', () => {
  it('ticks on the interval and never immediately', () => {
    const fn = vi.fn()
    const stop = startPoll(fn, 1000)
    expect(fn).not.toHaveBeenCalled()
    vi.advanceTimersByTime(3000)
    expect(fn).toHaveBeenCalledTimes(3)
    stop()
  })

  it('pauses while the tab is hidden and catches up once when it is shown again', () => {
    const fn = vi.fn()
    const stop = startPoll(fn, 1000)
    setVisibility('hidden')
    vi.advanceTimersByTime(5000)
    expect(fn).not.toHaveBeenCalled()
    setVisibility('visible')
    expect(fn).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(1000)
    expect(fn).toHaveBeenCalledTimes(2)
    stop()
  })

  it('does not fire on a visibility flip when no tick was missed', () => {
    const fn = vi.fn()
    const stop = startPoll(fn, 1000)
    setVisibility('hidden')
    setVisibility('visible')
    expect(fn).not.toHaveBeenCalled()
    stop()
  })

  it('stops ticking and listening after stop()', () => {
    const fn = vi.fn()
    const stop = startPoll(fn, 1000)
    setVisibility('hidden')
    vi.advanceTimersByTime(1000)
    stop()
    setVisibility('visible')
    vi.advanceTimersByTime(5000)
    expect(fn).not.toHaveBeenCalled()
  })
})

describe('createPollTask', () => {
  function deferredRuns() {
    const runs: { ticket: RequestTicket; finish: () => void; fail: (cause: Error) => void }[] = []
    const run = vi.fn(
      (ticket: RequestTicket) =>
        new Promise<void>((resolve, reject) => {
          runs.push({ ticket, finish: resolve, fail: reject })
        }),
    )
    return { run, runs }
  }

  it('skips poll ticks while the previous tick is still in flight', async () => {
    const { run, runs } = deferredRuns()
    const task = createPollTask(run)
    const first = task.poll()
    void task.poll()
    void task.poll()
    expect(run).toHaveBeenCalledTimes(1)
    runs[0]!.finish()
    await first
    void task.poll()
    expect(run).toHaveBeenCalledTimes(2)
  })

  it('marks an older run stale once a newer one starts', async () => {
    const { run, runs } = deferredRuns()
    const task = createPollTask(run)
    const tick = task.poll()
    const manual = task.refresh()
    expect(run).toHaveBeenCalledTimes(2)
    expect(runs[0]!.ticket.current).toBe(false)
    expect(runs[0]!.ticket.signal.aborted).toBe(true)
    expect(runs[1]!.ticket.current).toBe(true)
    runs[1]!.finish()
    runs[0]!.finish()
    await Promise.all([tick, manual])
    expect(runs[1]!.ticket.current).toBe(true)
  })

  it('never rejects from poll() but does from refresh()', async () => {
    const { run, runs } = deferredRuns()
    const task = createPollTask(run)
    const tick = task.poll()
    runs[0]!.fail(new Error('boom'))
    await expect(tick).resolves.toBeUndefined()
    const manual = task.refresh()
    runs[1]!.fail(new Error('boom'))
    await expect(manual).rejects.toThrow('boom')
    void task.poll()
    expect(run).toHaveBeenCalledTimes(3)
  })
})
