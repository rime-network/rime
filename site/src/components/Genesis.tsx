import { useEffect, useRef } from 'react'

// Block 0, written out field by field in the header's wire order, then
// collapsed into a single point. Layout follows rime-chain's Header.

const H = 96 // hex chars in an H48
const ZERO = '0'.repeat(H)

// The real testnet-t0r1 genesis header (vectors/consensus.json): 261 of its
// 268 bytes are zero.
const FIELDS: [string, string][] = [
  ['version', '01000000'],
  ['height', '00000000'],
  ['prev_id', ZERO],
  ['time', 'd0771f6b00000000'],
  ['target', '00000120'],
  ['nonce', '0000000000000000'],
  ['tx_root', ZERO],
  ['witness_root', ZERO],
  ['hist_root', ZERO],
  ['aux_root', ZERO],
]

const SPEED = 110 // characters per second
const HOLD = 1.6 // seconds the full header stays
const FOLD = 1.4 // seconds to collapse
const REST = 3.2 // seconds the point stays alone
const ACCENT = '#9cc2ff' // matches --accent and the logo's lit point
const MONO = 'ui-monospace, "SF Mono", Menlo, Consolas, monospace'

export default function Genesis() {
  const ref = useRef<HTMLCanvasElement>(null)
  useEffect(() => {
    const canvas = ref.current!
    const ctx = canvas.getContext('2d')
    if (!ctx) return
    const lines = FIELDS
    const total = lines.reduce((n, [, v]) => n + v.length, 0)
    const typing = total / SPEED
    const cycle = typing + HOLD + FOLD + REST
    const still = window.matchMedia('(prefers-reduced-motion: reduce)')
    let w = 0, h = 0, frame = 0, visible = true, folded = -1
    let start = performance.now()

    const draw = (t: number) => {
      ctx.clearRect(0, 0, w, h)
      const size = Math.max(9.5, Math.min(13, w / 92))
      const lh = size * 1.85
      const labelW = size * 9
      // Shorten roots on narrow screens rather than wrapping them.
      const room = Math.floor((Math.min(w - 32, size * 70) - labelW) / (size * 0.6))
      const blockW = labelW + Math.min(H, room) * size * 0.6
      const x0 = (w - blockW) / 2
      const y0 = h * 0.6
      const cx = w / 2
      const cy = y0 + lh * lines.length + lh * 0.8

      const local = t % cycle
      const fold = Math.min(1, Math.max(0, (local - typing - HOLD) / FOLD))
      const ease = fold * fold * (3 - 2 * fold)
      let budget = local * SPEED

      ctx.font = `${size}px ${MONO}`
      ctx.textBaseline = 'middle'
      lines.forEach(([key, value], i) => {
        const shown = Math.max(0, Math.min(value.length, Math.floor(budget)))
        budget -= value.length
        if (!shown) return
        let text = value.slice(0, shown)
        if (value.length > room && text.length > room) {
          const keep = Math.floor((room - 1) / 2)
          text = text.slice(0, keep) + '…' + text.slice(-keep)
        }
        const y = y0 + i * lh
        // Folding pulls every row toward the point and fades it out.
        const fy = y + (cy - y) * ease
        ctx.save()
        ctx.translate(cx, fy)
        ctx.scale(1 - ease * 0.92, 1 - ease * 0.6)
        ctx.translate(-cx, 0)
        ctx.fillStyle = '#fff'
        ctx.globalAlpha = (1 - ease) * 0.42
        ctx.fillText(key, x0, 0)
        ctx.globalAlpha = (1 - ease) * 0.88
        ctx.fillText(text, x0 + labelW, 0)
        if (shown < value.length) {
          const cw = ctx.measureText(text).width
          ctx.globalAlpha = 0.9
          ctx.fillRect(x0 + labelW + cw + 2, -size * 0.55, size * 0.55, size * 1.1)
        }
        ctx.restore()
      })

      // The point: born as the rows fold, then breathes until the next block.
      if (fold > 0) {
        const after = local - typing - HOLD
        const pulse = fold < 1 ? ease : 0.85 + 0.15 * Math.cos((after - FOLD) * 2.2)
        const r = 1.2 + 1.6 * pulse
        const tail = local > cycle - 0.6 ? (cycle - local) / 0.6 : 1
        ctx.fillStyle = ACCENT
        ctx.globalAlpha = tail
        ctx.beginPath()
        ctx.arc(cx, cy, r, 0, Math.PI * 2)
        ctx.fill()
        ctx.globalAlpha = 0.12 * pulse * tail
        ctx.beginPath()
        ctx.arc(cx, cy, r * 5, 0, Math.PI * 2)
        ctx.fill()
      }
      ctx.globalAlpha = 1
    }

    const resize = () => {
      w = canvas.clientWidth
      h = canvas.clientHeight
      if (!w || !h) return
      const scale = Math.min(window.devicePixelRatio || 1, 2)
      canvas.width = Math.round(w * scale)
      canvas.height = Math.round(h * scale)
      ctx.setTransform(scale, 0, 0, scale, 0, 0)
      // Reduced motion: the complete header, no animation.
      draw(still.matches ? typing + 0.01 : (performance.now() - start) / 1000)
    }
    const tick = (now: number) => {
      frame = 0
      if (still.matches || !visible || document.hidden) return
      const t = (now - start) / 1000
      draw(t)
      // Tell the mark when the header has folded into its point.
      const n = Math.floor(t / cycle)
      if (t % cycle >= typing + HOLD + FOLD && folded !== n) {
        folded = n
        window.dispatchEvent(new Event('rime:block'))
      }
      frame = requestAnimationFrame(tick)
    }
    const play = () => {
      if (!frame && !still.matches) frame = requestAnimationFrame(tick)
    }

    const sizer = new ResizeObserver(resize)
    sizer.observe(canvas)
    const watcher = new IntersectionObserver(([e]) => {
      visible = e.isIntersecting
      if (visible) play()
    })
    watcher.observe(canvas)
    const onVisibility = () => {
      if (!document.hidden) play()
    }
    const onMotion = () => {
      start = performance.now()
      folded = -1
      resize()
      play()
    }
    document.addEventListener('visibilitychange', onVisibility)
    still.addEventListener('change', onMotion)
    play()

    return () => {
      cancelAnimationFrame(frame)
      sizer.disconnect()
      watcher.disconnect()
      document.removeEventListener('visibilitychange', onVisibility)
      still.removeEventListener('change', onMotion)
    }
  }, [])

  return (
    <div className="genesis" aria-hidden="true">
      <canvas ref={ref} />
    </div>
  )
}
