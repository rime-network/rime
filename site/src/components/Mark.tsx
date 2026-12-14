import { useEffect, useRef } from 'react'
import '../styles/mark.css'

// The mark crystallizes once on load: center, then edges, then corners.
// Each time the hero's genesis header folds into its point, the center glints.

const EDGES = [[16, 7], [7, 16], [25, 16], [16, 25]]
const CORNERS = [[7, 7], [25, 7], [7, 25], [25, 25]]

export default function Mark() {
  const center = useRef<SVGCircleElement>(null)
  useEffect(() => {
    const dot = center.current!
    const glint = () => {
      dot.classList.remove('glint')
      void dot.getBoundingClientRect() // restart the animation
      dot.classList.add('glint')
    }
    window.addEventListener('rime:block', glint)
    return () => window.removeEventListener('rime:block', glint)
  }, [])

  return (
    <svg className="mark" viewBox="0 0 32 32" width="52" height="52" fill="#f4f4f4" role="img" aria-label="Rime">
      <circle ref={center} className="mark-center" cx="16" cy="16" r="3.2" fill="var(--accent)" />
      {EDGES.map(([x, y]) => <circle key={`${x},${y}`} className="mark-edge" cx={x} cy={y} r="1.9" />)}
      {CORNERS.map(([x, y]) => <circle key={`${x},${y}`} className="mark-corner" cx={x} cy={y} r="1.9" />)}
    </svg>
  )
}
