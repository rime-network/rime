import { useState } from 'react'
import { example } from '../content/puzzle'

const { tours, points } = example
const project = ([x, y]: number[]) => [24 + x * 44, 246 - y * 44]

export default function TourExample() {
  const [tour, setTour] = useState(tours[1])
  const lengths = tour.order.slice(1).map((to, i) => {
    const [x, y] = points[tour.order[i]]
    return Math.abs(points[to][0] - x) + Math.abs(points[to][1] - y)
  })

  return (
    <figure className="tour">
      <svg viewBox="0 0 312 272" role="img" aria-label={tour.name + ' tour. Dashed lines connect consecutive points.'}>
        <defs>
          <pattern id="grid" width="44" height="44" x="24" y="26" patternUnits="userSpaceOnUse">
            <path d="M0 44V0H44" fill="none" stroke="var(--line)" strokeWidth="2" />
          </pattern>
        </defs>
        <rect width="312" height="272" fill="url(#grid)" />
        <polyline points={tour.order.map(i => project(points[i]).join(',')).join(' ')}
          stroke="var(--accent)" strokeDasharray="4 4" strokeWidth="1.6" fill="none" />
        {points.map((point, i) => (
          <g key={i} transform={'translate(' + project(point).join(' ') + ')'}>
            <circle r="13" fill="var(--text)" />
            <text y="4" textAnchor="middle" fontSize="12" fontFamily="var(--mono)">P{i}</text>
          </g>
        ))}
      </svg>
      <figcaption>
        <div role="group" aria-label="Select a tour">
          {tours.map(item => (
            <button key={item.name} aria-pressed={item === tour} onClick={() => setTour(item)}>{item.name}</button>
          ))}
        </div>
        <div aria-live="polite">
          <p>{tour.order.join(' → ')}</p>
          <p>{lengths.join(' + ')} = <strong>{lengths.reduce((a, b) => a + b)}</strong></p>
        </div>
        <p className="note">Dashed lines show the visiting order. Manhattan distance follows the grid.</p>
      </figcaption>
    </figure>
  )
}
