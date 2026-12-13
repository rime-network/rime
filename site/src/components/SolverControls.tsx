import { useEffect, useRef, useState } from 'react'
import Solver from '../lib/solver.worker?worker&inline'
import type { Point } from '../lib/f0'
import type { Frame } from '../lib/solver'

type Props = {
  points: Point[]
  update: (tour: number[]) => void
}

export default function SolverControls({ points, update }: Props) {
  const worker = useRef<Worker | null>(null)
  const [status, setStatus] = useState('Ready')
  const [paused, setPaused] = useState(false)
  const [frame, setFrame] = useState<Frame>()
  const active = status === 'Nearest neighbour' || status === '2-opt'

  useEffect(() => () => worker.current?.terminate(), [])

  function stop(message: string) {
    worker.current?.terminate()
    worker.current = null
    setStatus(message)
    setPaused(false)
    setFrame(undefined)
  }

  function run() {
    const solver = new Solver()
    worker.current = solver
    setStatus('Nearest neighbour')
    update([])
    solver.onerror = () => stop('Solver failed. Try again.')
    solver.onmessage = ({ data }: MessageEvent<Frame>) => setFrame(data)
    solver.postMessage({ points, reduced: matchMedia('(prefers-reduced-motion: reduce)').matches })
  }

  useEffect(() => {
    if (!frame || paused) return
    const timer = window.setTimeout(() => {
      setFrame(undefined)
      update(frame.tour)
      if (frame.phase === 'Complete') stop('Complete')
      else {
        setStatus(frame.phase)
        worker.current?.postMessage({ reduced: matchMedia('(prefers-reduced-motion: reduce)').matches })
      }
    }, points.length > 2048 ? 50 : 85)
    return () => clearTimeout(timer)
  }, [frame, paused, points, update])

  return (
    <>
      <span role="status">{paused ? 'Paused · ' : ''}{status}</span>
      <div className="play-actions">
        {active ? (
          <>
            <button className="primary" onClick={() => setPaused(!paused)}>{paused ? 'Resume' : 'Pause'}</button>
            <button onClick={() => stop('Cancelled')}>Cancel</button>
          </>
        ) : <button className="primary" onClick={run}>Run solver</button>}
      </div>
    </>
  )
}
