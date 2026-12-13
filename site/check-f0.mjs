import assert from 'node:assert/strict'
import { checkShake256 } from './src/lib/shake256.ts'
import { baseline, encode, generate, normalize, score } from './src/lib/f0.ts'
import vectors from './src/lib/puzzle-vectors.json' with { type: 'json' }

checkShake256()
for (const vector of vectors) {
  const { n } = vector
  const seed = Buffer.from(vector.seed, 'hex')
  const start = performance.now()
  const points = generate(seed, n)
  const split = performance.now()
  const threshold = baseline(points)
  const end = performance.now()
  assert.equal(points.length, n)
  assert.deepEqual(points.slice(0, 4), vector.first_points)
  assert.deepEqual(points.at(-1), vector.last_point)
  assert.equal(threshold, vector.baseline)
  const reversed = points.map((_, i) => n - 1 - i)
  const tour = normalize(reversed)
  assert.equal(score(points, tour), vector.reversed_tour_score)
  const bytes = Buffer.from(encode(tour))
  assert.equal(bytes.toString('hex', 0, 8), vector.reversed_tour_solution_prefix)
  assert.equal(bytes.length, 2 * n)
  for (let i = 0; i < n; i++) assert.equal(bytes.readUInt16LE(2 * i), i)
  assert.throws(() => score(points, reversed))
  assert.throws(() => score(points, [0, ...tour.slice(1).reverse()]))
  assert.throws(() => score(points, tour.slice(1)))
  for (const bad of [1, -1, n, 1.5, NaN]) assert.throws(() => score(points, tour.with(2, bad)))
  console.log(`n=${n} passed · generate ${(split - start).toFixed(2)} ms · baseline ${(end - split).toFixed(2)} ms`)
}
