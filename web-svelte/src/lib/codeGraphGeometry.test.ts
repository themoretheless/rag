import { describe, expect, it } from 'vitest'
import { directedEdge } from './codeGraphGeometry'
describe('directed code graph geometry', () => {
  it.each([
    [260, 0],
    [-260, 0],
    [0, 82],
    [0, -82],
    [260, 82],
    [-260, -82],
  ])('keeps endpoints outside node bodies: %s,%s', (x, y) => {
    const edge = directedEdge({ x: 130, y: 70 }, { x: 130 + x, y: 70 + y })
    expect(Math.abs(edge.start.x - 130) > 103 || Math.abs(edge.start.y - 70) > 21).toBe(true)
    expect(Math.abs(edge.end.x - 130 - x) > 103 || Math.abs(edge.end.y - 70 - y) > 21).toBe(true)
  })
  it('draws a directed self loop above the node', () => {
    const edge = directedEdge({ x: 130, y: 70 }, { x: 130, y: 70 })
    expect(edge.path).toContain(' C ')
    expect(edge.start).not.toEqual(edge.end)
    expect(edge.end.y).toBeLessThan(49)
  })
})
