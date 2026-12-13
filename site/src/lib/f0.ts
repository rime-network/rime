import { shake256 } from './shake256.ts'

export type Point = [number, number]

function checkSize(n: number) {
  if (!Number.isInteger(n) || n < 3 || n > 65536) throw new RangeError('Invalid tour size')
}

export function generate(seed: Uint8Array, n: number) {
  if (seed.length !== 48) throw new RangeError('Expected a 48-byte seed')
  checkSize(n)
  const read = shake256(seed)
  const seen = new Set<number>()
  const points: Point[] = []
  while (points.length < n) {
    const key = read()
    if (seen.has(key)) continue
    seen.add(key)
    points.push([key & 65535, key >>> 16])
  }
  return points
}

export function distance(a: Point, b: Point) {
  return Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1])
}

export function length(points: Point[], tour: number[]) {
  let total = 0
  let prev = tour[tour.length - 1]
  for (const i of tour) {
    total += distance(points[prev], points[i])
    prev = i
  }
  return total
}

export function stripTour(points: Point[]) {
  return points.map((_, i) => i).sort((i, j) => {
    const [x, y] = points[i]
    const [u, v] = points[j]
    const strip = x >> 9
    return strip - (u >> 9) || (strip & 1 ? v - y : y - v) || x - u || i - j
  })
}

export function baseline(points: Point[]) {
  return length(points, stripTour(points))
}

function validate(tour: number[], n: number, canonical: boolean) {
  checkSize(n)
  if (tour.length !== n) throw new Error('Wrong tour length')
  const seen = new Uint8Array(n)
  for (const i of tour) {
    if (!Number.isInteger(i) || i < 0 || i >= n || seen[i]) throw new Error('Invalid permutation')
    seen[i] = 1
  }
  if (canonical && (tour[0] !== 0 || tour[1] >= tour[n - 1])) throw new Error('Noncanonical tour')
}

export function normalize(tour: number[]) {
  validate(tour, tour.length, false)
  const start = tour.indexOf(0)
  const rest = tour.slice(start + 1).concat(tour.slice(0, start))
  return [0, ...(rest[0] > rest[rest.length - 1] ? rest.reverse() : rest)]
}

export function encode(tour: number[]) {
  validate(tour, tour.length, true)
  const bytes = new Uint8Array(tour.length * 2)
  const view = new DataView(bytes.buffer)
  tour.forEach((id, i) => view.setUint16(2 * i, id, true))
  return bytes
}

export function score(points: Point[], tour: number[]) {
  validate(tour, points.length, true)
  return length(points, tour)
}
