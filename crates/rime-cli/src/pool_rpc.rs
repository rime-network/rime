//! Minimal JSON-RPC 2.0 server for mining pools (`getblocktemplate`, `submitblock`, `getblockchaininfo`,
//! `getblockhash`, `getblock`, `validateaddress`).
//! Runs against a local running `rime node` over the authenticated loopback RPC.
use crate::http::{self, Request, Response, escape};
use crate::net::Msg;
use crate::store::running_node;
use crate::{NET, Res, node};
use rime_chain::block::Block;
use rime_chain::pow::Target;
use rime_core::address;
use rime_core::hash::H48;
use std::net::SocketAddr;
use std::thread;
use std::time::{Duration, Instant};

/// Byte offset of the 8-byte little-endian `nonce` inside `Header::encode()` (268 bytes).
const NONCE_OFFSET: usize = 68;
/// Allow up to 8 MiB JSON-RPC payloads so full hex-encoded blocks fit comfortably.
const MAX_RPC_BODY: usize = 8 << 20;
/// Maximum wait time for a BIP-22 `getblocktemplate` longpoll request before returning.
const LONGPOLL_TIMEOUT: Duration = Duration::from_secs(30);
/// Poll interval against the local node loopback socket while waiting for a new tip.
const LONGPOLL_INTERVAL: Duration = Duration::from_millis(250);

const USAGE: &str = "usage: rime pool-rpc --payout <address> [--listen 127.0.0.1:8332] [--token <secret> | --token-file <path>]

JSON-RPC 2.0 methods on POST /:
  getblockchaininfo              chain height, tip, difficulty, peers, supply
  getblocktemplate [addr|obj]    unsolved template, RandomX pow_key, target, header_hex, block_hex, longpollid
  submitblock <block_hex>        validate and broadcast a solved block
  getblockhash <height>          main-chain block hash at height (for confirmation / orphan checks)
  getblock <hash>                main-chain block metadata, confirmations, and txids (-5 if orphaned/unknown)
  validateaddress <address>      validate Bech32m address against the active network prefix";

pub fn run(args: &[&str]) -> Res {
    let mut payout: Option<H48> = None;
    let mut listen: SocketAddr = "127.0.0.1:8332".parse().expect("valid loopback addr");
    let mut token: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--payout" if i + 1 < args.len() => {
                payout = Some(parse_payout(args[i + 1])?);
                i += 2;
            }
            "--listen" if i + 1 < args.len() => {
                listen = args[i + 1].parse().map_err(|e| format!("bad --listen address: {e}"))?;
                i += 2;
            }
            "--token" if i + 1 < args.len() => {
                token = Some(args[i + 1].to_string());
                i += 2;
            }
            "--token-file" if i + 1 < args.len() => {
                let raw = std::fs::read_to_string(args[i + 1])
                    .map_err(|e| format!("failed to read --token-file {}: {e}", args[i + 1]))?;
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() {
                    return Err(format!("--token-file {} is empty", args[i + 1]).into());
                }
                token = Some(trimmed);
                i += 2;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}\n{USAGE}").into()),
        }
    }
    let default_payout = payout.ok_or_else(|| format!("missing --payout <address>\n{USAGE}"))?;
    if !listen.ip().is_loopback() && token.is_none() {
        return Err("refusing to bind pool-rpc to a non-loopback address without --token or --token-file".into());
    }
    println!("rime pool-rpc ({}) listening on http://{listen}/", NET.name);
    http::serve_with_limit(listen, MAX_RPC_BODY, move |req| handle(req, default_payout, token.as_deref()))
}

fn parse_payout(addr: &str) -> Result<H48, String> {
    let (v, root) = address::decode(NET.hrp, addr)
        .ok_or_else(|| format!("invalid {} payout address", NET.hrp))?;
    if v != rime_core::tx::POLICY_V0 {
        return Err(format!("unsupported policy version {v}"));
    }
    Ok(root)
}

