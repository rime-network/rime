import { useEffect, useRef } from 'react'
import type { Point } from '../lib/f0'

type Props = {
  points: Point[]
  tour: number[]
  best?: number[]
  strip?: number[]
  pick?: (id: number) => void
}

const position = (v: number) => .05 + .9 * v / 65535

export default function TourBoard({ points, tour, best, strip, pick }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const hand = !!pick

  useEffect(() => {
    const el = canvas.current!
    const ctx = el.getContext('2d')!
    const style = getComputedStyle(el)
    const accent = style.getPropertyValue('--accent')
    const text = style.getPropertyValue('--text')
    let frame = 0

    function draw() {
      const size = el.clientWidth
      const ratio = window.devicePixelRatio
      el.width = el.height = Math.round(size * ratio)
      ctx.scale(ratio, ratio)
      const x = (i: number) => position(points[i][0]) * size
      const y = (i: number) => position(65535 - points[i][1]) * size
      ctx.lineJoin = 'round'
      function path(order: number[], color: string, alpha: number) {
        if (order.length < 2) return
        ctx.beginPath()
        for (const i of order) ctx.lineTo(x(i), y(i))
        if (order.length === points.length) ctx.closePath()
        ctx.globalAlpha = alpha
        ctx.lineWidth = hand ? 2 : 1
        ctx.strokeStyle = color
        ctx.stroke()
      }
      if (strip) path(strip, text, .24)
      if (best && best !== tour) path(best, accent, tour.length ? .45 : 1)
      path(tour, best && best !== tour ? text : accent, 1)
      ctx.globalAlpha = 1
      ctx.fillStyle = text
      ctx.beginPath()
      const radius = hand ? 5 : points.length > 2048 ? .8 : 2
      for (let i = 0; i < points.length; i++) {
        ctx.moveTo(x(i) + radius, y(i))
        ctx.arc(x(i), y(i), radius, 0, Math.PI * 2)
      }
      ctx.fill()
      if (hand) {
        ctx.fillStyle = accent
        for (const i of tour) {
          ctx.beginPath()
          ctx.arc(x(i), y(i), 7, 0, Math.PI * 2)
          ctx.fill()
        }
        const last = tour.at(-1)
        if (last !== undefined) {
          ctx.strokeStyle = accent
          ctx.beginPath()
          ctx.arc(x(last), y(last), 11, 0, Math.PI * 2)
          ctx.stroke()
        }
      }
    }
    function schedule() {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(draw)
    }
    const observer = new ResizeObserver(schedule)
    observer.observe(el)
    schedule()
    return () => {
      observer.disconnect()
      cancelAnimationFrame(frame)
    }
  }, [points, tour, best, strip, hand])

  return (
    <div className="play-board">
      <canvas ref={canvas} role="img" aria-label={`F0 tour, ${tour.length} of ${points.length} points visited`}
        onClick={event => {
          if (!pick) return
          const { width, left, top } = event.currentTarget.getBoundingClientRect()
          let nearest = -1
          let distance = Infinity
          points.forEach(([x, y], i) => {
            if (tour.includes(i)) return
            const dx = event.clientX - left - width * position(x)
            const dy = event.clientY - top - width * position(65535 - y)
            const d = dx * dx + dy * dy
            if (Math.max(Math.abs(dx), Math.abs(dy)) <= 22 && d < distance) {
              nearest = i
              distance = d
            }
          })
          if (nearest >= 0) pick(nearest)
        }} />
      {pick && points.map(([x, y], i) => (
        <button key={i} aria-label={`Point ${i} at ${x}, ${y}`} aria-pressed={tour.includes(i)}
          style={{ left: position(x) * 100 + '%', top: position(65535 - y) * 100 + '%' }}
          onClick={() => pick(i)} />
      ))}
    </div>
  )
}
