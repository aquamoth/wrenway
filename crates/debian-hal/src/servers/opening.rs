//! The opening of a connection (pure): the server's name in the first packets a device sends, by which a
//! server that holds many sites knows which one is asked for (the Server Name Indication, RFC 6066).
//!
//! It stands in the TLS ClientHello, unencrypted: over TCP, in the first records (RFC 8446); in QUIC, in
//! the Initial packets' CRYPTO frames, whose key anyone can make from the packet itself (RFC 9001, 5.2,
//! and RFC 9369 for version 2). Either is often longer than a packet, and the packets may come in any
//! order, so an [`Opening`] puts them together until the name is there. Nothing after the name is read.

use ring::{
    aead::{self, quic},
    hkdf,
};

/// The most of an opening the HAL puts together: a ClientHello with a post-quantum key is some 1,800 bytes.
const MOST: usize = 16 * 1024;

/// In how many pieces at most it lies about while one before them is missing, and how many packets are read
/// of a datagram: a browser's has one or two, and each costs two keys.
const MOST_PIECES: usize = 64;
const MOST_PACKETS: usize = 4;

/// The TLS record type and the handshake type of a ClientHello, and the extension that names the server.
const HANDSHAKE: u8 = 22;
const CLIENT_HELLO: u8 = 1;
const SERVER_NAME: u16 = 0;

/// What an opening says of the server's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// Its name, lowercase.
    Name(String),
    /// Nothing, and it won't: it is no opening the HAL can read, or one that names no server.
    Nothing,
    /// Nothing yet: the next packets may.
    NotYet,
}

/// The first packets a device sent of one connection, as far as they have been put together.
#[derive(Debug, Clone, Default)]
pub struct Opening {
    /// Over TCP: the sequence number of the first byte.
    first: Option<u32>,
    /// In QUIC: the connection ID the first packet went to, which the key is made from.
    connection_id: Vec<u8>,
    pieces: Pieces,
}

impl Opening {
    /// What the opening says once `payload`, a TCP segment's at `sequence`, is put to it.
    pub fn segment(&mut self, sequence: u32, payload: &[u8]) -> Said {
        if payload.is_empty() {
            return Said::NotYet;
        }
        let starts_a_record = payload.len() >= 2 && payload[..2] == [HANDSHAKE, 3];
        let first = match self.first {
            Some(first) => first,
            // The first bytes are a handshake record's, or it isn't TLS.
            None if starts_a_record => *self.first.insert(sequence),
            None => return Said::Nothing,
        };
        self.pieces.put(sequence.wrapping_sub(first) as usize, payload);
        let mut records = Bytes(self.pieces.whole());
        let mut hello = Vec::new();
        while let (Some(kind), Some(_version), Some(length)) = (records.u8(), records.take(2), records.u16()) {
            if kind != HANDSHAKE {
                break;
            }
            // The last one may not be whole yet.
            let there = usize::from(length).min(records.0.len());
            hello.extend(records.take(there).unwrap_or_default());
        }
        server_name(&hello)
    }

    /// What the opening says once `payload`, a UDP datagram's, is put to it.
    pub fn datagram(&mut self, payload: &[u8]) -> Said {
        let mut said = Said::Nothing;
        let mut rest = payload;
        // One datagram may hold several packets, each with its length but the last.
        for _ in 0..MOST_PACKETS {
            let Some((packet, after)) = LongPacket::read(rest) else { break };
            rest = after;
            if !packet.initial {
                continue;
            }
            if self.connection_id.is_empty() {
                self.connection_id = packet.connection_id.to_vec();
            }
            let frames = packet.open(&self.connection_id).or_else(|| {
                // The server asked for another try (Retry): the key is made from the new connection ID.
                let frames = packet.open(packet.connection_id)?;
                *self = Opening { connection_id: packet.connection_id.to_vec(), ..Opening::default() };
                Some(frames)
            });
            let Some(frames) = frames else { continue };
            for (offset, piece) in crypto_frames(&frames) {
                self.pieces.put(offset, piece);
            }
            said = server_name(self.pieces.whole());
        }
        said
    }
}