fn handle(req: &Request, default_payout: H48, token: Option<&str>) -> Response {
    if req.method != "POST" || req.path != "/" {
        return Response::error(404, "POST JSON-RPC 2.0 requests to /");
    }
    if let Some(secret) = token {
        let auth = req.headers.get("authorization").map(String::as_str).unwrap_or("");
        let expected = format!("Bearer {secret}");
        if auth != expected {
            return Response::error(401, "unauthorized");
        }
    }
    let body = match std::str::from_utf8(&req.body) {
        Ok(s) => s,
        Err(_) => return rpc_err("null", -32700, "invalid UTF-8 body"),
    };
    let Some(call) = parse_rpc(body) else {
        return rpc_err("null", -32700, "malformed JSON-RPC request");
    };
    if call.method == "validateaddress" {
        let Some(addr) = call.params.first() else {
            return rpc_err(&call.id, -32602, "validateaddress requires [address]");
        };
        let res = match address::decode(NET.hrp, addr) {
            Some((v, _)) if v == rime_core::tx::POLICY_V0 => format!(
                "{{\"isvalid\":true,\"address\":\"{}\",\"network\":\"{}\",\"hrp\":\"{}\",\"policy_version\":{}}}",
                escape(addr),
                escape(NET.name),
                escape(NET.hrp),
                v
            ),
            _ => format!("{{\"isvalid\":false,\"address\":\"{}\"}}", escape(addr)),
        };
        return rpc_ok(&call.id, &res);
    }
    let Some(n) = running_node() else {
        return rpc_err(&call.id, -32000, "local rime node is not running");
    };
    match call.method.as_str() {
        "getblockchaininfo" => match node::call(n, &Msg::GetStatus) {
            Ok(Msg::Status(s)) => {
                let res = format!(
                    "{{\"chain\":\"{}\",\"blocks\":{},\"bestblockhash\":\"{}\",\"difficulty\":{},\"peers\":{},\"mempool_txs\":{},\"supply\":{}}}",
                    escape(NET.name), s.height, hex(&s.tip), s.next_work, s.peers, s.pending, s.supply
                );
                rpc_ok(&call.id, &res)
            }
            Ok(_) => rpc_err(&call.id, -32000, "unexpected node response"),
            Err(e) => rpc_err(&call.id, -32000, &e.to_string()),
        },
        "getblocktemplate" => {
            let payout_str = call.payout_override.as_deref().or_else(|| call.params.first().map(String::as_str));
            let payout = match payout_str {
                Some(addr) if !addr.is_empty() => match parse_payout(addr) {
                    Ok(p) => p,
                    Err(e) => return rpc_err(&call.id, -32602, &e),
                },
                _ => default_payout,
            };
            let longpoll = call
                .longpollid
                .as_deref()
                .or_else(|| call.params.get(1).map(String::as_str))
                .filter(|s| !s.is_empty());
            if let Some(lp) = longpoll {
                let deadline = Instant::now() + LONGPOLL_TIMEOUT;
                while Instant::now() < deadline {
                    match node::call(n, &Msg::GetStatus) {
                        Ok(Msg::Status(s)) if hex(&s.tip) != lp => break,
                        Ok(Msg::Status(_)) => thread::sleep(LONGPOLL_INTERVAL),
                        _ => break,
                    }
                }
            }
            match node::call(n, &Msg::GetTemplate(payout)) {
                Ok(Msg::Template { block, pow_key }) => {
                    let header_bytes = block.header.encode();
                    let block_bytes = block.encode();
                    let target_hex = compact_target_be_hex(block.header.target);
                    let diff = Target(block.header.target).work();
                    let cb_val = block.txs.first().and_then(|t| t.tx.outputs.first()).map_or(0, |o| o.value);
                    let prev_hex = hex(&block.header.prev_id);
                    let res = format!(
                        "{{\"height\":{},\"previousblockhash\":\"{}\",\"longpollid\":\"{}\",\"version\":{},\"curtime\":{},\"bits\":\"{:08x}\",\"target\":\"{}\",\"difficulty\":{},\"pow_key\":\"{}\",\"nonce_offset\":{},\"header_hex\":\"{}\",\"block_hex\":\"{}\",\"coinbasevalue\":{},\"tx_count\":{}}}",
                        block.header.height,
                        prev_hex,
                        prev_hex,
                        block.header.version,
                        block.header.time,
                        block.header.target,
                        target_hex,
                        diff,
                        hex(&pow_key),
                        NONCE_OFFSET,
                        hex(&header_bytes),
                        hex(&block_bytes),
                        cb_val,
                        block.txs.len(),
                    );
                    rpc_ok(&call.id, &res)
                }
                Ok(_) => rpc_err(&call.id, -32000, "unexpected node response"),
                Err(e) => rpc_err(&call.id, -32000, &e.to_string()),
            }
        }
        "submitblock" => {
            let Some(hex_str) = call.params.first() else {
                return rpc_err(&call.id, -32602, "submitblock requires [block_hex]");
            };
            let Ok(raw) = decode_hex(hex_str) else {
                return rpc_err(&call.id, -32602, "invalid hex in block_hex");
            };
            let Ok(block) = Block::decode(&raw) else {
                return rpc_err(&call.id, -32602, "failed to decode block");
            };
            match node::call(n, &Msg::SubmitBlock(block)) {
                Ok(Msg::Done(e)) if e.is_empty() => rpc_ok(&call.id, "null"),
                Ok(Msg::Done(e)) => rpc_err(&call.id, -25, &e),
                Ok(_) => rpc_err(&call.id, -32000, "unexpected node response"),
                Err(e) => rpc_err(&call.id, -32000, &e.to_string()),
            }
        }
        "getblockhash" => {
            let Some(h_str) = call.params.first() else {
                return rpc_err(&call.id, -32602, "getblockhash requires [height]");
            };
            let Ok(height) = h_str.parse::<u32>() else {
                return rpc_err(&call.id, -32602, "invalid block height");
            };
            match node::call(n, &Msg::GetBlockRange { from: height, count: 1 }) {
                Ok(Msg::Blocks(bs)) => match bs.first() {
                    Some(b) if b.header.height == height => rpc_ok(&call.id, &format!("\"{}\"", hex(&b.header.id()))),
                    _ => rpc_err(&call.id, -8, "block height out of range"),
                },
                Ok(_) => rpc_err(&call.id, -32000, "unexpected node response"),
                Err(e) => rpc_err(&call.id, -32000, &e.to_string()),
            }
        }
        "getblock" => {
            let Some(hash_str) = call.params.first() else {
                return rpc_err(&call.id, -32602, "getblock requires [block_hash]");
            };
            let Ok(raw) = decode_hex(hash_str) else {
                return rpc_err(&call.id, -32602, "invalid hex in block_hash");
            };
            let Ok(id): Result<H48, _> = raw.try_into() else {
                return rpc_err(&call.id, -32602, "block_hash must be 48 bytes (96 hex chars)");
            };
            match node::call(n, &Msg::GetBlockByHash(id)) {
                Ok(Msg::BlockFound { confirmations, block: Some(b) }) => {
                    let size = b.encode().len();
                    let diff = Target(b.header.target).work();
                    let cb_val = b.txs.first().and_then(|t| t.tx.outputs.first()).map_or(0, |o| o.value);
                    let txids: Vec<String> = b.txs.iter().map(|t| format!("\"{}\"", hex(&t.tx.txid()))).collect();
                    let res = format!(
                        "{{\"hash\":\"{}\",\"confirmations\":{},\"height\":{},\"version\":{},\"previousblockhash\":\"{}\",\"time\":{},\"bits\":\"{:08x}\",\"difficulty\":{},\"nonce\":{},\"size\":{},\"tx_count\":{},\"tx\":[{}],\"coinbasevalue\":{}}}",
                        hex(&b.header.id()),
                        confirmations,
                        b.header.height,
                        b.header.version,
                        hex(&b.header.prev_id),
                        b.header.time,
                        b.header.target,
                        diff,
                        b.header.nonce,
                        size,
                        b.txs.len(),
                        txids.join(","),
                        cb_val,
                    );
                    rpc_ok(&call.id, &res)
                }
                Ok(Msg::BlockFound { block: None, .. }) => rpc_err(&call.id, -5, "block not found"),
                Ok(_) => rpc_err(&call.id, -32000, "unexpected node response"),
                Err(e) => rpc_err(&call.id, -32000, &e.to_string()),
            }
        }
        _ => rpc_err(&call.id, -32601, "method not found"),
    }
}

