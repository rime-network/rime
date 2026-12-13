const rate = 136
const rotations = [
  0, 1, 62, 28, 27,
  36, 44, 6, 55, 20,
  3, 10, 43, 25, 39,
  41, 45, 15, 21, 8,
  18, 2, 61, 56, 14,
].map(BigInt)

const rounds = [
  0x0000000000000001n, 0x0000000000008082n, 0x800000000000808an, 0x8000000080008000n,
  0x000000000000808bn, 0x0000000080000001n, 0x8000000080008081n, 0x8000000000008009n,
  0x000000000000008an, 0x0000000000000088n, 0x0000000080008009n, 0x000000008000000an,
  0x000000008000808bn, 0x800000000000008bn, 0x8000000000008089n, 0x8000000000008003n,
  0x8000000000008002n, 0x8000000000000080n, 0x000000000000800an, 0x800000008000000an,
  0x8000000080008081n, 0x8000000000008080n, 0x0000000080000001n, 0x8000000080008008n,
]

function rotate(value: bigint, bits: bigint) {
  return BigInt.asUintN(64, value << bits) | (value >> (64n - bits))
}

function keccak(a: bigint[]) {
  const b = Array<bigint>(25)
  const c = Array<bigint>(5)
  for (const rc of rounds) {
    for (let x = 0; x < 5; x++) {
      c[x] = a[x] ^ a[x + 5] ^ a[x + 10] ^ a[x + 15] ^ a[x + 20]
    }
    for (let x = 0; x < 5; x++) {
      const delta = c[(x + 4) % 5] ^ rotate(c[(x + 1) % 5], 1n)
      for (let y = 0; y < 5; y++) {
        const i = x + 5 * y
        b[y + 5 * ((2 * x + 3 * y) % 5)] = rotate(a[i] ^ delta, rotations[i])
      }
    }
    for (let row = 0; row < 25; row += 5) {
      for (let x = 0; x < 5; x++) {
        a[row + x] = b[row + x] ^ (~b[row + (x + 1) % 5] & b[row + (x + 2) % 5])
      }
    }
    a[0] ^= rc
  }
}

// Absorb once, then read consecutive little-endian words across rate blocks.
export function shake256(input: Uint8Array) {
  const padded = new Uint8Array((Math.floor(input.length / rate) + 1) * rate)
  padded.set(input)
  padded[input.length] = 0x1f
  padded[padded.length - 1] |= 0x80
  const view = new DataView(padded.buffer)
  const state = Array<bigint>(25).fill(0n)
  for (let offset = 0; offset < padded.length; offset += rate) {
    for (let i = 0; i < rate / 8; i++) state[i] ^= view.getBigUint64(offset + i * 8, true)
    keccak(state)
  }
  let word = 0
  return () => {
    if (word === rate / 4) {
      keccak(state)
      word = 0
    }
    const lane = state[word >> 1]
    return Number(word++ & 1 ? lane >> 32n : lane & 0xffffffffn)
  }
}

export function checkShake256() {
  const read = shake256(new Uint8Array())
  const output = new DataView(new ArrayBuffer(32))
  for (let i = 0; i < 32; i += 4) output.setUint32(i, read(), true)
  const hex = Array.from(new Uint8Array(output.buffer), b => b.toString(16).padStart(2, '0')).join('')
  if (hex !== '46b9dd2b0ba88d13233b3feb743eeb243fcd52ea62b81b82b50c27646ed5762f') {
    throw new Error('SHAKE256 empty-input check failed')
  }
}