/// Bytes that come in pieces, in any order.
#[derive(Debug, Clone, Default)]
struct Pieces {
    whole: Vec<u8>,
    /// Those after a gap, each with its offset.
    waiting: Vec<(usize, Vec<u8>)>,
}

impl Pieces {
    fn put(&mut self, offset: usize, piece: &[u8]) {
        let held: usize = self.waiting.iter().map(|(_, piece)| piece.len()).sum();
        let waits = offset > self.whole.len();
        if offset + piece.len() > MOST || held + piece.len() > MOST || (waits && self.waiting.len() >= MOST_PIECES) {
            return;
        }
        self.waiting.push((offset, piece.to_vec()));
        while let Some(next) = self.waiting.iter().position(|(offset, _)| *offset <= self.whole.len()) {
            let (offset, piece) = self.waiting.swap_remove(next);
            self.whole.extend(piece.get(self.whole.len() - offset..).unwrap_or_default());
        }
    }

    /// What is there from the first byte up to the first gap.
    fn whole(&self) -> &[u8] {
        &self.whole
    }
}

/// A packet with a long header, QUIC's version 1 or 2: what opens a connection has one.
struct LongPacket<'a> {
    /// Whether it is an Initial packet: the others aren't read.
    initial: bool,
    version: &'static Version,
    connection_id: &'a [u8],
    /// The whole packet, and where its packet number starts, encrypted from there.
    packet: &'a [u8],
    number_at: usize,
}

/// What the two versions of QUIC differ in, for an Initial packet.
struct Version {
    number: u32,
    salt: [u8; 20],
    /// The packet type of an Initial packet, and of a Retry, which has no length.
    initial: u8,
    retry: u8,
    /// The labels of the key, the IV and the header protection's key.
    labels: [&'static [u8]; 3],
}

const VERSIONS: [Version; 2] = [
    Version {
        number: 1,
        salt: [
            0x38, 0x76, 0x2c, 0xf7, 0xf5, 0x59, 0x34, 0xb3, 0x4d, 0x17, 0x9a, 0xe6, 0xa4, 0xc8, 0x0c, 0xad, 0xcc, 0xbb,
            0x7f, 0x0a,
        ],
        initial: 0,
        retry: 3,
        labels: [b"quic key", b"quic iv", b"quic hp"],
    },
    Version {
        number: 0x6b33_43cf,
        salt: [
            0x0d, 0xed, 0xe3, 0xde, 0xf7, 0x00, 0xa6, 0xdb, 0x81, 0x93, 0x81, 0xbe, 0x6e, 0x26, 0x9d, 0xcb, 0xf9, 0xbd,
            0x2e, 0xd9,
        ],
        initial: 1,
        retry: 0,
        labels: [b"quicv2 key", b"quicv2 iv", b"quicv2 hp"],
    },
];

impl<'a> LongPacket<'a> {
    /// The packet `datagram` starts with, and what follows it. `None` when it starts with no such packet.
    fn read(datagram: &'a [u8]) -> Option<(LongPacket<'a>, &'a [u8])> {
        let mut bytes = Bytes(datagram);
        let first = bytes.u8()?;
        let number = u32::from_be_bytes(bytes.take(4)?.try_into().ok()?);
        let version = VERSIONS.iter().find(|v| first & 0x80 != 0 && v.number == number)?;
        let length = bytes.u8()?;
        let connection_id = bytes.take(length.into())?;
        let length = bytes.u8()?;
        bytes.take(length.into())?;
        let kind = first >> 4 & 3;
        if kind == version.retry {
            return None;
        }
        let initial = kind == version.initial;
        if initial {
            let token = bytes.varint()?;
            bytes.take(token)?;
        }
        let length = bytes.varint()?;
        let number_at = datagram.len() - bytes.0.len();
        bytes.take(length)?;
        let (packet, rest) = datagram.split_at(number_at + length);
        Some((LongPacket { initial, version, connection_id, packet, number_at }, rest))
    }

