//! Reading files from a FAT file system where it lies in a disk image, as the Raspberry Pi's firmware
//! reads its card's FAT partitions: by path, by a file's short (8.3) or long name, in any case. For
//! the image's checks, the upgrade file's kernel image, and the hands-on lab, which plays the
//! firmware inside its namespace, where mkosi's tools tree isn't at hand. Writing stays with mtools.
//!
//! FAT12, FAT16 and FAT32 (Microsoft's FAT specification). Which FAT it is goes by the boot
//! sector's fields as Linux reads them, not by the number of clusters alone: systemd-repart makes
//! every FAT a FAT32, even one with fewer clusters than the specification asks of one (the card's
//! 8 MiB selector).

use std::io::{self, Read, Seek, SeekFrom};

/// A FAT file system, `start` bytes into `disk`.
pub struct Fat<R> {
    disk: R,
    start: u64,
    kind: Kind,
    cluster_bytes: u64,
    /// Where the clusters start, from the file system's start, in bytes.
    data_at: u64,
    /// The FAT, whole.
    table: Vec<u8>,
    clusters: u32,
    root: Root,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fat12,
    Fat16,
    Fat32,
}

/// Where the root directory is: a region of its own (FAT12 and FAT16), or clusters (FAT32).
enum Root {
    Region { at: u64, len: u64 },
    Cluster(u32),
}

/// One entry of a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its long name, or else its short one (`NAME.EXT`).
    pub name: String,
    short: String,
    pub dir: bool,
    cluster: u32,
    pub size: u32,
}

impl Entry {
    fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name) || self.short.eq_ignore_ascii_case(name)
    }
}

impl<R: Read + Seek> Fat<R> {
    /// The FAT file system `start` bytes into `disk`.
    pub fn open(mut disk: R, start: u64) -> Result<Fat<R>, String> {
        let mut boot = [0u8; 512];
        disk.seek(SeekFrom::Start(start)).and_then(|_| disk.read_exact(&mut boot)).map_err(|e| e.to_string())?;
        let u16_at = |at: usize| u64::from(u16::from_le_bytes([boot[at], boot[at + 1]]));
        let u32_at = |at: usize| u64::from(u32::from_le_bytes(boot[at..at + 4].try_into().expect("four bytes")));
        let bytes_per_sector = u16_at(11);
        let sectors_per_cluster = u64::from(boot[13]);
        let reserved = u16_at(14);
        let fats = u64::from(boot[16]);
        let root_entries = u16_at(17);
        let total = if u16_at(19) != 0 { u16_at(19) } else { u32_at(32) };
        let fat_size = if u16_at(22) != 0 { u16_at(22) } else { u32_at(36) };
        if boot[510..512] != [0x55, 0xaa]
            || !matches!(bytes_per_sector, 512 | 1024 | 2048 | 4096)
            || sectors_per_cluster == 0
            || fats == 0
            || fat_size == 0
        {
            return Err("it isn't a FAT file system".into());
        }
        let root_sectors = (root_entries * 32).div_ceil(bytes_per_sector);
        let data_sector = reserved + fats * fat_size + root_sectors;
        let clusters = total.checked_sub(data_sector).ok_or("its sizes don't add up")? / sectors_per_cluster;
        let kind = if root_entries == 0 && u16_at(22) == 0 {
            Kind::Fat32
        } else if clusters < 4085 {
            Kind::Fat12
        } else {
            Kind::Fat16
        };
        let root = match kind {
            Kind::Fat32 => Root::Cluster(u32_at(44) as u32),
            _ => Root::Region {
                at: (reserved + fats * fat_size) * bytes_per_sector,
                len: root_sectors * bytes_per_sector,
            },
        };
        let mut table = vec![0u8; (fat_size * bytes_per_sector) as usize];
        disk.seek(SeekFrom::Start(start + reserved * bytes_per_sector))
            .and_then(|_| disk.read_exact(&mut table))
            .map_err(|e| format!("its FAT: {e}"))?;
        Ok(Fat {
            disk,
            start,
            kind,
            cluster_bytes: bytes_per_sector * sectors_per_cluster,
            data_at: data_sector * bytes_per_sector,
            table,
            clusters: clusters as u32,
            root,
        })
    }

