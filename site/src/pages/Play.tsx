import { useCallback, useMemo, useState, useSyncExternalStore } from 'react'
import PageIntro from '../components/PageIntro'
import SolverControls from '../components/SolverControls'
import TourBoard from '../components/TourBoard'
import { mobile, modes, overview, practice, rules } from '../content/play'
import { distance, encode, generate, length, normalize, score, stripTour } from '../lib/f0'
import '../styles/play.css'

const desktop = matchMedia('(min-width: 761px)')
function subscribe(listener: () => void) {
  desktop.addEventListener('change', listener)
  return () => desktop.removeEventListener('change', listener)
}

const format = (n?: number) => n === undefined ? '—' : n.toLocaleString('en-US')
const hex = (bytes: Uint8Array) => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('')
const randomSeed = () => hex(crypto.getRandomValues(new Uint8Array(48)))

function ExportTour({ tour }: { tour: number[] }) {
  const [message, setMessage] = useState('')
  function download() {
    const link = document.createElement('a')
    link.href = URL.createObjectURL(new Blob([encode(normalize(tour))]))
    link.download = 'rime-f0.bin'
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  }
  async function copy() {
    try {
      await navigator.clipboard.writeText(hex(encode(normalize(tour))))
      setMessage('Best tour copied.')
    } catch {
      setMessage('Clipboard unavailable. Download the file instead.')
    }
  }
  return (
    <div className="play-actions">
      <button onClick={download}>Download .bin</button>
      <button onClick={copy}>Copy hex</button>
      <span role="status">{message}</span>
    </div>
  )
}

type Instance = { seed: string, n: number }
type Result = { tour: number[], value: number }

function Game({ seed, n }: Instance) {
  const hand = n <= 40
  const points = useMemo(() => generate(Uint8Array.from(seed.match(/../g)!, pair => parseInt(pair, 16)), n), [seed, n])
  const strip = useMemo(() => stripTour(points), [points])
  const threshold = useMemo(() => length(points, strip), [points, strip])
  const [visible, setVisible] = useState(false)
  const [tour, setTour] = useState<number[]>([])
  const [best, setBest] = useState<Result>()
  const total = length(points, tour)
  const current = tour.length === n ? total : undefined
  const openLength = tour.length ? total - distance(points[tour[0]], points[tour[tour.length - 1]]) : 0

  const update = useCallback((order: number[]) => {
    setTour(order)
    if (order.length !== points.length) return
    const value = score(points, normalize(order))
    setBest(old => old && old.value < value ? old : { tour: order, value })
  }, [points])

  function pick(i: number) {
    if (!tour.includes(i)) update([...tour, i])
  }

  return (
    <section className="play-game" aria-label="Practice instance">
      <TourBoard points={points} tour={tour} best={best?.tour} strip={visible ? strip : undefined}
        pick={hand ? pick : undefined} />
      <div className="play-panel">
        <div className="play-progress" aria-live={hand ? 'polite' : 'off'}>
          <span className="eyebrow">{format(tour.length)} / {format(n)} visited</span>
          {hand ? (
            <div className="play-actions">
              <button disabled={!tour.length} onClick={() => update(tour.slice(0, -1))}>Undo</button>
              <button disabled={!tour.length} onClick={() => update([])}>Reset</button>
            </div>
          ) : <SolverControls points={points} update={update} />}
        </div>
        <dl>
          {current === undefined && tour.length > 0 && <div><dt>Open path</dt><dd>{format(openLength)}</dd></div>}
          <div><dt>Current score</dt><dd>{format(current)}</dd></div>
          <div><dt>Baseline</dt><dd>{format(threshold)}</dd></div>
          <div className="play-best"><dt>Best</dt><dd>{format(best?.value)}</dd></div>
          <div><dt>Qualifies</dt><dd>{current === undefined ? '—' : current < threshold ? 'Yes' : 'No'}</dd></div>
          <div><dt>Below baseline</dt><dd>{current === undefined ? '—' : ((threshold - current) * 100 / threshold).toFixed(2) + '%'}</dd></div>
        </dl>
        <label className="play-toggle">
          <input type="checkbox" checked={visible} onChange={e => setVisible(e.target.checked)} />
          Show baseline
        </label>
        {n === 16384 && best && <ExportTour key={best.value} tour={best.tour} />}
      </div>
    </section>
  )
}

function Playground() {
  const [mode, setMode] = useState(modes[0])
  const [instance, setInstance] = useState(() => ({ seed: randomSeed(), n: mode.initial }))
  const [seed, setSeed] = useState(instance.seed)
  const [count, setCount] = useState(String(instance.n))
  const n = Number(count)
  const validSize = Number.isInteger(n) && n >= mode.min && n <= mode.max
  const valid = /^[a-f\d]{96}$/i.test(seed) && validSize
  const dirty = seed !== instance.seed || n !== instance.n

  function select(next: typeof mode) {
    if (mode === next) return
    setMode(next)
    setCount(String(next.initial))
    setSeed(instance.seed)
    setInstance({ ...instance, n: next.initial })
  }

  return (
    <>
      <div className="play-tabs" role="tablist" aria-label="Practice mode">
        {modes.map((item, i) => (
          <button key={item.name} role="tab" id={'mode-' + i} aria-controls="practice"
            aria-selected={mode === item} tabIndex={mode === item ? 0 : -1}
            onClick={() => select(item)} onKeyDown={event => {
              const delta = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
              if (!delta) return
              event.preventDefault()
              const index = (i + delta + modes.length) % modes.length
              select(modes[index])
              document.getElementById('mode-' + index)?.focus()
            }}>{item.name}</button>
        ))}
      </div>
      <div role="tabpanel" id="practice" aria-labelledby={'mode-' + modes.indexOf(mode)}>
        <p>{mode.help}</p>
        <form onSubmit={event => {
          event.preventDefault()
          if (valid) setInstance({ seed, n })
        }}>
          <label>Seed · 96 hex digits
            <textarea value={seed} spellCheck={false} autoComplete="off" rows={2} required
              onChange={e => setSeed(e.target.value.trim())} />
          </label>
          <label>Points (n)
            <input type="number" min={mode.min} max={mode.max} required value={count}
              readOnly={mode.min === mode.max} onChange={e => setCount(e.target.value)} />
          </label>
          <button disabled={!dirty || !valid}>Apply</button>
          <button type="button" onClick={() => {
            const fresh = randomSeed()
            setSeed(fresh)
            const size = validSize ? n : instance.n
            setCount(String(size))
            setInstance({ seed: fresh, n: size })
          }}>Random seed</button>
        </form>
        {dirty && <p role="status">{valid ? 'Apply to replace the current puzzle.' :
          `Enter 96 hex digits and a whole point count from ${mode.min} to ${mode.max}.`}</p>}
        <Game key={instance.seed + instance.n} {...instance} />
      </div>
    </>
  )
}

export default function Play() {
  const large = useSyncExternalStore(subscribe, () => desktop.matches)
  return (
    <article className="container play">
      <PageIntro {...overview} />
      <p>{practice}</p>
      {large ? <Playground /> : <p className="play-mobile">{mobile}</p>}
      <section className="play-rules">
        <h2>How F0 works</h2>
        {rules.map(rule => <p key={rule}>{rule}</p>)}
      </section>
    </article>
  )
}
