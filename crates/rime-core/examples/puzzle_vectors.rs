//! Prints F0 puzzle test vectors as JSON for independent implementations.
use rime_core::puzzle::{Instance, encode_solution, normalize};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn main() {
    let mut cases = vec![];
    for (fill, n) in [(7u8, 8usize), (7, 1024), (3, 16_384)] {
        let seed = [fill; 48];
        let inst = Instance::generate(&seed, n);
        let reversed: Vec<u16> = (0..n as u16).rev().collect();
        let sol = encode_solution(&normalize(&reversed));
        let first: Vec<String> = inst.points.iter().take(4).map(|p| format!("[{},{}]", p.0, p.1)).collect();
        let last = inst.points.last().unwrap();
        cases.push(format!(
            "{{\"seed\":\"{}\",\"n\":{n},\"first_points\":[{}],\"last_point\":[{},{}],\"baseline\":{},\"reversed_tour_score\":{},\"reversed_tour_solution_prefix\":\"{}\"}}",
            hex(&seed), first.join(","), last.0, last.1, inst.baseline(), inst.score(&sol).unwrap(), hex(&sol[..8])
        ));
    }
    println!("[\n  {}\n]", cases.join(",\n  "));
}
