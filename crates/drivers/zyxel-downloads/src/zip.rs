//! The one file wanted out of a zip, unpacked straight to disk: Zyxel puts a firmware's image beside
//! its release notes. Only what such a zip uses is read: stored or deflated entries, no encryption,
//! nothing over 4 GiB.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use flate2::{Crc, read::DeflateDecoder};

/// The largest image unpacked: several times any model's (40 MB for an NWA50AX PRO), and little
/// enough that a zip made to fill the disk doesn't.
const MOST: u64 = 256 * 1024 * 1024;
/// The largest list of what a zip holds.
const LIST: u32 = 1024 * 1024;

fn broken(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

fn two(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn four(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// An entry of the zip's list, at its end.
struct Entry {
    name: String,
    encrypted: bool,
    method: u16,
    crc: u32,
    packed: u32,
    size: u32,
    at: u32,
}

/// Unpacks the only file in `zip` whose name ends in `.<extension>` into `to`, and gives its name
/// without its folders: `712ACGE1C0.bin`. Blocks: call it off the async threads.
pub fn unpack(zip: &Path, extension: &str, to: &Path) -> io::Result<String> {
    let mut zip = File::open(zip)?;
    let ending = format!(".{}", extension.to_ascii_lowercase());
    let mut wanted = entries(&mut zip)?.into_iter().filter(|e| e.name.to_ascii_lowercase().ends_with(&ending));
    let entry = wanted.next().ok_or_else(|| broken(&format!("no {ending} file is in it")))?;
    if wanted.next().is_some() {
        return Err(broken(&format!("more than one {ending} file is in it")));
    }
    if entry.encrypted {
        return Err(broken("it is encrypted"));
    }
    if u64::from(entry.size) > MOST {
        return Err(broken("its image is too large"));
    }
    // The entry's own header, before its bytes: only its lengths are read, the rest is in the list.
    let mut head = [0; 30];
    zip.seek(SeekFrom::Start(entry.at.into()))?;
    zip.read_exact(&mut head)?;
    if head[..4] != *b"PK\x03\x04" {
        return Err(broken("its list and its files don't match"));
    }
    let skip = i64::from(two(&head, 26).unwrap_or_default()) + i64::from(two(&head, 28).unwrap_or_default());
    zip.seek(SeekFrom::Current(skip))?;
    let packed = zip.take(entry.packed.into());
    let mut image: Box<dyn Read> = match entry.method {
        0 => Box::new(packed),
        8 => Box::new(DeflateDecoder::new(packed)),
        other => return Err(broken(&format!("it is packed in a way that isn't read ({other})"))),
    };
    let mut to = File::create(to)?;
    let (mut crc, mut size) = (Crc::new(), 0u64);
    let mut buffer = vec![0; 128 * 1024];
    loop {
        let read = image.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > u64::from(entry.size) {
            return Err(broken("its image is larger than it says"));
        }
        crc.update(&buffer[..read]);
        to.write_all(&buffer[..read])?;
    }
    if size != u64::from(entry.size) || crc.sum() != entry.crc {
        return Err(broken("its image is damaged"));
    }
    to.sync_all()?;
    Ok(entry.name.rsplit(['/', '\\']).next().unwrap_or_default().to_string())
}

/// The list at the end of `zip`.
fn entries(zip: &mut File) -> io::Result<Vec<Entry>> {
    let not_a_zip = || broken("it isn't a zip");
    // The end record is the last 22 bytes, or before a comment of at most 64 KiB.
    let length = zip.seek(SeekFrom::End(0))?;
    let tail = length.min(22 + 65_535);
    zip.seek(SeekFrom::Start(length - tail))?;
    let mut end = Vec::new();
    zip.take(tail).read_to_end(&mut end)?;
    let at = end.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(not_a_zip)?;
    let (size, start) = four(&end, at + 12).zip(four(&end, at + 16)).ok_or_else(not_a_zip)?;
    if size > LIST {
        return Err(broken("too many files are in it"));
    }
    zip.seek(SeekFrom::Start(start.into()))?;
    let mut list = Vec::new();
    zip.take(size.into()).read_to_end(&mut list)?;
    let mut entries = Vec::new();
    let mut rest = &list[..];
    while rest.starts_with(b"PK\x01\x02") {
        let entry = || {
            let lengths = (two(rest, 28)? as usize, two(rest, 30)? as usize, two(rest, 32)? as usize);
            let name = String::from_utf8_lossy(rest.get(46..46 + lengths.0)?).into_owned();
            let entry = Entry {
                name,
                encrypted: two(rest, 8)? & 1 != 0,
                method: two(rest, 10)?,
                crc: four(rest, 16)?,
                packed: four(rest, 20)?,
                size: four(rest, 24)?,
                at: four(rest, 42)?,
            };
            Some((entry, 46 + lengths.0 + lengths.1 + lengths.2))
        };
        let (entry, length) = entry().ok_or_else(not_a_zip)?;
        entries.push(entry);
        rest = rest.get(length..).unwrap_or_default();
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use flate2::{Compression, write::DeflateEncoder};

    use super::*;

    /// A zip of `files`, as Zyxel's are: deflated, with no comment.
    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut zip, mut list) = (Vec::new(), Vec::new());
        for (name, content) in files {
            let mut packed = DeflateEncoder::new(Vec::new(), Compression::fast());
            packed.write_all(content).unwrap();
            let packed = packed.finish().unwrap();
            let mut crc = Crc::new();
            crc.update(content);
            let at = zip.len() as u32;
            let mut fields = vec![20, 0, 0, 0, 8, 0, 0, 0, 0, 0];
            for n in [crc.sum(), packed.len() as u32, content.len() as u32] {
                fields.extend(n.to_le_bytes());
            }
            fields.extend((name.len() as u16).to_le_bytes());
            fields.extend([0, 0]);
            zip.extend(b"PK\x03\x04");
            zip.extend(&fields);
            zip.extend(name.as_bytes());
            zip.extend(packed);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(&fields);
            list.extend([0; 10]);
            list.extend(at.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let start = zip.len() as u32;
        zip.extend(&list);
        zip.extend(b"PK\x05\x06\0\0\0\0");
        zip.extend([(files.len() as u16).to_le_bytes(), (files.len() as u16).to_le_bytes()].concat());
        zip.extend((list.len() as u32).to_le_bytes());
        zip.extend(start.to_le_bytes());
        zip.extend([0, 0]);
        zip
    }

    fn unpacked(zip: &[u8]) -> io::Result<(String, Vec<u8>)> {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("a.zip"), folder.path().join("a.bin"));
        std::fs::write(&from, zip).unwrap();
        unpack(&from, "bin", &to).map(|name| (name, std::fs::read(&to).unwrap()))
    }

    #[test]
    fn the_image_comes_out_of_the_zip_and_nothing_else() {
        let image: Vec<u8> = (0..300_000u32).flat_map(u32::to_le_bytes).collect();
        let zip = zipped(&[("notes.pdf", b"notes"), ("NWA/712ACGE1C0.bin", &image), ("712ACGE1C0.conf", b"conf")]);
        let (name, content) = unpacked(&zip).unwrap();
        assert_eq!(name, "712ACGE1C0.bin");
        assert!(content == image);
    }

    #[test]
    fn a_zip_without_one_image_or_with_a_damaged_one_is_refused() {
        let why = |zip: &[u8]| unpacked(zip).unwrap_err().to_string();
        assert_eq!(why(b"<html>File not found"), "it isn't a zip");
        assert_eq!(why(&zipped(&[("notes.pdf", b"notes")])), "no .bin file is in it");
        assert_eq!(why(&zipped(&[("a.bin", b"a"), ("b.bin", b"b")])), "more than one .bin file is in it");
        let mut damaged = zipped(&[("a.bin", b"an image")]);
        // Its checksum, in the list at the end.
        let list = damaged.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        damaged[list + 16] ^= 1;
        assert_eq!(why(&damaged), "its image is damaged");
    }
}
