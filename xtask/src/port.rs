//! `port US_EXE EXE LABEL`: writes the symbol table of another executable of the game, by
//! finding the functions of the US executable in it. See `docs/research/regions.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;

use belt_data::{Block, Build, PortedTable, Symbol, SymbolKind, SymbolTable, TypeTable};
use iced_x86::{Decoder, DecoderOptions, OpKind};
use object::read::pe::PeFile32;
use object::{Object, ObjectSection, pe};

use crate::sha256;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The address of each symbol in the other executable, or why it is not known.
type Found<'a> = BTreeMap<&'a str, std::result::Result<u32, &'static str>>;

const UNREFERENCED: &str = "no matched function refers to it";
const OUT_OF_LINE: &str = "it does not move with its neighbours";

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let (Some(us_exe), Some(exe), Some(label), None) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        return Err("usage: cargo xtask port US_EXE EXE LABEL".into());
    };
    let data = crate::root().join("data");
    let us = fs::read_to_string(data.join("symbols/us.json"))?;
    let us: SymbolTable = serde_json::from_str(&us)?;
    let types: TypeTable = serde_json::from_str(&fs::read_to_string(data.join("types.json"))?)?;
    let (us_exe, exe) = (fs::read(us_exe)?, fs::read(exe)?);
    if sha256(&us_exe) != us.build.sha256 {
        return Err("US_EXE is not the executable of data/symbols/us.json".into());
    }
    let (us_file, file) = (PeFile32::parse(&*us_exe)?, PeFile32::parse(&*exe)?);
    let relocations = relocations(&us_file)?;
    let found = port(&us, &types, &code(&us_file)?, &relocations, &code(&file)?);

    let table = PortedTable {
        build: Build {
            label: label.clone(),
            sha256: sha256(&exe),
            image_base: file.relative_address_base() as u32,
        },
        source: us.source.clone(),
        blocks: blocks(&us, &found),
    };
    crate::write_json(data.join(format!("symbols/{label}.json")), &table)?;

    let unresolved = found
        .iter()
        .filter_map(|(name, address)| Some((name, address.err()?)));
    let unresolved: Vec<_> = unresolved.collect();
    println!(
        "data/symbols/{label}.json: {} symbols in {} blocks, {} unresolved",
        found.len() - unresolved.len(),
        table.blocks.len(),
        unresolved.len(),
    );
    for (name, reason) in unresolved {
        println!("unresolved: {name}: {reason}");
    }
    Ok(())
}

/// The code section of an executable.
struct Code<'a> {
    /// Of the first byte.
    address: u32,
    bytes: &'a [u8],
}

fn code<'a>(file: &PeFile32<'a>) -> Result<Code<'a>> {
    let text = file.section_by_name(".text").ok_or("no .text section")?;
    Ok(Code {
        address: text.address() as u32,
        bytes: text.data()?,
    })
}

/// The addresses of the 32-bit fields that hold an absolute address.
fn relocations(file: &PeFile32) -> Result<Vec<u32>> {
    let directories = file.data_directories();
    let blocks = directories.relocation_blocks(file.data(), &file.section_table())?;
    let base = file.relative_address_base() as u32;
    let mut fields = Vec::new();
    for block in blocks.into_iter().flatten() {
        for relocation in block? {
            if relocation.typ == pe::IMAGE_REL_BASED_HIGHLOW {
                fields.push(base + relocation.virtual_address);
            }
        }
    }
    Ok(fields)
}

/// A function of the US executable as it can be found in another executable.
struct Pattern<'a> {
    /// The code from the start of the function to the start of the next one.
    bytes: &'a [u8],
    /// The 32-bit fields in `bytes` that hold an address. Their bytes differ between builds.
    fields: Vec<Field>,
}

struct Field {
    offset: usize,
    /// The field of a call or jump: it holds the distance from its end to the target.
    relative: bool,
}

impl Field {
    /// The address that the field refers to, in a copy of the function at `address`.
    fn target(&self, function: &[u8], address: u32) -> u32 {
        let bytes = function[self.offset..][..4].try_into().unwrap();
        let value = u32::from_le_bytes(bytes);
        if self.relative {
            value.wrapping_add(address + self.offset as u32 + 4)
        } else {
            value
        }
    }
}

