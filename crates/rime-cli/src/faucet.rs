//! `rime faucet`: a public web faucet that pays testnet coins through the local node.
//! Each address and each client IP may claim once per window. Limits reset when the faucet restarts.
use crate::http::{self, Request, Response};
use crate::net::Msg;
use crate::store::running_node;
use crate::wallet::Exposure;
use crate::{NET, Res, coins, load, node, parse_amount, remote_wallet};
use rime_core::address;
use rime_core::hash::H48;
use rime_core::tx::POLICY_V0;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const USAGE: &str = "usage: rime faucet <wallet> [--listen host:port] [--amount RIME] [--behind-proxy]
  serves a claim page (default 0.0.0.0:8335, 10 RIME per claim; one claim per address per day and per IP per hour)
  --behind-proxy takes the client IP from the last X-Forwarded-For entry";

const PER_ADDRESS: Duration = Duration::from_secs(24 * 3600);
const PER_IP: Duration = Duration::from_secs(3600);
/// How long public API responses are reused, so page views do not each query the node.
const API_TTL: Duration = Duration::from_secs(5);

struct Faucet {
    wallet: String,
    seed: [u8; 32],
    amount: u64,
    behind_proxy: bool,
    /// Serializes payments so each one sees the previous one's change.
    state: Mutex<Limits>,
    api: Mutex<HashMap<&'static str, (Instant, Response)>>,
}

#[derive(Default)]
struct Limits {
    addresses: HashMap<H48, Instant>,
    ips: HashMap<IpAddr, Instant>,
}

impl Faucet {
    /// Serves a public read-only endpoint, refreshing it at most once per [`API_TTL`].
    fn cached(&self, key: &'static str, fresh: impl FnOnce() -> Response) -> Response {
        let mut api = self.api.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, r)) = api.get(key).filter(|(at, _)| at.elapsed() < API_TTL) {
            return r.clone();
        }
        let r = fresh();
        api.insert(key, (Instant::now(), r.clone()));
        r
    }

    /// The client's rate-limit key: its IPv4 address, or its IPv6 /64, since one host can use a whole /64.
    fn client(&self, r: &Request) -> IpAddr {
        let forwarded = r.headers.get("x-forwarded-for").and_then(|v| v.rsplit(',').next()?.trim().parse().ok());
        rate_key(if self.behind_proxy { forwarded.unwrap_or(r.peer) } else { r.peer })
    }

    fn claim(&self, r: &Request) -> Response {
        let Some((POLICY_V0, root)) = r.fields.get("address").and_then(|a| address::decode(NET.hrp, a.trim())) else {
            return Response::error(400, &format!("enter a valid {} address", NET.name));
        };
        let ip = self.client(r);
        let mut limits = self.state.lock().expect("faucet lock");
        let now = Instant::now();
        limits.addresses.retain(|_, t| now.duration_since(*t) < PER_ADDRESS);
        limits.ips.retain(|_, t| now.duration_since(*t) < PER_IP);
        if limits.addresses.contains_key(&root) {
            return Response::error(429, "this address already claimed today");
        }
        if limits.ips.contains_key(&ip) {
            return Response::error(429, "one claim per hour from each network address");
        }
        match self.pay(root) {
            Ok(txid) => {
                limits.addresses.insert(root, now);
                limits.ips.insert(ip, now);
                let id: String = txid.iter().map(|b| format!("{b:02x}")).collect();
                println!("paid {}", coins(self.amount)); // Addresses stay out of logs.
                Response::json(200, format!("{{\"txid\":\"{id}\",\"amount\":{}}}", self.amount))
            }
            Err(e) => {
                eprintln!("faucet payment failed: {e}");
                Response::error(503, "the faucet cannot pay right now; try again later")
            }
        }
    }

    fn pay(&self, to: H48) -> Res<H48> {
        let n = running_node().ok_or("node is not running")?;
        let mut exposure = Exposure::open(&self.wallet)?;
        let t = remote_wallet(n, &self.seed, true, &exposure)?.pay(&mut exposure, &NET.chain_id(), to, self.amount, "vault")?;
        let txid = t.tx.txid();
        match node::call(n, &Msg::Submit(t))? {
            Msg::Done(e) if e.is_empty() => Ok(txid),
            Msg::Done(e) => Err(e.into()),
            m => Err(format!("unexpected node response: {m:?}").into()),
        }
    }
}

