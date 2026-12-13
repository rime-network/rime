import { distance, type Point } from './f0.ts'

export type Frame = {
  phase: 'Nearest neighbour' | '2-opt' | 'Complete'
  tour: number[]
}

// The worker snapshots each yield before continuing to mutate the tour.
export function* solve(points: Point[]): Generator<Frame> {
  const n = points.length
  const remaining = points.map((_, i) => i).slice(1)
  const tour = [0]
  const batch = Math.ceil(n / 48)
  while (remaining.length) {
    const from = points[tour[tour.length - 1]]
    let best = Infinity
    let next = 0
    for (let i = 0; i < remaining.length; i++) {
      const d = distance(from, points[remaining[i]])
      if (d < best) {
        best = d
        next = i
      }
    }
    tour.push(remaining[next])
    remaining[next] = remaining[remaining.length - 1]
    remaining.pop()
    if (tour.length % batch === 0 || !remaining.length) yield { phase: 'Nearest neighbour', tour }
  }

  // Bound the full-size search to nearby edges in tour order.
  const span = n > 2048 ? 256 : n - 1
  for (let pass = 0; pass < 6; pass++) {
    let changed = false
    let pending = false
    for (let i = 0; i < n; i++) {
      const a = points[tour[i]]
      const b = points[tour[(i + 1) % n]]
      const ab = distance(a, b)
      let gain = 0
      let end = 0
      for (let offset = 2; offset <= Math.min(span, n - 2); offset++) {
        const j = (i + offset) % n
        const c = points[tour[j]]
        const d = points[tour[(j + 1) % n]]
        const saving = ab + distance(c, d) - distance(a, c) - distance(b, d)
        if (saving > gain) {
          gain = saving
          end = j
        }
      }
      if (gain > 0) {
        for (let l = Math.min(i, end) + 1, r = Math.max(i, end); l < r; l++, r--) {
          const tmp = tour[l]
          tour[l] = tour[r]
          tour[r] = tmp
        }
        changed = pending = true
      }
      if (pending && (i + 1) % (batch * 4) === 0) {
        yield { phase: '2-opt', tour }
        pending = false
      }
    }
    if (!changed) break
    if (pending) yield { phase: '2-opt', tour }
  }
  yield { phase: 'Complete', tour }
}