    /// Its frames, decrypted with the client's key made from `connection_id`. `None` when that isn't it.
    fn open(&self, connection_id: &[u8]) -> Option<Vec<u8>> {
        let secret = hkdf::Salt::new(hkdf::HKDF_SHA256, &self.version.salt).extract(connection_id);
        let secret = hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, &expand::<32>(&secret, b"client in")?);
        let [key, iv, header] = self.version.labels;
        let key = aead::UnboundKey::new(&aead::AES_128_GCM, &expand::<16>(&secret, key)?).ok()?;
        let mut nonce = expand::<12>(&secret, iv)?;
        let header = quic::HeaderProtectionKey::new(&quic::AES_128, &expand::<16>(&secret, header)?).ok()?;

        // The packet number is 1 to 4 bytes long, which its first byte says under a mask made from
        // the 16 bytes that follow the longest one.
        let sample = self.packet.get(self.number_at + 4..self.number_at + 20)?;
        let mask = header.new_mask(sample).ok()?;
        let mut clear = self.packet[..self.number_at + 4].to_vec();
        clear[0] ^= mask[0] & 0x0f;
        let encrypted_at = self.number_at + 1 + usize::from(clear[0] & 3);
        clear.truncate(encrypted_at);
        for (byte, mask) in clear[self.number_at..].iter_mut().zip(&mask[1..]) {
            *byte ^= mask;
        }
        let number = &clear[self.number_at..];
        for (byte, number) in nonce.iter_mut().rev().zip(number.iter().rev()) {
            *byte ^= number;
        }

        let mut frames = self.packet[encrypted_at..].to_vec();
        let nonce = aead::Nonce::assume_unique_for_key(nonce);
        let opened = aead::LessSafeKey::new(key).open_in_place(nonce, aead::Aad::from(&clear), &mut frames).ok()?;
        let length = opened.len();
        frames.truncate(length);
        Some(frames)
    }
}

/// HKDF-Expand-Label (RFC 8446, 7.1), with no context.
fn expand<const N: usize>(secret: &hkdf::Prk, label: &[u8]) -> Option<[u8; N]> {
    struct Length(usize);
    impl hkdf::KeyType for Length {
        fn len(&self) -> usize {
            self.0
        }
    }
    let lengths = [0, N as u8, (6 + label.len()) as u8];
    let mut expanded = [0; N];
    secret.expand(&[&lengths, b"tls13 ", label, &[0]], Length(N)).ok()?.fill(&mut expanded).ok()?;
    Some(expanded)
}

/// The CRYPTO frames in an Initial packet's `frames`: each one's offset and bytes.
fn crypto_frames(frames: &[u8]) -> Vec<(usize, &[u8])> {
    let mut found = Vec::new();
    let mut bytes = Bytes(frames);
    while let Some(kind) = bytes.varint() {
        match kind {
            // Padding, and a ping.
            0 | 1 => {}
            // An acknowledgement: the largest, the delay, and the ranges; with marks, their counts.
            2 | 3 => {
                let mut skip = |count: usize| (0..count).try_for_each(|_| bytes.varint().map(drop));
                if skip(2).is_none() {
                    break;
                }
                let Some(ranges) = bytes.varint().filter(|ranges| *ranges <= frames.len()) else { break };
                let left = 1 + 2 * ranges + if kind == 3 { 3 } else { 0 };
                if (0..left).try_for_each(|_| bytes.varint().map(drop)).is_none() {
                    break;
                }
            }
            6 => {
                let (Some(offset), Some(length)) = (bytes.varint(), bytes.varint()) else { break };
                let Some(piece) = bytes.take(length) else { break };
                found.push((offset, piece));
            }
            _ => break,
        }
    }
    found
}