pub fn run(args: &[&str]) -> Res {
    let [wallet, ref rest @ ..] = args[..] else { return Err(USAGE.into()) };
    let (mut listen, mut amount, mut behind_proxy): (SocketAddr, u64, bool) = ("0.0.0.0:8335".parse()?, 10 * rime_chain::chain::COIN, false);
    let mut it = rest.iter();
    while let Some(&flag) = it.next() {
        match flag {
            "--behind-proxy" => behind_proxy = true,
            "--listen" => listen = it.next().ok_or(USAGE)?.parse().map_err(|_| "invalid listen address")?,
            "--amount" => amount = it.next().and_then(|a| parse_amount(a)).ok_or("invalid amount")?,
            _ => return Err(USAGE.into()),
        }
    }
    running_node().ok_or("start a node first: rime node --mine <wallet>")?;
    let f = Faucet { wallet: wallet.into(), seed: load(wallet)?, amount, behind_proxy, state: Mutex::default(), api: Mutex::default() };
    println!("faucet on http://{listen}, paying {} per claim", coins(amount));
    http::serve(listen, move |r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/") => Response::html(&PAGE.replace("{amount}", &coins(f.amount)).replace("{net}", NET.name).replace("{hrp}", NET.hrp)),
        ("POST", "/claim") => f.claim(r),
        ("GET", "/api/status") => f.cached("status", crate::dashboard::status),
        ("GET", "/api/leaderboard") => f.cached("leaderboard", || match crate::puzzle::leaderboard_json(None) {
            Ok(j) => Response::json(200, j),
            Err(_) => Response::error(503, "node did not respond"),
        }),
        ("GET", "/api/blocks") => explorer_blocks(r),
        ("GET", "/api/block") => explorer_block(r),
        ("GET", "/api/tx") => explorer_tx(r),
        ("GET", "/api/address") => explorer_address(r),
        _ => Response::error(404, "not found"),
    })
}

fn hex_h48(id: &H48) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex_h48(s: &str) -> Option<H48> {
    if s.len() != 96 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 48];
    for i in 0..48 {
        out[i] = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn block_summary_json(b: &rime_chain::block::Block) -> String {
    let hd = &b.header;
    let id = hex_h48(&hd.id());
    let weight: usize = b.txs.iter().map(|t| t.weight()).sum::<usize>() + rime_chain::block::aux_weight(b.aux.len());
    let reward: u64 = b.txs.first().map(|cb| cb.tx.outputs.iter().map(|o| o.value).sum()).unwrap_or(0);
    format!(
        "{{\"height\":{},\"id\":\"{id}\",\"time\":{},\"txs\":{},\"weight\":{weight},\"reward\":{reward},\"target\":{},\"aux\":{}}}",
        hd.height, hd.time, b.txs.len(), hd.target, b.aux.len()
    )
}

fn tx_json(t: &rime_chain::block::SignedTx, coinbase: bool) -> String {
    let txid = hex_h48(&t.tx.txid());
    let total_out: u64 = t.tx.outputs.iter().map(|o| o.value).sum();
    let outs: Vec<String> = t
        .tx
        .outputs
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let a = address::encode(NET.hrp, o.policy_version, &o.policy_root);
            format!("{{\"vout\":{i},\"value\":{},\"address\":\"{a}\"}}", o.value)
        })
        .collect();
    format!(
        "{{\"txid\":\"{txid}\",\"coinbase\":{coinbase},\"inputs\":{},\"outputs\":[{}],\"total_out\":{total_out},\"fee\":{},\"weight\":{},\"aux\":{}}}",
        t.tx.inputs.len(),
        outs.join(","),
        t.tx.fee,
        t.weight(),
        t.tx.aux.len()
    )
}

fn explorer_blocks(r: &Request) -> Response {
    let Some(n) = running_node() else { return Response::error(503, "node is not running") };
    let Ok(Msg::Status(s)) = node::call(n, &Msg::GetStatus) else {
        return Response::error(503, "node did not respond");
    };
    let limit = r.fields.get("limit").and_then(|v| v.parse::<u32>().ok()).unwrap_or(15).clamp(1, 30);
    let end = r.fields.get("before").and_then(|v| v.parse::<u32>().ok()).map(|b| b.min(s.height)).unwrap_or(s.height);
    let start = end.saturating_sub(limit.saturating_sub(1));
    let count = (end - start + 1) as u16;
    match node::call(n, &Msg::GetBlockRange { from: start, count }) {
        Ok(Msg::Blocks(mut blocks)) => {
            blocks.reverse();
            let items: Vec<String> = blocks.iter().map(block_summary_json).collect();
            Response::json(200, format!("{{\"height\":{},\"blocks\":[{}]}}", s.height, items.join(",")))
        }
        _ => Response::error(503, "node did not respond"),
    }
}

fn explorer_block(r: &Request) -> Response {
    let Some(n) = running_node() else { return Response::error(503, "node is not running") };
    let Some(h) = r.fields.get("height").and_then(|v| v.parse::<u32>().ok()) else {
        return Response::error(400, "specify a valid block height");
    };
    match node::call(n, &Msg::GetBlockRange { from: h, count: 1 }) {
        Ok(Msg::Blocks(blocks)) => {
            let Some(b) = blocks.first() else { return Response::error(404, "block not found") };
            let hd = &b.header;
            let txs: Vec<String> = b.txs.iter().enumerate().map(|(i, t)| tx_json(t, i == 0)).collect();
            let aux: Vec<String> = b.aux.iter().map(|(t, c)| format!("{{\"type\":{t},\"commitment\":\"{}\"}}", hex_h48(c))).collect();
            Response::json(
                200,
                format!(
                    "{{\"height\":{},\"id\":\"{}\",\"version\":{},\"prev_id\":\"{}\",\"time\":{},\"target\":{},\"nonce\":{},\"tx_root\":\"{}\",\"witness_root\":\"{}\",\"hist_root\":\"{}\",\"aux_root\":\"{}\",\"aux\":[{}],\"txs\":[{}]}}",
                    hd.height, hex_h48(&hd.id()), hd.version, hex_h48(&hd.prev_id), hd.time, hd.target, hd.nonce,
                    hex_h48(&hd.tx_root), hex_h48(&hd.witness_root), hex_h48(&hd.hist_root), hex_h48(&hd.aux_root),
                    aux.join(","), txs.join(",")
                ),
            )
        }
        _ => Response::error(503, "node did not respond"),
    }
}