impl<'a> Pattern<'a> {
    /// The pattern of the function from `start` to `end`. `relocations` are the absolute
    /// address fields of the executable.
    fn new(code: &Code<'a>, relocations: &[u32], start: u32, end: u32) -> Self {
        let bytes = &code.bytes[(start - code.address) as usize..(end - code.address) as usize];
        let inside = relocations
            .iter()
            .filter(|&&field| start <= field && field + 4 <= end);
        let absolute = |field: &u32| Field {
            offset: (field - start) as usize,
            relative: false,
        };
        let mut fields: Vec<Field> = inside.map(absolute).collect();

        // A branch to a place inside the function has the same distance in every build.
        let mut decoder = Decoder::with_ip(32, bytes, start.into(), DecoderOptions::NONE);
        while decoder.can_decode() {
            let instruction = decoder.decode();
            let distance = decoder.get_constant_offsets(&instruction).immediate_size();
            if instruction.op0_kind() == OpKind::NearBranch32
                && distance == 4
                && !(start..end).contains(&instruction.near_branch32())
            {
                fields.push(Field {
                    offset: (instruction.next_ip32() - 4 - start) as usize,
                    relative: true,
                });
            }
        }
        Self { bytes, fields }
    }

    /// The offsets in `code` at which the function is, whatever the addresses in it.
    fn find(&self, code: &[u8]) -> Vec<usize> {
        let mut fixed = vec![true; self.bytes.len()];
        for field in &self.fields {
            fixed[field.offset..field.offset + 4].fill(false);
        }
        let fits = |window: &[u8]| {
            let mut bytes = self.bytes.iter().zip(window).zip(&fixed);
            bytes.all(|((byte, other), fixed)| !fixed || byte == other)
        };
        let windows = code.windows(self.bytes.len()).enumerate();
        windows
            .filter(|(_, window)| fits(window))
            .map(|(at, _)| at)
            .collect()
    }
}

/// Every address that a matched function refers to, with what stands in its place in the
/// other executable: the function itself and the addresses in its fields. `starts` are the
/// addresses of the US functions in ascending order.
fn references(
    starts: &[u32],
    us_code: &Code,
    relocations: &[u32],
    code: &Code,
) -> BTreeMap<u32, BTreeSet<u32>> {
    let mut seen: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    let code_end = us_code.address + us_code.bytes.len() as u32;
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(code_end);
        let pattern = Pattern::new(us_code, relocations, start, end);
        // A function that occurs twice in either executable could be taken for another.
        let (us_matches, matches) = (pattern.find(us_code.bytes), pattern.find(code.bytes));
        let ([_], [at]) = (&us_matches[..], &matches[..]) else {
            continue;
        };
        let address = code.address + *at as u32;
        seen.entry(start).or_default().insert(address);
        for field in &pattern.fields {
            let other = field.target(&code.bytes[*at..], address);
            let us = field.target(pattern.bytes, start);
            seen.entry(us).or_default().insert(other);
        }
    }
    seen
}

/// Finds the symbols of the US table in the code of another executable. `relocations` are
/// those of the US executable.
fn port<'a>(
    us: &'a SymbolTable,
    types: &TypeTable,
    us_code: &Code,
    relocations: &[u32],
    code: &Code,
) -> Found<'a> {
    let mut symbols: Vec<_> = us.symbols.iter().collect();
    symbols.sort_by_key(|(_, symbol)| symbol.address);
    let is_function = |(_, symbol): &&(_, &Symbol)| symbol.kind != SymbolKind::Global;
    let functions = symbols.iter().filter(is_function);
    let starts: Vec<u32> = functions.map(|(_, symbol)| symbol.address).collect();
    let seen = references(&starts, us_code, relocations, code);
    // The addresses with one answer, and how far each moved.
    let settled: BTreeMap<u32, u32> = seen
        .iter()
        .filter(|(_, others)| others.len() == 1)
        .map(|(&address, others)| (address, others.first().unwrap().wrapping_sub(address)))
        .collect();

    let mut found = Found::new();
    for (index, &(name, symbol)) in symbols.iter().enumerate() {
        // A function can refer to any byte of a global.
        let size = symbol.ty.as_ref().map_or(1, |ty| types.size_of(ty).max(1));
        let next = symbols
            .get(index + 1)
            .map_or(u32::MAX, |(_, next)| next.address);
        let end = next.min(symbol.address.saturating_add(size));
        // How far the symbol moved, according to each reference to it.
        let distances: BTreeSet<u32> = seen
            .range(symbol.address..end)
            .flat_map(|(at, others)| others.iter().map(move |other| other.wrapping_sub(*at)))
            .collect();
        // How far the nearest settled addresses below and above the symbol moved.
        let below = settled.range(..symbol.address).next_back();
        let above = settled.range(end..).next();
        let (below, above) = (below.map(|near| *near.1), above.map(|near| *near.1));
        // A global has to move with both, because what is next to it can change size. A
        // function has its own code or its callers as evidence, and needs one of them.
        let in_line = |distance: &u32| {
            let (with_below, with_above) = (below == Some(*distance), above == Some(*distance));
            match symbol.kind {
                SymbolKind::Global => with_below && with_above,
                _ => with_below || with_above,
            }
        };
        let agreed: Vec<u32> = distances.iter().copied().filter(in_line).collect();
        let address = match agreed[..] {
            [distance] => Ok(symbol.address.wrapping_add(distance)),
            _ if distances.is_empty() => Err(UNREFERENCED),
            _ => Err(OUT_OF_LINE),
        };
        found.insert(name.as_str(), address);
    }
    found
}