    /// The file at `path` (`overlays/vc4-kms-v3d.dtbo`), whole; None when there is none.
    pub fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(entry) = self.find(path)? else { return Ok(None) };
        if entry.dir {
            return Ok(None);
        }
        let mut bytes = self.chain_bytes(entry.cluster)?;
        if bytes.len() < entry.size as usize {
            return Err(format!("{path} is shorter than its directory entry says"));
        }
        bytes.truncate(entry.size as usize);
        Ok(Some(bytes))
    }

    /// Where the file at `path` lies on the disk: its first byte's offset and its size, which its
    /// clusters must hold in one run, as a freshly made FAT holds what is copied into it. None when
    /// there is no such file.
    pub fn extent(&mut self, path: &str) -> Result<Option<(u64, u64)>, String> {
        let Some(entry) = self.find(path)? else { return Ok(None) };
        if entry.dir {
            return Ok(None);
        }
        let chain = self.chain(entry.cluster)?;
        if chain.windows(2).any(|pair| pair[1] != pair[0] + 1) {
            return Err(format!("{path}'s clusters aren't in one run"));
        }
        if (chain.len() as u64) * self.cluster_bytes < u64::from(entry.size) {
            return Err(format!("{path} is shorter than its directory entry says"));
        }
        let at = self.start + self.data_at + u64::from(entry.cluster.saturating_sub(2)) * self.cluster_bytes;
        Ok(Some((at, u64::from(entry.size))))
    }

    /// The entries of the directory at `path` (`""` for the root); None when there is none.
    pub fn list(&mut self, path: &str) -> Result<Option<Vec<Entry>>, String> {
        let path = path.trim_matches('/');
        if path.is_empty() {
            return self.root().map(Some);
        }
        match self.find(path)? {
            Some(entry) if entry.dir => Ok(Some(entries(&self.chain_bytes(entry.cluster)?))),
            _ => Ok(None),
        }
    }

    /// Every file, by its path, under the root, in directory order.
    pub fn files(&mut self) -> Result<Vec<String>, String> {
        let mut files = Vec::new();
        let mut dirs = vec![(String::new(), self.root()?)];
        while let Some((at, list)) = dirs.pop() {
            for entry in list {
                let path = if at.is_empty() { entry.name.clone() } else { format!("{at}/{}", entry.name) };
                if !entry.dir {
                    files.push(path);
                } else if entry.name != "." && entry.name != ".." {
                    let inner = entries(&self.chain_bytes(entry.cluster)?);
                    dirs.push((path, inner));
                }
            }
        }
        Ok(files)
    }

    fn root(&mut self) -> Result<Vec<Entry>, String> {
        let bytes = match self.root {
            Root::Region { at, len } => self.bytes(at, len)?,
            Root::Cluster(first) => self.chain_bytes(first)?,
        };
        Ok(entries(&bytes))
    }

    fn find(&mut self, path: &str) -> Result<Option<Entry>, String> {
        let mut list = self.root()?;
        let mut parts = path.trim_matches('/').split('/').peekable();
        while let Some(part) = parts.next() {
            let Some(entry) = list.into_iter().find(|e| e.is(part)) else { return Ok(None) };
            if parts.peek().is_none() {
                return Ok(Some(entry));
            }
            if !entry.dir {
                return Ok(None);
            }
            list = entries(&self.chain_bytes(entry.cluster)?);
        }
        Ok(None)
    }

    /// The clusters of the chain that starts at `first`, in order.
    fn chain(&self, first: u32) -> Result<Vec<u32>, String> {
        let mut chain = Vec::new();
        let mut cluster = first;
        while (2..self.clusters + 2).contains(&cluster) {
            if chain.len() > self.clusters as usize {
                return Err("a cluster chain loops".into());
            }
            chain.push(cluster);
            cluster = self.next(cluster).ok_or("a cluster chain leaves the FAT")?;
        }
        Ok(chain)
    }

    fn next(&self, cluster: u32) -> Option<u32> {
        let n = cluster as usize;
        let t = &self.table;
        Some(match self.kind {
            Kind::Fat12 => {
                let at = n + n / 2;
                let pair = u16::from_le_bytes([*t.get(at)?, *t.get(at + 1)?]);
                let next = if n % 2 == 1 { pair >> 4 } else { pair & 0xfff };
                if next >= 0xff8 { u32::MAX } else { u32::from(next) }
            }
            Kind::Fat16 => {
                let next = u16::from_le_bytes([*t.get(2 * n)?, *t.get(2 * n + 1)?]);
                if next >= 0xfff8 { u32::MAX } else { u32::from(next) }
            }
            Kind::Fat32 => {
                let next = u32::from_le_bytes(t.get(4 * n..4 * n + 4)?.try_into().ok()?) & 0x0fff_ffff;
                if next >= 0x0fff_fff8 { u32::MAX } else { next }
            }
        })
    }

    fn chain_bytes(&mut self, first: u32) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        for cluster in self.chain(first)? {
            let at = self.data_at + u64::from(cluster - 2) * self.cluster_bytes;
            bytes.extend(self.bytes(at, self.cluster_bytes)?);
        }
        Ok(bytes)
    }

    /// `len` bytes `at` bytes into the file system.
    fn bytes(&mut self, at: u64, len: u64) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0u8; len as usize];
        self.disk
            .seek(SeekFrom::Start(self.start + at))
            .and_then(|_| self.disk.read_exact(&mut bytes))
            .map_err(|e: io::Error| format!("the file system ends early: {e}"))?;
        Ok(bytes)
    }
}