fn explorer_tx(r: &Request) -> Response {
    let Some(n) = running_node() else { return Response::error(503, "node is not running") };
    let Some(id) = r.fields.get("id").and_then(|v| unhex_h48(v.trim())) else {
        return Response::error(400, "enter a 96-character hex transaction id");
    };
    match node::call(n, &Msg::GetTx(id)) {
        Ok(Msg::TxFound { height, tx: Some(t) }) => {
            let h_json = height.map_or("null".to_string(), |h| h.to_string());
            let cb = t.witnesses.is_empty();
            Response::json(200, format!("{{\"height\":{h_json},\"tx\":{}}}", tx_json(&t, cb)))
        }
        Ok(Msg::TxFound { tx: None, .. }) => Response::error(404, "transaction not found in mempool or recent blocks"),
        _ => Response::error(503, "node did not respond"),
    }
}

fn explorer_address(r: &Request) -> Response {
    let Some(n) = running_node() else { return Response::error(503, "node is not running") };
    let addr_str = r.fields.get("addr").map(|s| s.trim()).unwrap_or("");
    let Some((POLICY_V0, root)) = address::decode(NET.hrp, addr_str) else {
        return Response::error(400, &format!("enter a valid {} address", NET.name));
    };
    match node::fetch(&[root], |m| node::call(n, &m)) {
        Ok(infos) => {
            let info = infos.into_iter().next().unwrap_or_default();
            let available: u64 = info.coins.iter().map(|c| c.1.value).sum();
            let utxos: Vec<String> = info
                .coins
                .iter()
                .take(100)
                .map(|((txid, vout), out, h)| {
                    format!("{{\"txid\":\"{}\",\"vout\":{vout},\"value\":{},\"height\":{h}}}", hex_h48(txid), out.value)
                })
                .collect();
            Response::json(
                200,
                format!(
                    "{{\"address\":\"{}\",\"available\":{available},\"immature\":{},\"used\":{},\"exposed\":{},\"utxo_count\":{},\"utxos\":[{}]}}",
                    crate::http::escape(addr_str),
                    info.immature,
                    info.used,
                    info.exposed,
                    info.coins.len(),
                    utxos.join(",")
                ),
            )
        }
        Err(_) => Response::error(503, "node did not respond"),
    }
}

fn rate_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6((u128::from(v6) & !0u128 << 64).into()),
        },
        v4 => v4,
    }
}

const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Rime {net} faucet</title>
<style>
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#000;color:#fff;font:16px/1.5 system-ui,sans-serif}
main{width:min(560px,90vw)}h1{font-weight:500;letter-spacing:-.02em}p{color:#9a9a9a}
form{display:flex;gap:8px;margin-top:24px}input{flex:1;min-height:44px;padding:0 12px;background:#0b0b0b;color:#fff;border:1px solid #333;border-radius:6px;font:14px ui-monospace,monospace}
button{min-height:44px;padding:0 18px;background:#9cc2ff;color:#000;border:0;border-radius:6px;font-weight:600;cursor:pointer}
button:disabled{opacity:.5}#out{margin-top:16px;font:13px ui-monospace,monospace;word-break:break-all;color:#9cc2ff}
</style></head><body><main>
<h1>Rime {net} faucet</h1>
<p>Get {amount} for testing. Testnet coins have no value and the network may be reset at any time.</p>
<form id="f"><input name="address" placeholder="{hrp}1..." autocomplete="off" required aria-label="Address"><button>Claim</button></form>
<div id="out" role="status"></div>
<script>
const f=document.getElementById('f'),out=document.getElementById('out')
f.onsubmit=async e=>{e.preventDefault();const b=f.querySelector('button');b.disabled=true;out.textContent='Signing and sending...'
try{const r=await fetch('/claim',{method:'POST',body:new URLSearchParams(new FormData(f))});const j=await r.json()
out.textContent=j.error?j.error:'Sent. Transaction '+j.txid}catch{out.textContent='Request failed'}b.disabled=false}
</script></main></body></html>"#;

#[cfg(test)]
mod tests {
    use super::rate_key;

    #[test]
    fn ipv6_hosts_share_their_64() {
        let key = |s: &str| rate_key(s.parse().unwrap()).to_string();
        assert_eq!(key("2001:db8:1:2:aaaa::1"), key("2001:db8:1:2:ffff::9"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
        assert_eq!(key("::ffff:192.0.2.7"), "192.0.2.7");
        assert_eq!(key("192.0.2.7"), "192.0.2.7");
    }
}
