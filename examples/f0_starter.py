#!/usr/bin/env python3
"""Minimal zero-dependency starter solver for Rime's F0 Puzzle (16,384-point L1 TSP).

Usage:
  # Solve the live testnet round directly (fetches seed from faucet.rime.network):
  python3 examples/f0_starter.py --out solution.bin

  # Or solve an exported instance or explicit 96-hex-char seed:
  python3 examples/f0_starter.py --seed <96-hex-seed> --out solution.bin --seconds 5

Then score or commit with the Rime CLI:
  rime puzzle instance round.json
  rime puzzle score round.json solution.bin
  rime puzzle commit miner.wallet solution.bin
"""

import argparse
import hashlib
import json
import struct
import time
import urllib.request


def generate_points(seed: bytes, n: int = 16384) -> list[tuple[int, int]]:
    if len(seed) != 48:
        raise ValueError("Expected a 48-byte (96 hex char) seed")
    # Over-allocate stream slightly to cover rare collisions in 32-bit space.
    stream = hashlib.shake_256(seed).digest((n + 256) * 4)
    seen: set[int] = set()
    pts: list[tuple[int, int]] = []
    off = 0
    while len(pts) < n:
        if off + 4 > len(stream):
            stream = hashlib.shake_256(seed).digest(len(stream) * 2)
        (key,) = struct.unpack_from("<I", stream, off)
        off += 4
        if key in seen:
            continue
        seen.add(key)
        pts.append((key & 0xFFFF, key >> 16))
    return pts


def strip_tour(pts: list[tuple[int, int]]) -> list[int]:
    return sorted(
        range(len(pts)),
        key=lambda i: (
            pts[i][0] >> 9,
            -pts[i][1] if (pts[i][0] >> 9) & 1 else pts[i][1],
            pts[i][0],
            i,
        ),
    )


def tour_length(pts: list[tuple[int, int]], tour: list[int]) -> int:
    n = len(tour)
    total = 0
    px, py = pts[tour[-1]]
    for idx in tour:
        x, y = pts[idx]
        total += abs(px - x) + abs(py - y)
        px, py = x, y
    return total


def normalize(tour: list[int]) -> list[int]:
    i0 = tour.index(0)
    rot = tour[i0:] + tour[:i0]
    if rot[1] > rot[-1]:
        rot = [rot[0]] + rot[1:][::-1]
    return rot


def windowed_two_opt(
    pts: list[tuple[int, int]],
    tour: list[int],
    window: int = 64,
    seconds: float = 3.0,
) -> list[int]:
    """Fast windowed 2-opt starting from the strip baseline (replace with your own heuristic)."""
    n = len(tour)
    t = list(tour)
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        improved = False
        for i in range(n - 2):
            a_x, a_y = pts[t[i]]
            b_x, b_y = pts[t[i + 1]]
            ab = abs(a_x - b_x) + abs(a_y - b_y)
            limit = min(n - 1, i + window)
            for j in range(i + 2, limit):
                c_x, c_y = pts[t[j]]
                d_x, d_y = pts[t[j + 1]]
                before = ab + abs(c_x - d_x) + abs(c_y - d_y)
                after = abs(a_x - c_x) + abs(a_y - c_y) + abs(b_x - d_x) + abs(b_y - d_y)
                if after < before:
                    t[i + 1 : j + 1] = reversed(t[i + 1 : j + 1])
                    b_x, b_y = c_x, c_y
                    ab = abs(a_x - b_x) + abs(a_y - b_y)
                    improved = True
            if (i & 1023) == 0 and time.monotonic() >= deadline:
                break
        if not improved:
            break
    return t


def fetch_live_seed(api: str) -> tuple[int, str, int | None]:
    req = urllib.request.Request(api, headers={"User-Agent": "rime-f0-starter"})
    with urllib.request.urlopen(req, timeout=10) as r:
        data = json.load(r)
    p = data["puzzle"]
    return int(p["round"]), str(p["seed"]), p.get("baseline")


def main() -> None:
    ap = argparse.ArgumentParser(description="Minimal Rime F0 starter solver (zero dependencies)")
    ap.add_argument("--seed", help="48-byte round seed in hex (96 chars). Fetches live round if omitted.")
    ap.add_argument("--n", type=int, default=16384, help="Number of points (default: 16384)")
    ap.add_argument("--seconds", type=float, default=3.0, help="2-opt time budget in seconds (default: 3.0)")
    ap.add_argument("--window", type=int, default=64, help="2-opt search window (default: 64)")
    ap.add_argument("--out", default="solution.bin", help="Output binary tour path (default: solution.bin)")
    ap.add_argument("--api", default="https://faucet.rime.network/api/status", help="Live status API URL")
    args = ap.parse_args()

    round_num = None
    expected_baseline = None
    if args.seed:
        seed_hex = args.seed.strip()
    else:
        round_num, seed_hex, expected_baseline = fetch_live_seed(args.api)
        print(f"Fetched live testnet Round #{round_num} (seed {seed_hex[:16]}...)")

    t0 = time.monotonic()
    pts = generate_points(bytes.fromhex(seed_hex), args.n)
    base_tour = strip_tour(pts)
    base_score = tour_length(pts, base_tour)
    if expected_baseline is not None and base_score != expected_baseline:
        raise RuntimeError(f"Baseline mismatch: computed {base_score}, chain reported {expected_baseline}")

    improved = windowed_two_opt(pts, base_tour, window=args.window, seconds=args.seconds)
    best = normalize(improved)
    best_score = tour_length(pts, best)
    gain_pct = (base_score - best_score) * 100.0 / base_score

    with open(args.out, "wb") as f:
        f.write(struct.pack(f"<{len(best)}H", *best))

    elapsed = time.monotonic() - t0
    print(f"Points:   {args.n:,}")
    print(f"Baseline: {base_score:,}")
    print(f"Best:     {best_score:,} (-{gain_pct:.2f}% in {elapsed:.2f}s)")
    print(f"Saved:    {args.out} ({len(best) * 2:,} bytes)")


if __name__ == "__main__":
    main()
