//! The Pi box's device tree: `virt`'s own, with what a Raspberry Pi's firmware adds to the board's
//! tree: for the box to name itself by, on its root node, its serial number and its model; and at
//! each start, under `/chosen/bootloader`, whether it is a trial boot (`tryboot`) and the partition
//! it started (`partition`), each a 32-bit big-endian number.
//!
//! A flattened device tree (the devicetree specification, chapter 5) is a header, the memory
//! reservations, the structure block (tokens: a node begins, a property, a node ends) and the strings
//! block (the properties' names). A property set here goes first in the root node, its name at the
//! end of the strings block, and one of the same name already there becomes NOPs. A node added goes
//! first among its parent's nodes, after the parent's properties.

/// The header's magic number.
const MAGIC: u32 = 0xd00d_feed;
/// The header's length, version 17.
const HEADER: usize = 40;
/// The structure block's tokens.
const BEGIN_NODE: u32 = 1;
const PROP: u32 = 3;
const NOP: u32 = 4;
const END_NODE: u32 = 2;
const END: u32 = 9;

/// A device tree's blocks, apart.
struct Tree<'a> {
    structure: Vec<u8>,
    strings: Vec<u8>,
    reserved: &'a [u8],
    boot_cpu: u32,
}

impl<'a> Tree<'a> {
    fn read(dtb: &'a [u8]) -> Result<Tree<'a>, String> {
        let word = |at: usize| -> Result<u32, String> {
            let bytes = dtb.get(at..at + 4).ok_or("the device tree ends early")?;
            Ok(u32::from_be_bytes(bytes.try_into().expect("four bytes")))
        };
        if word(0)? != MAGIC {
            return Err("it isn't a flattened device tree".into());
        }
        let (structure_at, strings_at, reserved_at) = (word(8)? as usize, word(12)? as usize, word(16)? as usize);
        let (boot_cpu, strings_len, structure_len) = (word(28)?, word(32)? as usize, word(36)? as usize);
        if word(20)? < 17 {
            return Err("its version is older than 17".into());
        }
        let structure =
            dtb.get(structure_at..structure_at + structure_len).ok_or("the device tree ends early")?.to_vec();
        let strings = dtb.get(strings_at..strings_at + strings_len).ok_or("the device tree ends early")?.to_vec();
        // The memory reservations as they were: pairs of 64-bit words, up to a pair of zeros.
        let mut reserved_end = reserved_at;
        loop {
            let pair = dtb.get(reserved_end..reserved_end + 16).ok_or("the memory reservations end early")?;
            reserved_end += 16;
            if pair.iter().all(|b| *b == 0) {
                break;
            }
        }
        Ok(Tree { structure, strings, reserved: &dtb[reserved_at..reserved_end], boot_cpu })
    }

    /// A property: its token, length, name (added to the strings block) and value, padded.
    fn property(&mut self, name: &str, value: &[u8]) -> Vec<u8> {
        let offset = self.strings.len() as u32;
        self.strings.extend_from_slice(name.as_bytes());
        self.strings.push(0);
        let mut out = Vec::new();
        out.extend_from_slice(&PROP.to_be_bytes());
        out.extend_from_slice(&(value.len() as u32).to_be_bytes());
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(value);
        out.resize(out.len().div_ceil(4) * 4, 0);
        out
    }

    fn token(&self, at: usize) -> Result<u32, String> {
        let bytes = self.structure.get(at..at + 4).ok_or("the structure block ends early")?;
        Ok(u32::from_be_bytes(bytes.try_into().expect("four bytes")))
    }

    /// Where the token after the one `at` starts, passing over a node's name or a property's value.
    fn after(&self, at: usize) -> Result<usize, String> {
        Ok(match self.token(at)? {
            BEGIN_NODE => {
                let name = self.structure.get(at + 4..).ok_or("the structure block ends early")?;
                let len = name.iter().position(|b| *b == 0).ok_or("a node's name doesn't end")?;
                at + 4 + (len + 1).div_ceil(4) * 4
            }
            PROP => at + 12 + (self.token(at + 4)? as usize).div_ceil(4) * 4,
            NOP | END_NODE => at + 4,
            other => return Err(format!("token {other} where a node's insides are")),
        })
    }

    /// Where the node at `path` (`chosen`, from the root: `""` is the root) begins.
    fn node(&self, path: &str) -> Result<Option<usize>, String> {
        let mut at = 0;
        while self.token(at)? == NOP {
            at += 4;
        }
        if self.token(at)? != BEGIN_NODE || self.token(at + 4)? != 0 {
            return Err("the structure block doesn't begin with the root node".into());
        }
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let mut inner = self.after(at)?;
            let mut depth = 0;
            let found = loop {
                match self.token(inner)? {
                    BEGIN_NODE if depth == 0 => {
                        let name = &self.structure[inner + 4..];
                        let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(0)];
                        if name == part.as_bytes() {
                            break Some(inner);
                        }
                        depth += 1;
                    }
                    BEGIN_NODE => depth += 1,
                    END_NODE if depth == 0 => break None,
                    END_NODE => depth -= 1,
                    END => break None,
                    _ => {}
                }
                inner = self.after(inner)?;
            };
            match found {
                Some(node) => at = node,
                None => return Ok(None),
            }
        }
        Ok(Some(at))
    }

    /// Where the properties of the node that begins `at` end: where its first node would go.
    fn properties_end(&self, at: usize) -> Result<usize, String> {
        let mut at = self.after(at)?;
        while matches!(self.token(at)?, PROP | NOP) {
            at = self.after(at)?;
        }
        Ok(at)
    }

    fn assemble(self) -> Vec<u8> {
        let structure_at = HEADER + self.reserved.len();
        let strings_at = structure_at + self.structure.len();
        let total = strings_at + self.strings.len();
        let mut out = Vec::with_capacity(total);
        for field in [
            MAGIC,
            total as u32,
            structure_at as u32,
            strings_at as u32,
            HEADER as u32,
            17,
            16,
            self.boot_cpu,
            self.strings.len() as u32,
            self.structure.len() as u32,
        ] {
            out.extend_from_slice(&field.to_be_bytes());
        }
        out.extend_from_slice(self.reserved);
        out.extend_from_slice(&self.structure);
        out.extend_from_slice(&self.strings);
        out
    }
}