/// What a ClientHello, `hello` as far as it is there, says of the server's name.
fn server_name(hello: &[u8]) -> Said {
    let mut bytes = Bytes(hello);
    let mut read = || {
        if bytes.u8()? != CLIENT_HELLO {
            return Some(Said::Nothing);
        }
        // Its length, the version and the client's random.
        bytes.take(3 + 2 + 32)?;
        let session = bytes.u8()?;
        bytes.take(session.into())?;
        let ciphers = bytes.u16()?;
        bytes.take(ciphers.into())?;
        let compressions = bytes.u8()?;
        bytes.take(compressions.into())?;
        let mut left = usize::from(bytes.u16()?);
        while left >= 4 {
            let (kind, length) = (bytes.u16()?, usize::from(bytes.u16()?));
            let value = bytes.take(length)?;
            if kind == SERVER_NAME {
                return Some(host_name(value).map_or(Said::Nothing, Said::Name));
            }
            left = left.saturating_sub(4 + length);
        }
        Some(Said::Nothing)
    };
    read().unwrap_or(Said::NotYet)
}

/// The host in the extension that names the server: a list of names, each with its kind, of which 0, a
/// host's, is the only one there is.
fn host_name(names: &[u8]) -> Option<String> {
    let mut bytes = Bytes(names);
    bytes.u16()?;
    let kind = bytes.u8()?;
    let length = bytes.u16()?;
    let name = bytes.take(length.into())?;
    super::host_name(std::str::from_utf8(name).ok().filter(|_| kind == 0)?)
}