/// The entries of a directory's bytes: each file's and directory's, the volume label left out, with
/// its long name when the entries before it give one.
fn entries(bytes: &[u8]) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut long: Vec<(u8, [u16; 13])> = Vec::new();
    for raw in bytes.as_chunks::<32>().0 {
        match raw[0] {
            0x00 => break,
            0xe5 => {
                long.clear();
                continue;
            }
            _ => {}
        }
        let attributes = raw[11];
        if attributes == 0x0f {
            let mut units = [0u16; 13];
            let at = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
            for (unit, at) in units.iter_mut().zip(at) {
                *unit = u16::from_le_bytes([raw[at], raw[at + 1]]);
            }
            long.push((raw[0] & 0x1f, units));
            continue;
        }
        if attributes & 0x08 != 0 {
            long.clear();
            continue;
        }
        // Windows NT's case bits, which mtools sets for a name all in lower case: the base's and
        // the extension's.
        let case = |bytes: &[u8], lower: bool| {
            let text = String::from_utf8_lossy(bytes).trim_end().to_string();
            if lower { text.to_ascii_lowercase() } else { text }
        };
        let base = case(&raw[..8], raw[12] & 0x08 != 0);
        let ext = case(&raw[8..11], raw[12] & 0x10 != 0);
        let short = if ext.is_empty() { base } else { format!("{base}.{ext}") };
        long.sort_by_key(|(order, _)| *order);
        let units: Vec<u16> =
            long.iter().flat_map(|(_, units)| units.iter().copied()).take_while(|u| *u != 0 && *u != 0xffff).collect();
        let name = if units.is_empty() { short.clone() } else { String::from_utf16_lossy(&units) };
        long.clear();
        let cluster =
            u32::from(u16::from_le_bytes([raw[20], raw[21]])) << 16 | u32::from(u16::from_le_bytes([raw[26], raw[27]]));
        let size = u32::from_le_bytes(raw[28..32].try_into().expect("four bytes"));
        found.push(Entry { name, short, dir: attributes & 0x10 != 0, cluster, size });
    }
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use super::*;

    /// A file or directory for [`image`]: its long name, if any, its short one (11 bytes, padded),
    /// its contents or its entries, and the clusters it goes in, which may be out of order.
    /// A short name in lower case has its case bits set (`lower`).
    pub enum Item {
        File { long: Option<&'static str>, short: &'static [u8; 11], lower: bool, data: Vec<u8>, clusters: Vec<u32> },
        Dir { short: &'static [u8; 11], lower: bool, items: Vec<Item>, cluster: u32 },
    }

    const SECTOR: usize = 512;

    /// A FAT file system of `sectors` 512-byte sectors, one per cluster, with `items` in its root: a
    /// FAT16 with a root region of 16 entries, or a FAT32 whose root is cluster 2, as repart makes it.
    pub fn image(fat32: bool, sectors: usize, items: Vec<Item>) -> Vec<u8> {
        let mut disk = vec![0u8; sectors * SECTOR];
        let reserved = if fat32 { 32 } else { 1 };
        let root_entries: usize = if fat32 { 0 } else { 16 };
        let fat_sectors = if fat32 { (sectors * 4).div_ceil(SECTOR) } else { (sectors * 2).div_ceil(SECTOR) };
        let root_sectors = (root_entries * 32).div_ceil(SECTOR);
        let data = reserved + fat_sectors + root_sectors;
        let b = &mut disk[..SECTOR];
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 1;
        b[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
        b[16] = 1;
        b[17..19].copy_from_slice(&(root_entries as u16).to_le_bytes());
        b[32..36].copy_from_slice(&(sectors as u32).to_le_bytes());
        if fat32 {
            b[36..40].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
            b[44..48].copy_from_slice(&2u32.to_le_bytes());
        } else {
            b[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
        }
        b[510] = 0x55;
        b[511] = 0xaa;
        let mut fat = Builder { disk, fat32, fat_at: reserved * SECTOR, data };
        let root = fat.directory(&items);
        if fat32 {
            fat.write_chain(&[2], &root);
        } else {
            let at = (reserved + fat_sectors) * SECTOR;
            fat.disk[at..at + root.len()].copy_from_slice(&root);
        }
        fat.disk
    }

    struct Builder {
        disk: Vec<u8>,
        fat32: bool,
        fat_at: usize,
        data: usize,
    }

    impl Builder {
        fn directory(&mut self, items: &[Item]) -> Vec<u8> {
            let mut bytes = Vec::new();
            for item in items {
                match item {
                    Item::File { long, short, lower, data, clusters } => {
                        if let Some(long) = long {
                            bytes.extend(long_entry(long, short));
                        }
                        self.write_chain(clusters, data);
                        bytes.extend(entry(short, 0x20, *lower, clusters[0], data.len() as u32));
                    }
                    Item::Dir { short, lower, items, cluster } => {
                        let inner = self.directory(items);
                        self.write_chain(&[*cluster], &inner);
                        bytes.extend(entry(short, 0x10, *lower, *cluster, 0));
                    }
                }
            }
            bytes
        }

        fn write_chain(&mut self, clusters: &[u32], data: &[u8]) {
            for (i, cluster) in clusters.iter().enumerate() {
                let next = clusters.get(i + 1).copied().unwrap_or(0x0fff_ffff);
                if self.fat32 {
                    let at = self.fat_at + 4 * *cluster as usize;
                    self.disk[at..at + 4].copy_from_slice(&next.to_le_bytes());
                } else {
                    let at = self.fat_at + 2 * *cluster as usize;
                    self.disk[at..at + 2].copy_from_slice(&(next.min(0xffff) as u16).to_le_bytes());
                }
                let piece = data.get(i * SECTOR..((i + 1) * SECTOR).min(data.len())).unwrap_or_default();
                let at = (self.data + *cluster as usize - 2) * SECTOR;
                self.disk[at..at + piece.len()].copy_from_slice(piece);
            }
        }
    }

    fn entry(short: &[u8; 11], attributes: u8, lower: bool, cluster: u32, size: u32) -> Vec<u8> {
        let mut e = vec![0u8; 32];
        e[..11].copy_from_slice(short);
        e[11] = attributes;
        e[12] = if lower { 0x18 } else { 0 };
        e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        e[28..32].copy_from_slice(&size.to_le_bytes());
        e
    }

    /// The long-name entries for `long`, last first, as they precede the short entry.
    fn long_entry(long: &str, short: &[u8; 11]) -> Vec<u8> {
        let checksum = short.iter().fold(0u8, |sum, b| sum.rotate_right(1).wrapping_add(*b));
        let mut units: Vec<u16> = long.encode_utf16().collect();
        units.push(0);
        while !units.len().is_multiple_of(13) {
            units.push(0xffff);
        }
        let pieces: Vec<&[u16]> = units.chunks(13).collect();
        let mut bytes = Vec::new();
        for (n, piece) in pieces.iter().enumerate().rev() {
            let mut e = vec![0u8; 32];
            e[0] = (n as u8 + 1) | if n + 1 == pieces.len() { 0x40 } else { 0 };
            e[11] = 0x0f;
            e[13] = checksum;
            for (unit, at) in piece.iter().zip([1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]) {
                e[at..at + 2].copy_from_slice(&unit.to_le_bytes());
            }
            bytes.extend(e);
        }
        bytes
    }

    fn items() -> Vec<Item> {
        let kernel: Vec<u8> = (0..1300u32).map(|i| (i % 251) as u8).collect();
        vec![
            Item::File {
                long: Some("Config.txt"),
                short: b"CONFIG  TXT",
                lower: false,
                data: b"kernel=kernel8.img\n".to_vec(),
                clusters: vec![3],
            },
            Item::File {
                long: None,
                short: b"INITRAMF   ",
                lower: false,
                data: b"an initrd".to_vec(),
                clusters: vec![4],
            },
            Item::File { long: None, short: b"KERNEL8 IMG", lower: true, data: kernel, clusters: vec![9, 5, 7] },
            Item::Dir {
                short: b"OVERLAYS   ",
                lower: true,
                cluster: 6,
                items: vec![Item::File {
                    long: Some("vc4-kms-v3d.dtbo"),
                    short: b"VC4-KM~1DTB",
                    lower: false,
                    data: b"an overlay".to_vec(),
                    clusters: vec![8],
                }],
            },
        ]
    }

    fn reads_its_files(fat32: bool, sectors: usize) {
        let disk = image(fat32, sectors, items());
        let mut padded = vec![0xaau8; 4096];
        padded.extend(&disk);
        let mut fat = Fat::open(Cursor::new(padded.clone()), 4096).unwrap();

        let (at, len) = fat.extent("initramf").unwrap().unwrap();
        assert_eq!(&padded[at as usize..(at + len) as usize], b"an initrd", "where it lies on the disk");
        assert!(fat.extent("kernel8.img").unwrap_err().contains("one run"), "its clusters are out of order");
        assert_eq!(fat.extent("overlays").unwrap(), None);

        assert_eq!(fat.read("config.txt").unwrap().unwrap(), b"kernel=kernel8.img\n");
        assert_eq!(fat.read("CONFIG.TXT").unwrap().unwrap(), b"kernel=kernel8.img\n", "any case");
        assert_eq!(fat.read("initramf").unwrap().unwrap(), b"an initrd");
        let kernel = fat.read("kernel8.img").unwrap().unwrap();
        assert_eq!(kernel, (0..1300u32).map(|i| (i % 251) as u8).collect::<Vec<_>>(), "across its clusters");
        assert_eq!(fat.read("overlays/vc4-kms-v3d.dtbo").unwrap().unwrap(), b"an overlay");
        assert_eq!(fat.read("cmdline.txt").unwrap(), None);
        assert_eq!(fat.read("overlays").unwrap(), None, "a directory isn't a file");
        assert_eq!(
            fat.files().unwrap(),
            ["Config.txt", "INITRAMF", "kernel8.img", "overlays/vc4-kms-v3d.dtbo"].map(String::from)
        );
        let names: Vec<String> = fat.list("").unwrap().unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(
            names,
            ["Config.txt", "INITRAMF", "kernel8.img", "overlays"],
            "long names, or short ones in their case"
        );
    }

    #[test]
    fn a_fat16_reads_its_files_by_long_or_short_name_and_path() {
        reads_its_files(false, 5000);
    }

    #[test]
    fn a_fat32_with_few_clusters_as_repart_makes_it_reads_its_files() {
        reads_its_files(true, 2000);
    }

    #[test]
    fn anything_but_a_fat_is_refused() {
        assert!(Fat::open(Cursor::new(vec![0u8; 4096]), 0).is_err());
    }
}
