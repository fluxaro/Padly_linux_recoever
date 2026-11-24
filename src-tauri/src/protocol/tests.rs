#[allow(clippy::module_inception)]
#[cfg(test)]
mod tests {
    use crate::protocol::*;
    use std::path::Path;

    #[test]
    fn test_round_trip_every_message() {
        // 1. STATE
        let state = Message::State(StateMessage {
            header: Header::new(TYPE_STATE, 42, 1337000),
            buttons: buttons::A | buttons::X | buttons::UP,
            lx: 1000,
            ly: -2000,
            rx: 32767,
            ry: -32768,
            lt: 128,
            rt: 255,
            flags: 0,
        });
        let enc_state = state.encode();
        let dec_state = Message::decode(&enc_state).expect("decode STATE");
        assert_eq!(dec_state, state);

        // 2. PING
        let ping = Message::Ping(PingMessage {
            header: Header::new(TYPE_PING, 55, 123456),
        });
        let enc_ping = ping.encode();
        let dec_ping = Message::decode(&enc_ping).expect("decode PING");
        assert_eq!(dec_ping, ping);

        // 3. PONG
        let pong = Message::Pong(PongMessage {
            header: Header::new(TYPE_PONG, 56, 123500),
            echoed_seq: 55,
            echoed_ts: 123456,
        });
        let enc_pong = pong.encode();
        let dec_pong = Message::decode(&enc_pong).expect("decode PONG");
        assert_eq!(dec_pong, pong);

        // 4. HELLO
        let hello = Message::Hello(HelloMessage {
            header: Header::new(TYPE_HELLO, 1, 100),
            phone_salt: [1, 2, 3, 4, 5, 6, 7, 8],
            name: "Pixel-Gamepad".to_string(),
        });
        let enc_hello = hello.encode();
        let dec_hello = Message::decode(&enc_hello).expect("decode HELLO");
        assert_eq!(dec_hello, hello);

        // 5. HELLO_ACK
        let hello_ack = Message::HelloAck(HelloAckMessage {
            header: Header::new(TYPE_HELLO_ACK, 1, 110),
            pc_salt: [8, 7, 6, 5, 4, 3, 2, 1],
            accepted: 1,
            target: 0,
            pc_name: "Gaming-Rig-PC".to_string(),
        });
        let enc_hello_ack = hello_ack.encode();
        let dec_hello_ack = Message::decode(&enc_hello_ack).expect("decode HELLO_ACK");
        assert_eq!(dec_hello_ack, hello_ack);

        // 6. RUMBLE
        let rumble = Message::Rumble(RumbleMessage {
            header: Header::new(TYPE_RUMBLE, 200, 500000),
            strong: 200,
            weak: 50,
            duration_ms: 150,
        });
        let enc_rumble = rumble.encode();
        let dec_rumble = Message::decode(&enc_rumble).expect("decode RUMBLE");
        assert_eq!(dec_rumble, rumble);

        // 7. BYE
        let bye = Message::Bye(ByeMessage {
            header: Header::new(TYPE_BYE, 999, 9999999),
        });
        let enc_bye = bye.encode();
        let dec_bye = Message::decode(&enc_bye).expect("decode BYE");
        assert_eq!(dec_bye, bye);

        // 8. MOUSE (v1.1)
        let mouse = Message::Mouse(MouseMessage {
            header: Header::new(TYPE_MOUSE, 10, 500000),
            dx: 25,
            dy: -40,
            wheel: 1,
            hwheel: -1,
            mbuttons: mouse_buttons::LEFT | mouse_buttons::MIDDLE,
        });
        let enc_mouse = mouse.encode();
        let dec_mouse = Message::decode(&enc_mouse).expect("decode MOUSE");
        assert_eq!(dec_mouse, mouse);

        // 9. KEYS (v1.1)
        let keys = Message::Keys(KeysMessage {
            header: Header::new(TYPE_KEYS, 11, 500100),
            modifiers: key_modifiers::LCTRL | key_modifiers::LALT,
            reserved: 0,
            keys: [0x2b, 0x04, 0, 0, 0, 0],
        });
        let enc_keys = keys.encode();
        let dec_keys = Message::decode(&enc_keys).expect("decode KEYS");
        assert_eq!(dec_keys, keys);

        // 10. TEXT (v1.1)
        let text = Message::Text(TextMessage {
            header: Header::new(TYPE_TEXT, 13, 500300),
            text: "Padly".to_string(),
        });
        let enc_text = text.encode();
        let dec_text = Message::decode(&enc_text).expect("decode TEXT");
        assert_eq!(dec_text, text);

        // 11. SYSTEM (v1.1)
        let system = Message::System(SystemMessage {
            header: Header::new(TYPE_SYSTEM, 14, 500400),
            action: system_actions::SET_VOLUME,
            value: 75,
        });
        let enc_system = system.encode();
        let dec_system = Message::decode(&enc_system).expect("decode SYSTEM");
        assert_eq!(dec_system, system);

        // 12. PC_INFO (v1.1)
        let pc_info = Message::PcInfo(PcInfoMessage {
            header: Header::new(TYPE_PC_INFO, 15, 500500),
            volume: 85,
            muted: 0,
            target: 1,
            reserved: 0,
        });
        let enc_pc_info = pc_info.encode();
        let dec_pc_info = Message::decode(&enc_pc_info).expect("decode PC_INFO");
        assert_eq!(dec_pc_info, pc_info);

        // 13. UNKNOWN type
        let unknown = Message::Unknown(UnknownMessage {
            header: Header::new(0x7e, 16, 500600),
            raw_type: 0x7e,
            payload: vec![0xaa, 0xbb, 0xcc],
        });
        let enc_unknown = unknown.encode();
        let dec_unknown = Message::decode(&enc_unknown).expect("decode UNKNOWN");
        assert_eq!(dec_unknown, unknown);
    }