fn rpc_ok(id: &str, result_json: &str) -> Response {
    Response::json(200, format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result_json},\"error\":null}}"))
}

fn rpc_err(id: &str, code: i32, msg: &str) -> Response {
    Response::json(
        200,
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":null,\"error\":{{\"code\":{code},\"message\":\"{}\"}}}}", escape(msg)),
    )
}

/// Expands compact `Target` bits into a 64-char big-endian hex string for pool software.
fn compact_target_be_hex(bits: u32) -> String {
    let e = (bits >> 24) as usize;
    let m = bits & 0xff_ffff;
    let mut le = [0u8; 32];
    if (3..=32).contains(&e) && m >= (1 << 16) {
        le[e - 3..e].copy_from_slice(&m.to_le_bytes()[..3]);
    }
    le.reverse();
    hex(&le)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn decode_hex(s: &str) -> Result<Vec<u8>, ()> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return Err(());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_nibble(bytes[i]).ok_or(())?;
        let lo = hex_nibble(bytes[i + 1]).ok_or(())?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct RpcCall {
    id: String,
    method: String,
    params: Vec<String>,
    longpollid: Option<String>,
    payout_override: Option<String>,
}

/// Minimal zero-dependency parser for JSON-RPC 2.0 objects (`method`, optional `id`, optional `params`).
fn parse_rpc(input: &str) -> Option<RpcCall> {
    let mut p = Parser::new(input);
    p.ws();
    p.expect(b'{')?;
    let mut id = "null".to_string();
    let mut method = None;
    let mut params = vec![];
    let mut longpollid = None;
    let mut payout_override = None;
    loop {
        p.ws();
        if p.peek() == Some(b'}') {
            p.bump();
            break;
        }
        let key = p.string()?;
        p.ws();
        p.expect(b':')?;
        p.ws();
        match key.as_str() {
            "method" => method = Some(p.string()?),
            "id" => id = p.raw_scalar()?,
            "params" => {
                let (arr, lp, addr) = p.param_array()?;
                params = arr;
                longpollid = lp;
                payout_override = addr;
            }
            _ => p.skip_value()?,
        }
        p.ws();
        match p.peek() {
            Some(b',') => {
                p.bump();
            }
            Some(b'}') => {
                p.bump();
                break;
            }
            _ => return None,
        }
    }
    Some(RpcCall { id, method: method?, params, longpollid, payout_override })
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Self {
        Self { b: s.as_bytes(), i: 0 }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn bump(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.i += 1;
        Some(c)
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.i += 1;
        }
    }
    fn expect(&mut self, c: u8) -> Option<()> {
        (self.bump() == Some(c)).then_some(())
    }
    fn string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while let Some(c) = self.bump() {
            match c {
                b'"' => return Some(out),
                b'\\' => match self.bump()? {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    _ => return None,
                },
                other => out.push(other as char),
            }
        }
        None
    }
    fn raw_scalar(&mut self) -> Option<String> {
        let start = self.i;
        if self.peek() == Some(b'"') {
            let s = self.string()?;
            return Some(format!("\"{}\"", escape(&s)));
        }
        while let Some(c) = self.peek() {
            if matches!(c, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                break;
            }
            self.i += 1;
        }
        let slice = std::str::from_utf8(&self.b[start..self.i]).ok()?;
        if slice.is_empty() { None } else { Some(slice.to_string()) }
    }
    fn param_array(&mut self) -> Option<(Vec<String>, Option<String>, Option<String>)> {
        self.expect(b'[')?;
        let mut out = vec![];
        let mut longpollid = None;
        let mut payout_override = None;
        loop {
            self.ws();
            if self.peek() == Some(b']') {
                self.bump();
                return Some((out, longpollid, payout_override));
            }
            if self.peek() == Some(b'{') {
                self.parse_param_object(&mut longpollid, &mut payout_override)?;
            } else if self.peek() == Some(b'"') {
                out.push(self.string()?);
            } else {
                out.push(self.raw_scalar()?);
            }
            self.ws();
            match self.peek() {
                Some(b',') => {
                    self.bump();
                }
                Some(b']') => {
                    self.bump();
                    return Some((out, longpollid, payout_override));
                }
                _ => return None,
            }
        }
    }
    fn parse_param_object(&mut self, longpollid: &mut Option<String>, payout_override: &mut Option<String>) -> Option<()> {
        self.expect(b'{')?;
        loop {
            self.ws();
            if self.peek() == Some(b'}') {
                self.bump();
                return Some(());
            }
            let key = self.string()?;
            self.ws();
            self.expect(b':')?;
            self.ws();
            match key.as_str() {
                "longpollid" if self.peek() == Some(b'"') => *longpollid = Some(self.string()?),
                "address" | "payout" if self.peek() == Some(b'"') => *payout_override = Some(self.string()?),
                _ => self.skip_value()?,
            }
            self.ws();
            match self.peek() {
                Some(b',') => {
                    self.bump();
                }
                Some(b'}') => {
                    self.bump();
                    return Some(());
                }
                _ => return None,
            }
        }
    }
    fn skip_value(&mut self) -> Option<()> {
        self.ws();
        match self.peek()? {
            b'"' => {
                self.string()?;
                Some(())
            }
            b'{' => {
                self.bump();
                loop {
                    self.ws();
                    if self.peek() == Some(b'}') {
                        self.bump();
                        return Some(());
                    }
                    self.string()?;
                    self.ws();
                    self.expect(b':')?;
                    self.skip_value()?;
                    self.ws();
                    if self.peek() == Some(b',') {
                        self.bump();
                    } else if self.peek() == Some(b'}') {
                        self.bump();
                        return Some(());
                    } else {
                        return None;
                    }
                }
            }
            b'[' => {
                self.bump();
                loop {
                    self.ws();
                    if self.peek() == Some(b']') {
                        self.bump();
                        return Some(());
                    }
                    self.skip_value()?;
                    self.ws();
                    if self.peek() == Some(b',') {
                        self.bump();
                    } else if self.peek() == Some(b']') {
                        self.bump();
                        return Some(());
                    } else {
                        return None;
                    }
                }
            }
            _ => {
                self.raw_scalar()?;
                Some(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_chain::block::Header;

    #[test]
    fn parses_standard_json_rpc_calls() {
        let c = parse_rpc(r#"{"jsonrpc":"2.0","id":1,"method":"getblocktemplate","params":["trime1abc"]}"#).unwrap();
        assert_eq!(c, RpcCall { id: "1".into(), method: "getblocktemplate".into(), params: vec!["trime1abc".into()], longpollid: None, payout_override: None });

        let c2 = parse_rpc(r#"{"id":"req-9","method":"getblockchaininfo"}"#).unwrap();
        assert_eq!(c2, RpcCall { id: "\"req-9\"".into(), method: "getblockchaininfo".into(), params: vec![], longpollid: None, payout_override: None });

        let c3 = parse_rpc(r#"{"jsonrpc":"2.0","id":7,"method":"getblockhash","params":[4862]}"#).unwrap();
        assert_eq!(c3, RpcCall { id: "7".into(), method: "getblockhash".into(), params: vec!["4862".into()], longpollid: None, payout_override: None });

        let c4 = parse_rpc(r#"{"jsonrpc":"2.0","id":8,"method":"getblocktemplate","params":[{"longpollid":"deadbeef","address":"trime1xyz","rules":["segwit"]}]}"#).unwrap();
        assert_eq!(c4.longpollid.as_deref(), Some("deadbeef"));
        assert_eq!(c4.payout_override.as_deref(), Some("trime1xyz"));
    }

    #[test]
    fn validateaddress_checks_network_prefix_and_checksum() {
        let valid = address::encode(NET.hrp, rime_core::tx::POLICY_V0, &[0x2a; 48]);
        let req = Request {
            method: "POST".into(),
            path: "/".into(),
            headers: std::collections::HashMap::new(),
            fields: std::collections::HashMap::new(),
            body: format!(r#"{{"jsonrpc":"2.0","id":1,"method":"validateaddress","params":["{valid}"]}}"#).into_bytes(),
            peer: "127.0.0.1".parse().unwrap(),
        };
        let resp = handle(&req, [0u8; 48], None);
        let body = String::from_utf8(resp.body).unwrap();
        assert!(body.contains(r#""isvalid":true"#), "got {body}");

        let bad_req = Request {
            method: "POST".into(),
            path: "/".into(),
            headers: std::collections::HashMap::new(),
            fields: std::collections::HashMap::new(),
            body: br#"{"jsonrpc":"2.0","id":2,"method":"validateaddress","params":["not_an_address"]}"#.to_vec(),
            peer: "127.0.0.1".parse().unwrap(),
        };
        let bad_resp = handle(&bad_req, [0u8; 48], None);
        let bad_body = String::from_utf8(bad_resp.body).unwrap();
        assert!(bad_body.contains(r#""isvalid":false"#), "got {bad_body}");
    }

    #[test]
    fn nonce_offset_matches_header_encoding() {
        let h = Header {
            version: 1,
            height: 42,
            prev_id: [0x11; 48],
            time: 1_700_000_000,
            target: 0x2000_ffff,
            nonce: 0x0102_0304_0506_0708,
            tx_root: [0x22; 48],
            witness_root: [0x33; 48],
            hist_root: [0x44; 48],
            aux_root: [0x55; 48],
        };
        let enc = h.encode();
        assert_eq!(&enc[NONCE_OFFSET..NONCE_OFFSET + 8], &h.nonce.to_le_bytes());
    }

    #[test]
    fn compact_target_unpacks_big_endian() {
        let hex_t = compact_target_be_hex(0x2001_ffff);
        assert_eq!(hex_t.len(), 64);
        assert!(hex_t.starts_with("01ffff00"));
    }
}
