type Point = { x: number; y: number }
// Nodes are 206 × 42; reserve space for the arrow tip and node outline.
export function directedEdge(source: Point, target: Point) {
  const dx = target.x - source.x,
    dy = target.y - source.y
  if (dx === 0 && dy === 0) {
    const start = { x: source.x + 36, y: source.y - 25 }
    const end = { x: target.x - 36, y: target.y - 27 }
    return {
      start,
      end,
      path: `M ${start.x} ${start.y} C ${source.x + 110} ${source.y - 64}, ${source.x - 110} ${source.y - 64}, ${end.x} ${end.y}`,
    }
  }
  const scale = Math.min(107 / Math.abs(dx), 25 / Math.abs(dy))
  const start = { x: source.x + dx * scale, y: source.y + dy * scale }
  const end = { x: target.x - dx * scale, y: target.y - dy * scale }
  return { start, end, path: `M ${start.x} ${start.y} L ${end.x} ${end.y}` }
}
