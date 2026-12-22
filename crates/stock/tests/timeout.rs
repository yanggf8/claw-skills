#![cfg(target_os = "linux")]

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// A listener that never accepts, with its queue already full: the kernel
/// drops the next SYN, so a further connect hangs instead of being refused.
/// An unrouted address is not enough, because a gateway may answer
/// "unreachable" within seconds and the bound is then never exercised.
fn hanging_upstream() -> (SocketAddr, TcpListener, Vec<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mut held = Vec::new();
    for _ in 0..5000 {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
            Ok(s) => held.push(s),
            Err(e) => {
                assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
                return (addr, listener, held);
            }
        }
    }
    panic!("the listen queue never filled");
}

#[test]
fn a_hanging_connect_is_bounded_by_the_fetch_timeout() {
    // Not a stock rule so much as a check that a skill's fetch goes through
    // claw_core::http::agent. Building a ureq agent by hand leaves the connect
    // phase on ureq's own 30-second default however short the stated timeout
    // is. tools/lint-http.sh keeps the other crates honest; this measures that
    // the wrapper actually does what it claims.
    //
    // Costs ~15s, the crate's own budget, because there is no seam to shorten
    // it. The static check cannot see composition and the claw-core unit test
    // cannot see this crate, so something has to pay.
    let (addr, _listener, _held) = hanging_upstream();
    let started = Instant::now();
    let out = stock::sources::fetch_twse(Some(&format!("http://{addr}")), "tse_t00.tw");
    let took = started.elapsed();
    assert!(out.is_err());
    assert!(
        took > Duration::from_secs(10),
        "the connect did not hang ({took:?}), so nothing was measured"
    );
    assert!(
        took < Duration::from_secs(20),
        "a 15s budget took {took:?}; the connect phase is unbounded again"
    );
}
