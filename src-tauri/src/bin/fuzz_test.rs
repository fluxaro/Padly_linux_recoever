//! 60-second fuzz test for the Padly protocol decoder, StreamDeframer, and crypto open.
//! Verifies that malformed, corrupted, or completely random input never causes panics.

use padly_lib::protocol::codec::Message;
use padly_lib::protocol::crypto::open_handshake;
use padly_lib::protocol::framing::StreamDeframer;
use rand::rngs::StdRng;
use rand::{Rng, RngCore, SeedableRng};
use std::time::{Duration, Instant};

fn main() {
    println!("=== Starting 60-second Decoder & Deframer Fuzz Test ===");

    let mut rng = StdRng::seed_from_u64(0x1337BEEF);
    let start = Instant::now();
    let fuzz_duration = Duration::from_secs(60);

    let mut iterations = 0u64;
    let mut deframer_chunks = 0u64;
    let mut messages_attempted = 0u64;
    let mut handshake_opens = 0u64;

    let mut deframer = StreamDeframer::new();
    let dummy_key = [0x55u8; 32];

    let mut last_report = Instant::now();

    while start.elapsed() < fuzz_duration {
        iterations += 1;

        // 1. Fuzz Message::decode with completely random bytes (0 to 2048 bytes)
        let len = rng.gen_range(0..=2048);
        let mut buf = vec![0u8; len];
        rng.fill_bytes(&mut buf);
        let _ = Message::decode(&buf);
        messages_attempted += 1;

        // 2. Fuzz Message::decode with structured headers followed by garbage
        let mut structured_buf = vec![0u8; rng.gen_range(2..=64)];
        rng.fill_bytes(&mut structured_buf);
        structured_buf[0] = 1; // valid version
        structured_buf[1] = rng.gen_range(0..=0x50); // arbitrary message type
        let _ = Message::decode(&structured_buf);
        messages_attempted += 1;

        // 3. Fuzz StreamDeframer with random chunks (0 to 4096 bytes)
        let chunk_len = rng.gen_range(0..=4096);
        let mut chunk = vec![0u8; chunk_len];
        rng.fill_bytes(&mut chunk);
        deframer.feed(&chunk);
        loop {
            match deframer.next_frame() {
                Ok(Some(_)) => {}
                Ok(None) => {
                    if deframer.buffer_len() > padly_lib::protocol::framing::MAX_FRAME_LENGTH * 2 {
                        deframer = StreamDeframer::new();
                    }
                    break;
                }
                Err(_) => {
                    // Framing error -> transport disconnects and discards deframer
                    deframer = StreamDeframer::new();
                    break;
                }
            }
        }
        deframer_chunks += 1;

        // 4. Fuzz open_handshake
        let mut handshake_buf = vec![0u8; rng.gen_range(0..=512)];
        rng.fill_bytes(&mut handshake_buf);
        if !handshake_buf.is_empty() {
            handshake_buf[0] = 0x01; // valid wire byte
        }
        let _ = open_handshake(&dummy_key, &handshake_buf);
        handshake_opens += 1;

        if last_report.elapsed() >= Duration::from_secs(10) {
            println!(
                "[{:>2}s / 60s] Iterations: {:>8} | Decodes: {:>8} | Deframer chunks: {:>8} | Handshakes: {:>8}",
                start.elapsed().as_secs(),
                iterations,
                messages_attempted,
                deframer_chunks,
                handshake_opens
            );
            last_report = Instant::now();
        }
    }

    println!("=== Fuzz Test Completed Successfully! ===");
    println!("Total iterations: {iterations}");
    println!("Total Message::decode attempts: {messages_attempted}");
    println!("Total StreamDeframer chunks processed: {deframer_chunks}");
    println!("Total open_handshake calls: {handshake_opens}");
    println!("Zero panics encountered in 60 seconds of fuzzing.");
}