/// `dtb` with a node `name` added under the node at `parent` (`chosen`), with `properties`, each a
/// name and a value. The parent must be there, and the node not yet.
pub fn with_node(dtb: &[u8], parent: &str, name: &str, properties: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut tree = Tree::read(dtb)?;
    let at = tree.node(parent)?.ok_or_else(|| format!("it has no /{parent}"))?;
    if tree.node(&format!("{parent}/{name}"))?.is_some() {
        return Err(format!("it has /{parent}/{name} already"));
    }
    let mut node = Vec::new();
    node.extend_from_slice(&BEGIN_NODE.to_be_bytes());
    node.extend_from_slice(name.as_bytes());
    node.resize(4 + (name.len() + 1).div_ceil(4) * 4, 0);
    for (property, value) in properties {
        let bytes = tree.property(property, value);
        node.extend(bytes);
    }
    node.extend_from_slice(&END_NODE.to_be_bytes());
    let insert = tree.properties_end(at)?;
    tree.structure.splice(insert..insert, node);
    Ok(tree.assemble())
}

/// `dtb` with `properties`, each a name and a string, set on its root node.
pub fn with_root_strings(dtb: &[u8], properties: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let Tree { mut structure, mut strings, reserved, boot_cpu } = Tree::read(dtb)?;
    let name_at = |offset: usize| -> &[u8] {
        let name = strings.get(offset..).unwrap_or_default();
        &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())]
    };

    // The root node: the first to begin, its name empty.
    let token = |structure: &[u8], at: usize| -> Result<u32, String> {
        let bytes = structure.get(at..at + 4).ok_or("the structure block ends early")?;
        Ok(u32::from_be_bytes(bytes.try_into().expect("four bytes")))
    };
    let mut at = 0;
    while token(&structure, at)? == NOP {
        at += 4;
    }
    if token(&structure, at)? != BEGIN_NODE || token(&structure, at + 4)? != 0 {
        return Err("the structure block doesn't begin with the root node".into());
    }
    let root_properties = at + 8;

    // Its properties of the same names become NOPs.
    let mut at = root_properties;
    loop {
        match token(&structure, at)? {
            NOP => at += 4,
            PROP => {
                let len = token(&structure, at + 4)? as usize;
                let name = name_at(token(&structure, at + 8)? as usize).to_vec();
                let end = at + 12 + len.div_ceil(4) * 4;
                if properties.iter().any(|(set, _)| set.as_bytes() == name) {
                    for nop in (at..end).step_by(4) {
                        structure[nop..nop + 4].copy_from_slice(&NOP.to_be_bytes());
                    }
                }
                at = end;
            }
            _ => break,
        }
    }

    // The new ones first.
    let mut added = Vec::new();
    for (name, value) in properties {
        let offset = strings.len() as u32;
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
        let mut value = value.as_bytes().to_vec();
        value.push(0);
        added.extend_from_slice(&PROP.to_be_bytes());
        added.extend_from_slice(&(value.len() as u32).to_be_bytes());
        added.extend_from_slice(&offset.to_be_bytes());
        value.resize(value.len().div_ceil(4) * 4, 0);
        added.extend_from_slice(&value);
    }
    structure.splice(root_properties..root_properties, added);
    Ok(Tree { structure, strings, reserved, boot_cpu }.assemble())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device tree: the root with `properties`, and one node under it, `cpus` with `#size-cells`.
    fn tree(properties: &[(&str, &[u8])]) -> Vec<u8> {
        fn word(structure: &mut Vec<u8>, w: u32) {
            structure.extend_from_slice(&w.to_be_bytes());
        }
        fn property(structure: &mut Vec<u8>, strings: &mut Vec<u8>, name: &str, value: &[u8]) {
            let offset = strings.len() as u32;
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
            word(structure, PROP);
            word(structure, value.len() as u32);
            word(structure, offset);
            structure.extend_from_slice(value);
            structure.resize(structure.len().div_ceil(4) * 4, 0);
        }
        let (mut structure, mut strings) = (Vec::new(), Vec::new());
        word(&mut structure, BEGIN_NODE);
        word(&mut structure, 0);
        for (name, value) in properties {
            property(&mut structure, &mut strings, name, value);
        }
        word(&mut structure, BEGIN_NODE);
        structure.extend_from_slice(b"cpus\0\0\0\0");
        property(&mut structure, &mut strings, "#size-cells", &0u32.to_be_bytes());
        word(&mut structure, END_NODE);
        word(&mut structure, END_NODE);
        word(&mut structure, END);

        let reserved = [0u8; 16];
        let structure_at = HEADER + reserved.len();
        let strings_at = structure_at + structure.len();
        let mut out = Vec::new();
        for field in [
            MAGIC,
            (strings_at + strings.len()) as u32,
            structure_at as u32,
            strings_at as u32,
            HEADER as u32,
            17,
            16,
            0,
            strings.len() as u32,
            structure.len() as u32,
        ] {
            out.extend_from_slice(&field.to_be_bytes());
        }
        out.extend_from_slice(&reserved);
        out.extend_from_slice(&structure);
        out.extend_from_slice(&strings);
        out
    }

    /// A node's path and its properties, each a name and a value.
    type Node = (String, Vec<(String, Vec<u8>)>);

    /// Each node, as read from `dtb`, NOPs passed over.
    fn read(dtb: &[u8]) -> Vec<Node> {
        let word = |at: usize| u32::from_be_bytes(dtb[at..at + 4].try_into().unwrap()) as usize;
        let (structure, strings) = (word(8), word(12));
        assert_eq!(word(4), dtb.len(), "its total size");
        let name = |offset: usize| {
            let rest = &dtb[strings + offset..];
            String::from_utf8(rest[..rest.iter().position(|b| *b == 0).unwrap()].to_vec()).unwrap()
        };
        let mut nodes: Vec<Node> = Vec::new();
        let mut path: Vec<String> = Vec::new();
        let mut at = structure;
        loop {
            match word(at) as u32 {
                BEGIN_NODE => {
                    let rest = &dtb[at + 4..];
                    let len = rest.iter().position(|b| *b == 0).unwrap();
                    path.push(String::from_utf8(rest[..len].to_vec()).unwrap());
                    nodes.push((path.join("/"), Vec::new()));
                    at += 4 + (len + 1).div_ceil(4) * 4;
                }
                PROP => {
                    let len = word(at + 4);
                    let value = dtb[at + 12..at + 12 + len].to_vec();
                    nodes.last_mut().unwrap().1.push((name(word(at + 8)), value));
                    at += 12 + len.div_ceil(4) * 4;
                }
                NOP => at += 4,
                END_NODE => {
                    path.pop();
                    at += 4;
                }
                END => return nodes,
                other => panic!("token {other} at {at}"),
            }
        }
    }

    fn string(text: &str) -> Vec<u8> {
        format!("{text}\0").into_bytes()
    }

    #[test]
    fn the_strings_are_set_first_on_the_root_node_and_the_rest_stays_as_it_was() {
        let before = tree(&[("compatible", b"linux,dummy-virt\0")]);

        let after =
            with_root_strings(&before, &[("serial-number", "1000000012345678"), ("model", "Example Board")]).unwrap();

        assert_eq!(
            read(&after),
            [
                (
                    String::new(),
                    vec![
                        ("serial-number".into(), string("1000000012345678")),
                        ("model".into(), string("Example Board")),
                        ("compatible".into(), string("linux,dummy-virt")),
                    ]
                ),
                ("/cpus".into(), vec![("#size-cells".into(), 0u32.to_be_bytes().to_vec())]),
            ]
        );
    }

    #[test]
    fn a_property_of_the_same_name_is_replaced() {
        let before = tree(&[("model", b"linux,dummy-virt\0"), ("compatible", b"linux,dummy-virt\0")]);

        let after = with_root_strings(&before, &[("model", "Example Board")]).unwrap();

        assert_eq!(
            read(&after)[0].1,
            [("model".into(), string("Example Board")), ("compatible".into(), string("linux,dummy-virt"))]
        );
    }

    #[test]
    fn a_node_goes_under_its_parent_after_its_properties_and_before_its_nodes() {
        let before = tree(&[("compatible", b"linux,dummy-virt\0")]);

        let with_cpus = with_node(&before, "", "chosen", &[("stdout-path", b"/pl011\0")]).unwrap();
        let after = with_node(
            &with_cpus,
            "chosen",
            "bootloader",
            &[("tryboot", &1u32.to_be_bytes()), ("partition", &3u32.to_be_bytes())],
        )
        .unwrap();

        assert_eq!(
            read(&after),
            [
                (String::new(), vec![("compatible".into(), string("linux,dummy-virt"))]),
                ("/chosen".into(), vec![("stdout-path".into(), string("/pl011"))]),
                (
                    "/chosen/bootloader".into(),
                    vec![("tryboot".into(), vec![0, 0, 0, 1]), ("partition".into(), vec![0, 0, 0, 3])]
                ),
                ("/cpus".into(), vec![("#size-cells".into(), 0u32.to_be_bytes().to_vec())]),
            ]
        );
        assert_eq!(with_node(&after, "chosen", "bootloader", &[]), Err("it has /chosen/bootloader already".into()));
        assert_eq!(with_node(&before, "chosen", "bootloader", &[]), Err("it has no /chosen".into()));
    }

    #[test]
    fn anything_but_a_device_tree_is_refused() {
        assert_eq!(
            with_root_strings(b"not a device tree, at all", &[]),
            Err("it isn't a flattened device tree".into())
        );
        assert!(with_root_strings(&tree(&[])[..20], &[]).is_err());
    }
}