    #[test]
    fn test_codec_errors() {
        // Wrong version != 1
        let bad_ver = vec![0x02, TYPE_PING, 0, 0, 0, 0, 0, 0];
        assert!(matches!(
            Message::decode(&bad_ver),
            Err(CodecError::UnsupportedVersion(2))
        ));

        // Packet too short (< 8 bytes)
        assert!(matches!(
            Message::decode(&[0x01, TYPE_PING]),
            Err(CodecError::TooShort { .. })
        ));

        // Wrong length for STATE (expected 24, got 23)
        let mut short_state = vec![0u8; 23];
        short_state[0] = 0x01;
        short_state[1] = TYPE_STATE;
        assert!(matches!(
            Message::decode(&short_state),
            Err(CodecError::InvalidLength {
                msg_type: TYPE_STATE,
                expected: 24,
                actual: 23
            })
        ));

        // Oversize TEXT (> 200 bytes)
        let mut oversize_text = vec![0x01, TYPE_TEXT, 0, 0, 0, 0, 0, 0, 201];
        oversize_text.extend(vec![b'a'; 201]);
        assert!(matches!(
            Message::decode(&oversize_text),
            Err(CodecError::OversizeText(201))
        ));
    }

    #[test]
    fn test_crypto_handshake_roundtrip() {
        let key = [0x42u8; 32];
        let plaintext = b"Hello Handshake payload!";

        let sealed = seal_handshake(&key, plaintext).expect("seal handshake");
        assert_eq!(sealed[0], 0x01);
        assert_eq!(sealed.len(), 1 + 12 + plaintext.len() + 16);

        let opened = open_handshake(&key, &sealed).expect("open handshake");
        assert_eq!(opened, plaintext);
    }

    #[test]
    fn test_crypto_tampered_ciphertext_and_header_rejected() {
        let key = [0x42u8; 32];
        let plaintext = b"Tamper test message";
        let sealed = seal_handshake(&key, plaintext).expect("seal");

        // Tamper ciphertext
        let mut tampered_cipher = sealed.clone();
        let last_idx = tampered_cipher.len() - 1;
        tampered_cipher[last_idx] ^= 0x01;
        assert!(matches!(
            open_handshake(&key, &tampered_cipher),
            Err(CryptoError::DecryptionFailed)
        ));

        // Tamper header marker
        let mut tampered_header = sealed.clone();
        tampered_header[0] = 0x02; // wrong marker
        assert!(matches!(
            open_handshake(&key, &tampered_header),
            Err(CryptoError::InvalidMarker(0x02))
        ));
    }

    #[test]
    fn test_crypto_wrong_key_rejected() {
        let key1 = [0x11u8; 32];
        let key2 = [0x22u8; 32];
        let plaintext = b"Confidential handshake";

        let sealed = seal_handshake(&key1, plaintext).expect("seal with key1");
        assert!(matches!(
            open_handshake(&key2, &sealed),
            Err(CryptoError::DecryptionFailed)
        ));
    }