/// The symbols that were found, as the runs of the US table that moved by one distance.
fn blocks(us: &SymbolTable, found: &Found) -> Vec<Block> {
    // The US address of each symbol and its address in the other executable.
    let places = us.symbols.iter();
    let places = places.map(|(name, symbol)| (symbol.address, found[name.as_str()].ok()));
    let mut places: Vec<(u32, Option<u32>)> = places.collect();
    places.sort_unstable();
    let distance = |&(us, other): &(u32, Option<u32>)| other.map(|other| other.wrapping_sub(us));
    let runs = places.chunk_by(|place, next| distance(place) == distance(next));
    let block = |run: &[(u32, Option<u32>)]| {
        Some(Block {
            first: run[0].0,
            last: run[run.len() - 1].0,
            address: run[0].1?,
        })
    };
    runs.filter_map(block).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json};

    use super::*;

    /// The code of a small executable at 0x1000, with the address of each line.
    const US: &str = "
        A1 04 50 00 00                          ; 1000 Reads: mov eax, [g_a]
        03 05 08 50 00 00                       ; 1005 add eax, [g_b]
        03 05 0C 50 00 00                       ; 100B add eax, [g_c]
        03 05 14 50 00 00                       ; 1011 add eax, [g_d + 4]
        03 05 18 50 00 00                       ; 1017 add eax, [g_e]
        E8 2E 00 00 00                          ; 101D call Changed
        C3                                      ; 1022 ret
        90 90 90 90 90 90 90 90 90 90 90 90 90  ; 1023
        A3 00 50 00 00                          ; 1030 Writes: mov [g_low], eax
        A3 0C 50 00 00                          ; 1035 mov [g_c], eax
        A3 1C 50 00 00                          ; 103A mov [g_f], eax
        E8 1C 00 00 00                          ; 103F call Twin
        C3                                      ; 1044 ret
        90 90 90 90 90 90 90 90 90 90 90        ; 1045
        B8 01 00 00 00 C3                       ; 1050 Changed: mov eax, 1; ret
        90 90 90 90 90 90 90 90 90 90           ; 1056
        33 C0 C3 90 90 90 90 90                 ; 1060 Twin: xor eax, eax; ret
        33 C0 C3 90 90 90 90 90                 ; 1068 OtherTwin: xor eax, eax; ret
    ";
    const RELOCATIONS: [u32; 8] = [
        0x1001, 0x1007, 0x100D, 0x1013, 0x1019, 0x1031, 0x1036, 0x103B,
    ];

    /// Another build of it at 0x2000. The globals are 0x100 further. Eight bytes are new
    /// before `g_f` and a function is new before `Changed`, which returns another value.
    /// `Writes` stores to `g_b` in place of `g_c`.
    const OTHER: &str = "
        A1 04 51 00 00                          ; 2000 Reads: mov eax, [g_a]
        03 05 08 51 00 00                       ; 2005 add eax, [g_b]
        03 05 0C 51 00 00                       ; 200B add eax, [g_c]
        03 05 14 51 00 00                       ; 2011 add eax, [g_d + 4]
        03 05 18 51 00 00                       ; 2017 add eax, [g_e]
        E8 3E 00 00 00                          ; 201D call Changed
        C3                                      ; 2022 ret
        90 90 90 90 90 90 90 90 90 90 90 90 90  ; 2023
        A3 00 51 00 00                          ; 2030 Writes: mov [g_low], eax
        A3 08 51 00 00                          ; 2035 mov [g_b], eax
        A3 24 51 00 00                          ; 203A mov [g_f], eax
        E8 2C 00 00 00                          ; 203F call Twin
        C3                                      ; 2044 ret
        90 90 90 90 90 90 90 90 90 90 90        ; 2045
        C3 90 90 90 90 90 90 90                 ; 2050 a new function: ret
        90 90 90 90 90 90 90 90                 ; 2058
        B8 02 00 00 00 C3                       ; 2060 Changed: mov eax, 2; ret
        90 90 90 90 90 90 90 90 90 90           ; 2066
        33 C0 C3 90 90 90 90 90                 ; 2070 Twin: xor eax, eax; ret
        33 C0 C3 90 90 90 90 90                 ; 2078 OtherTwin: xor eax, eax; ret
    ";

    /// The bytes of a listing: hexadecimal bytes, and a comment after `;` on each line.
    fn bytes(listing: &str) -> Vec<u8> {
        let code = listing.lines().filter_map(|line| line.split(';').next());
        let bytes = code.flat_map(str::split_whitespace);
        bytes
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect()
    }

    #[test]
    fn ports_symbols() {
        let function = |address: &str| json!({ "kind": "function", "address": address });
        let global =
            |address: &str| json!({ "kind": "global", "address": address, "type": "int32_t" });
        let pair = json!({ "array": "int32_t", "length": 2 });
        let us: SymbolTable = from_value(json!({
            "build": { "label": "us", "sha256": "", "image_base": "0x00000000" },
            "source": { "decomp_commit": "" },
            "symbols": {
                "Reads": function("0x00001000"),
                "Writes": function("0x00001030"),
                "Changed": function("0x00001050"),
                "Twin": function("0x00001060"),
                "OtherTwin": function("0x00001068"),
                "g_low": global("0x00005000"),
                "g_a": global("0x00005004"),
                "g_b": global("0x00005008"),
                "g_c": global("0x0000500C"),
                "g_d": { "kind": "global", "address": "0x00005010", "type": pair },
                "g_e": global("0x00005018"),
                "g_f": global("0x0000501C"),
            },
        }))
        .unwrap();
        let types = json!({ "source": { "decomp_commit": "" }, "types": {} });
        let types: TypeTable = from_value(types).unwrap();
        let (us_bytes, bytes) = (bytes(US), bytes(OTHER));
        let us_code = Code {
            address: 0x1000,
            bytes: &us_bytes,
        };
        let code = Code {
            address: 0x2000,
            bytes: &bytes,
        };

        let found = port(&us, &types, &us_code, &RELOCATIONS, &code);
        let expected = Found::from([
            // Found by their bytes, whatever the addresses in them.
            ("Reads", Ok(0x2000)),
            ("Writes", Ok(0x2030)),
            // Not found by their bytes, which differ or occur twice, but called.
            ("Changed", Ok(0x2060)),
            ("Twin", Ok(0x2070)),
            ("OtherTwin", Err(UNREFERENCED)),
            // What is below it, the code, moved by another distance.
            ("g_low", Err(OUT_OF_LINE)),
            ("g_a", Ok(0x5104)),
            ("g_b", Ok(0x5108)),
            // One of the two references leads to `g_b`, out of line with the neighbours.
            ("g_c", Ok(0x510C)),
            // Referred to through its second element only.
            ("g_d", Ok(0x5110)),
            // What follows it moved further: it may have grown.
            ("g_e", Err(OUT_OF_LINE)),
            ("g_f", Err(OUT_OF_LINE)),
        ]);
        assert_eq!(found, expected);

        let block = |first, last, address| Block {
            first,
            last,
            address,
        };
        let blocks = blocks(&us, &found);
        let expected = [
            block(0x1000, 0x1030, 0x2000),
            block(0x1050, 0x1060, 0x2060),
            block(0x5004, 0x5010, 0x5104),
        ];
        assert_eq!(blocks, expected);

        // The table that is written gives each symbol the address that was found.
        let table = PortedTable {
            build: us.build.clone(),
            source: us.source.clone(),
            blocks,
        };
        let symbols = table.symbols(&us).symbols;
        let addresses = symbols
            .iter()
            .map(|(name, symbol)| (name.as_str(), Ok(symbol.address)));
        let found = found.into_iter().filter(|(_, address)| address.is_ok());
        assert!(addresses.eq(found));
    }
}