/// Bytes read from the front. Reading past their end gives nothing.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    /// QUIC's integer (RFC 9000, 16): the first two bits say how many bytes long it is.
    fn varint(&mut self) -> Option<usize> {
        let first = self.u8()?;
        let rest = self.take((1 << (first >> 6)) - 1)?;
        let value = rest.iter().fold(u64::from(first & 0x3f), |value, byte| value << 8 | u64::from(*byte));
        value.try_into().ok()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A client's first QUIC packet to `example.com`, as RFC 9001 (A.2) and RFC 9369 (A.2) give it.
    pub(crate) const QUIC_V1: &str = include_str!("../../testdata/quic-client-initial-v1.hex");
    const QUIC_V2: &str = include_str!("../../testdata/quic-client-initial-v2.hex");

    pub(crate) fn bytes(hex: &str) -> Vec<u8> {
        let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
        let digit = |d: u8| char::from(d).to_digit(16).unwrap() as u8;
        digits.chunks(2).map(|pair| digit(pair[0]) << 4 | digit(pair[1])).collect()
    }

    /// The TLS record of a ClientHello that names `name`, behind an extension of 1,200 bytes.
    pub(crate) fn hello(name: &str) -> Vec<u8> {
        let of = |kind: u16, value: &[u8]| [&kind.to_be_bytes(), &(value.len() as u16).to_be_bytes(), value].concat();
        let length = name.len() as u16;
        let names = [&(length + 3).to_be_bytes(), [0].as_slice(), &length.to_be_bytes(), name.as_bytes()].concat();
        let extensions = [of(51, &[7; 1200]), of(SERVER_NAME, &names), of(43, &[2, 3, 4])].concat();
        let mut hello = vec![3, 3];
        hello.extend([9; 32]);
        hello.extend([4, 1, 2, 3, 4]);
        hello.extend([0, 2, 0x13, 0x01]);
        hello.extend([1, 0]);
        hello.extend((extensions.len() as u16).to_be_bytes());
        hello.extend(extensions);
        let message = [&[CLIENT_HELLO, 0], (hello.len() as u16).to_be_bytes().as_slice(), &hello].concat();
        [&[HANDSHAKE, 3, 1], (message.len() as u16).to_be_bytes().as_slice(), &message].concat()
    }

    fn named(name: &str) -> Said {
        Said::Name(name.into())
    }

    #[test]
    fn a_tls_opening_names_its_server_lowercase() {
        assert_eq!(Opening::default().segment(1, &hello("Www.Example.com")), named("www.example.com"));
    }

    #[test]
    fn one_longer_than_a_packet_is_put_together_in_any_order_whatever_comes_twice() {
        let hello = hello("www.example.com");
        // The sequence number wraps around within it.
        let start = u32::MAX - 700;
        let mut opening = Opening::default();
        let mut piece = |from: usize, to: usize| opening.segment(start.wrapping_add(from as u32), &hello[from..to]);

        assert_eq!(piece(0, 500), Said::NotYet);
        assert_eq!(piece(1100, hello.len()), Said::NotYet, "one between is missing");
        assert_eq!(piece(0, 500), Said::NotYet, "sent again");
        assert_eq!(piece(400, 1100), named("www.example.com"));
    }

    #[test]
    fn a_hello_split_over_two_records_is_read_as_one() {
        let hello = hello("www.example.com");
        let message = &hello[5..];
        let record = |part: &[u8]| [&[HANDSHAKE, 3, 1], &(part.len() as u16).to_be_bytes()[..], part].concat();
        let records = [record(&message[..1250]), record(&message[1250..])].concat();

        assert_eq!(Opening::default().segment(1, &records), named("www.example.com"));
    }

    #[test]
    fn what_isnt_tls_or_names_no_server_says_so_at_once() {
        assert_eq!(Opening::default().segment(1, b""), Said::NotYet, "the handshake of TCP itself");
        assert_eq!(Opening::default().segment(1, b"GET / HTTP/1.1\r\n"), Said::Nothing);
        assert_eq!(Opening::default().segment(1, &hello("not a name")), Said::Nothing);
        let mut other = hello("www.example.com");
        other[5] = 2;
        assert_eq!(Opening::default().segment(1, &other), Said::Nothing, "a handshake message of another type");
    }

    #[test]
    fn a_quic_opening_names_its_server_in_either_version() {
        for packet in [QUIC_V1, QUIC_V2] {
            assert_eq!(Opening::default().datagram(&bytes(packet)), named("example.com"));
        }
    }

    #[test]
    fn a_quic_packet_that_isnt_an_opening_says_nothing() {
        let mut changed = bytes(QUIC_V1);
        *changed.last_mut().unwrap() ^= 1;
        let short_header = [&[0x40], bytes(QUIC_V1).as_slice()].concat();
        let other_version = [&[0xc0, 0xaa, 0xbb, 0xcc, 0xdd], &bytes(QUIC_V1)[5..]].concat();

        for datagram in [&changed[..], &short_header, &other_version, &bytes(QUIC_V1)[..600], b"", b"\0\0"] {
            assert_eq!(Opening::default().datagram(datagram), Said::Nothing);
        }
    }

    #[test]
    fn a_quic_hello_scattered_over_frames_is_put_together() {
        // As browsers send it: pieces out of order, pings and padding between them, an acknowledgement.
        let frames = [&[1, 0, 0][..], &[6, 3, 3], b"lo!", &[1], &[2, 9, 0, 1, 0, 2, 3], &[6, 0, 3], b"hel"].concat();
        let mut pieces = Pieces::default();

        for (offset, piece) in crypto_frames(&frames) {
            pieces.put(offset, piece);
        }

        assert_eq!(pieces.whole(), b"hello!");
    }

    #[test]
    fn no_more_than_an_opening_is_kept() {
        let mut pieces = Pieces::default();
        pieces.put(MOST, b"x");
        (0..100).for_each(|_| pieces.put(1, &[0; 1000]));

        assert!(pieces.waiting.iter().map(|(_, piece)| piece.len()).sum::<usize>() <= MOST);
        assert_eq!(pieces.whole(), b"");

        let mut pieces = Pieces::default();
        (0..1000).for_each(|n| pieces.put(2 + 2 * n, b"x"));
        assert_eq!(pieces.waiting.len(), MOST_PIECES);
        pieces.put(0, b"abcd");
        assert_eq!(pieces.whole(), b"abcdx", "the one that was missing is taken all the same");
    }

    #[test]
    fn a_datagram_full_of_packets_is_read_no_further_than_a_browsers_goes() {
        // The shortest there is, with a length that covers what its key is tried on; and the real one last.
        let junk = [&[0xc0, 0, 0, 0, 1, 1, 7, 0, 0, 24][..], &[0; 24]].concat();
        let after = |count: usize| [junk.repeat(count), bytes(QUIC_V1)].concat();

        assert_eq!(Opening::default().datagram(&after(MOST_PACKETS - 1)), named("example.com"));
        assert_eq!(Opening::default().datagram(&after(MOST_PACKETS)), Said::Nothing);
    }
}
