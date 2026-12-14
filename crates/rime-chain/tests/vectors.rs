//! Consensus test vectors in `vectors/consensus.json`, produced by the production code.
//! The test fails when consensus output changes; review the diff, then regenerate with
//! `RIME_REGEN_VECTORS=1 cargo test --release -p rime-chain --test vectors`.
use rime_chain::block::{Block, Mmr};
use rime_chain::chain::{Chain, DEVNET, TESTNET};
use rime_chain::pow::{Pow, Target, asert, key_height, pow_key};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Renders a list of JSON objects, one per line, from `(key, value)` pairs whose values are already JSON.
fn objects(rows: Vec<Vec<(&str, String)>>) -> String {
    let rows: Vec<String> = rows
        .into_iter()
        .map(|r| format!("    {{{}}}", r.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect::<Vec<_>>().join(", ")))
        .collect();
    format!("[\n{}\n  ]", rows.join(",\n"))
}

fn s(x: impl std::fmt::Display) -> String {
    format!("\"{x}\"")
}

fn generate() -> String {
    let mut sections: Vec<(&str, String)> = vec![];

    sections.push(("networks", objects([DEVNET, TESTNET].iter().map(|p| {
        let c = Chain::new(*p);
        let g = c.header(0).expect("genesis");
        vec![("name", s(p.name)), ("chain_id", s(hex(&p.chain_id()))), ("genesis_header", s(hex(&g.encode()))), ("genesis_id", s(hex(&g.id())))]
    }).collect())));

    let compacts = [0x20_010000u32, 0x20_100000, 0x1f_7fffff, 0x1d_00ffff, 0x03_010000, 0x21_010000, 0x20_00ffff];
    sections.push(("compact_target_work", objects(compacts.iter().map(|&c| {
        let valid = (3..=32).contains(&(c >> 24)) && c & 0xff_ffff >= 1 << 16;
        vec![("compact", s(format!("{c:08x}"))), ("valid", valid.to_string()), ("work", s(if valid { Target(c).work() } else { 0 }))]
    }).collect())));

    // The minimum testnet target as a little-endian hash, and the same hash plus one.
    let mut at = [0u8; 32];
    at[31] = 1;
    let mut above = at;
    above[0] = 1;
    sections.push(("target_comparison", objects([at, above].iter().map(|h| {
        vec![("compact", s("20010000")), ("hash", s(hex(h))), ("met", Target(0x20_010000).met_by(h).to_string())]
    }).collect())));

    let anchor = Target(0x1f_7fffff);
    let cases = [(0, 0), (120, 1), (121, 1), (119, 1), (3_600 + 120, 1), (-3_480, 1), (1_200, 100), (1_000_000, 1), (-1_000_000, 1)];
    sections.push(("asert", objects(cases.iter().map(|&(elapsed, blocks)| {
        vec![("anchor", s("1f7fffff")), ("limit", s(format!("{:08x}", TESTNET.limit.0))), ("elapsed", elapsed.to_string()), ("blocks", blocks.to_string()),
            ("target", s(format!("{:08x}", asert(anchor, TESTNET.limit, elapsed, blocks).0)))]
    }).collect())));

    sections.push(("key_height", objects([0u32, 64, 16_447, 16_448, 32_831, 32_832].iter().map(|&h| {
        vec![("height", h.to_string()), ("key_height", key_height(h).to_string())]
    }).collect())));

    let mut mmr = Mmr::default();
    let mut rows = vec![];
    for i in 1..=5u8 {
        mmr.push([i; 48], 256 * i as u128);
        rows.push(vec![("leaves", i.to_string()), ("root", s(hex(&mmr.root()))), ("work", s(mmr.work()))]);
    }
    sections.push(("mmr", objects(rows)));

    // Block 1 of devnet paying a fixed root, with an aux list of each size.
    let c = Chain::new(DEVNET);
    let mut rows = vec![];
    for n in [0u16, 1, 3] {
        let mut b = c.template([7; 48], &[], DEVNET.genesis_time + 120);
        b.aux = (1..=n).map(|t| (t, [t as u8; 48])).collect();
        b.header.aux_root = b.aux_root();
        rows.push(vec![("aux_entries", n.to_string()), ("block", s(hex(&b.encode()))), ("block_id", s(hex(&b.header.id()))),
            ("tx_root", s(hex(&b.header.tx_root))), ("aux_root", s(hex(&b.header.aux_root)))]);
    }
    sections.push(("blocks", objects(rows)));

    let b: Block = c.template([7; 48], &[], DEVNET.genesis_time + 120);
    let key = pow_key(&DEVNET.chain_id(), &c.id_at(0).expect("genesis"));
    let hash = Pow::default().hash(&key, &b.header.encode()).expect("RandomX");
    sections.push(("randomx", objects(vec![vec![("key", s(hex(&key))), ("header", s(hex(&b.header.encode()))), ("hash", s(hex(&hash)))]])));

    let body: Vec<String> = sections.iter().map(|(k, v)| format!("  \"{k}\": {v}")).collect();
    format!("{{\n  \"schema\": 1,\n{}\n}}\n", body.join(",\n"))
}

#[test]
fn consensus_vectors_are_current() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vectors/consensus.json");
    let fresh = generate();
    if std::env::var_os("RIME_REGEN_VECTORS").is_some() {
        std::fs::write(&path, &fresh).unwrap();
    }
    let stored = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(stored == fresh, "consensus output differs from {}; review and regenerate (see the module docs)", path.display());
}