    #[test]
    fn test_crypto_hkdf_test_vector() {
        let pairing_key = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b,
            0x1c, 0x1d, 0x1e, 0x1f,
        ];
        let phone_salt = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08];
        let pc_salt = [0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10];

        let session_key = derive_session_key(&pairing_key, &phone_salt, &pc_salt);
        let expected_hex = "81e34750bd9672319e2ea8e16f4a5e6c7c2498e24c78441ac8447ee91d76aee2";
        let actual_hex: String = session_key.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(actual_hex, expected_hex);
    }

    #[test]
    fn test_crypto_session_replayed_counter_rejected() {
        let key = [0x77u8; 32];

        // Simulate a frame from phone to PC with counter 5:
        // Wire format: 0x02 | counter u32 LE | ciphertext+tag
        // Nonce: 0, 0, 0, 0 | counter u32 LE | 0, 0, 0, 0
        let phone_frame_counter_5 = {
            let counter = 5u32;
            let counter_bytes = counter.to_le_bytes();
            let mut nonce = [0u8; 12];
            nonce[0] = 0; // phone->PC
            nonce[4..8].copy_from_slice(&counter_bytes);

            let mut aad = [0u8; 5];
            aad[0] = 0x02;
            aad[1..5].copy_from_slice(&counter_bytes);

            use chacha20poly1305::{
                aead::{Aead, KeyInit, Payload},
                ChaCha20Poly1305, Key, Nonce,
            };
            let cipher = ChaCha20Poly1305::new(&Key::from(key));
            let ct = cipher
                .encrypt(
                    &Nonce::from(nonce),
                    Payload {
                        msg: b"Phone state 5",
                        aad: &aad,
                    },
                )
                .unwrap();
            let mut wire = Vec::new();
            wire.extend_from_slice(&aad);
            wire.extend_from_slice(&ct);
            wire
        };

        let mut receiver = SessionCipher::new(key);
        // First frame (counter 5) should succeed
        let res = receiver.open(&phone_frame_counter_5);
        assert_eq!(res, Some(b"Phone state 5".to_vec()));
        assert_eq!(receiver.last_recv_counter(), Some(5));

        // Replay of counter 5 MUST be rejected
        let replay = receiver.open(&phone_frame_counter_5);
        assert_eq!(replay, None);
        assert_eq!(receiver.last_recv_counter(), Some(5));

        // Older frame (counter 4) MUST also be rejected
        let phone_frame_counter_4 = {
            let counter = 4u32;
            let counter_bytes = counter.to_le_bytes();
            let mut nonce = [0u8; 12];
            nonce[0] = 0;
            nonce[4..8].copy_from_slice(&counter_bytes);
            let mut aad = [0u8; 5];
            aad[0] = 0x02;
            aad[1..5].copy_from_slice(&counter_bytes);
            use chacha20poly1305::{
                aead::{Aead, KeyInit, Payload},
                ChaCha20Poly1305, Key, Nonce,
            };
            let cipher = ChaCha20Poly1305::new(&Key::from(key));
            let ct = cipher
                .encrypt(
                    &Nonce::from(nonce),
                    Payload {
                        msg: b"Old",
                        aad: &aad,
                    },
                )
                .unwrap();
            let mut wire = Vec::new();
            wire.extend_from_slice(&aad);
            wire.extend_from_slice(&ct);
            wire
        };
        assert_eq!(receiver.open(&phone_frame_counter_4), None);
        assert_eq!(receiver.last_recv_counter(), Some(5));
    }

    #[test]
    fn test_deframer_fragmentation_and_coalescing() {
        let mut deframer = StreamDeframer::new();

        let frame1 = b"Frame number one";
        let frame2 = b"Frame number two is longer";

        let mut wire1 = Vec::new();
        wire1.extend_from_slice(&(frame1.len() as u16).to_le_bytes());
        wire1.extend_from_slice(frame1);

        let mut wire2 = Vec::new();
        wire2.extend_from_slice(&(frame2.len() as u16).to_le_bytes());
        wire2.extend_from_slice(frame2);

        // 1. Fragmentation: feed wire1 byte by byte
        for (i, byte) in wire1.iter().enumerate() {
            deframer.feed(&[*byte]);
            if i + 1 < wire1.len() {
                assert_eq!(deframer.next_frame().unwrap(), None);
            } else {
                assert_eq!(deframer.next_frame().unwrap(), Some(frame1.to_vec()));
            }
        }

        // 2. Coalescing: feed wire1 and wire2 in a single chunk
        let mut coalesced = Vec::new();
        coalesced.extend_from_slice(&wire1);
        coalesced.extend_from_slice(&wire2);
        deframer.feed(&coalesced);

        assert_eq!(deframer.next_frame().unwrap(), Some(frame1.to_vec()));
        assert_eq!(deframer.next_frame().unwrap(), Some(frame2.to_vec()));
        assert_eq!(deframer.next_frame().unwrap(), None);

        // 3. Length 0 error
        deframer.feed(&[0x00, 0x00]);
        assert_eq!(deframer.next_frame(), Err(FramingError::ZeroLength));

        // 4. Length > 1500 error
        let mut big = StreamDeframer::new();
        big.feed(&1501u16.to_le_bytes());
        assert_eq!(big.next_frame(), Err(FramingError::FrameTooLarge(1501)));
    }

    #[test]
    fn test_phone_app_test_vectors_directory_check() {
        let vector_path = Path::new("tests/vectors");
        if !vector_path.exists() {
            eprintln!("NOTICE: tests/vectors directory does not exist.");
        }
    }
}
