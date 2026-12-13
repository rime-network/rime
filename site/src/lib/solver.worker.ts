import { solve } from './solver'
import type { Point } from './f0'

let steps: ReturnType<typeof solve>

// Pull one frame at a time so pause never builds up a queue of results.
self.onmessage = ({ data }: MessageEvent<{ points?: Point[], reduced: boolean }>) => {
  if (data.points) steps = solve(data.points)
  while (true) {
    const { value: frame, done } = steps.next()
    if (done) return
    if (!data.reduced || frame.phase === 'Complete') {
      self.postMessage(frame)
      return
    }
  }
}
