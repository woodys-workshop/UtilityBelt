//! `values`: summarizes `data/values/` by file and flag set, and lists values missing a
//! symbol in each executable. The `belt-data` tests validate the files.

use std::error::Error;

use belt_data::BitKind::{Data, Input, Recomputed, Stored};
use belt_data::BitStatus::{Bytes, Effect, Rule, Source, Unknown, Unmasked, Unused};
use belt_data::{BitEntry, CommonEntry, FlagSet, KnownValue, symbol_tables, values_files};

pub fn run() -> Result<(), Box<dyn Error>> {
    let files = values_files();
    let all = || files.iter().map(|(_, file)| file);
    let sets: Vec<&FlagSet> = all().flat_map(|file| file.bits.values()).collect();
    let fields = || all().flat_map(|file| file.fields.values());
    let groups = || all().flat_map(|file| &file.groups);

    let width: u32 = sets.iter().map(|set| set.width).sum();
    let places = fields().filter(|field| field.bits.is_some()).count();
    println!("sets: {} with {width} bits, on {places} places", sets.len());
    println!("  {}", names(&sets));
    let entries = || sets.iter().flat_map(|set| &set.bits);
    let kind = |kind| entries().filter(|entry| entry.kind == Some(kind)).count();
    println!(
        "  by kind: {} stored, {} recomputed, {} input, {} data",
        kind(Stored),
        kind(Recomputed),
        kind(Input),
        kind(Data),
    );

    let values = || groups().flat_map(|group| &group.values);
    println!(
        "values: {} in {} groups, {} seen",
        values().count(),
        groups().count(),
        values().filter(|value| value.seen).count(),
    );
    let sections = || all().flat_map(|file| &file.common);
    let entries = || sections().flat_map(|section| &section.values);
    let readouts = entries().filter(|entry| matches!(entry, CommonEntry::Readout(_)));
    let readouts = readouts.count();
    println!(
        "common list: {} sections, {} of them for advanced mode, \
         with {} values and {readouts} readouts",
        sections().count(),
        sections().filter(|section| section.advanced).count(),
        entries().count() - readouts,
    );
    let described = || fields().filter(|field| field.unit.is_some() || field.note.is_some());
    println!(
        "fields: {} entries: {} with a unit or a note, {} of them seen; {} with an enum",
        fields().count(),
        described().count(),
        described().filter(|field| field.seen).count(),
        fields().filter(|field| field.enumeration.is_some()).count(),
    );
    let hazards = fields().filter(|field| field.hazard.is_some()).count();
    println!("hazards: {hazards}");

    println!("by file:");
    for (name, file) in &files {
        let values: usize = file.groups.iter().map(|group| group.values.len()).sum();
        let hazards = file.fields.values().filter(|field| field.hazard.is_some());
        let mut line = format!(
            "  {name}: {values} values in {} groups, {} fields, {} hazards",
            file.groups.len(),
            file.fields.len(),
            hazards.count(),
        );
        if !file.bits.is_empty() {
            let sets: Vec<&FlagSet> = file.bits.values().collect();
            line += &format!("; {} sets: {}", sets.len(), names(&sets));
        }
        println!("{line}");
        for (name, set) in &file.bits {
            let places = fields().filter(|field| field.bits.as_ref() == Some(name));
            let (width, places) = (set.width, places.count());
            println!(
                "    {name}: {width} bits on {places} places; {}",
                names(&[set])
            );
        }
    }

    println!("values without a symbol:");
    for table in symbol_tables() {
        // The symbol of a place is its name up to the first step into the type.
        let lacks = |value: &&KnownValue| {
            let symbol = value.place.split(['.', '[']).next().unwrap_or_default();
            !table.symbols.contains_key(symbol)
        };
        let lacking = values().filter(lacks);
        let mut labels: Vec<&str> = lacking.map(|value| value.label.as_str()).collect();
        labels.sort_unstable();
        let mut line = format!("  {}: {}", table.build.label, labels.len());
        if !labels.is_empty() {
            line += &format!(": {}", labels.join(", "));
        }
        println!("{line}");
    }
    Ok(())
}

/// The names of some sets by status with how many are observed, and their bits without a
/// name by status. A name counts once, also when it is a number of several bits.
fn names(sets: &[&FlagSet]) -> String {
    let entries = || sets.iter().flat_map(|set| &set.bits);
    let named = || entries().filter(|entry| entry.name.is_some());
    let names = |status| named().filter(|entry| entry.status == status).count();
    let bits = |status| -> u32 {
        let unnamed = entries().filter(|entry| entry.name.is_none() && entry.status == status);
        unnamed.map(|entry| entry.mask.count_ones()).sum()
    };
    // What counts as observed differs between these two, see `BitEntry::observed`.
    let (stored, computed): (Vec<&BitEntry>, Vec<&BitEntry>) =
        named().partition(|entry| matches!(entry.kind, Some(Stored | Data)));
    let observed = |names: &[&BitEntry]| names.iter().filter(|entry| entry.observed()).count();
    format!(
        "{} names ({} effect, {} rule, {} bytes, {} source), {} observed; \
         stored and data with effect {} of {}; \
         recomputed and input with rule or effect {} of {}; \
         bits without a name: {} unknown, {} unmasked, {} unused",
        named().count(),
        names(Effect),
        names(Rule),
        names(Bytes),
        names(Source),
        observed(&stored) + observed(&computed),
        observed(&stored),
        stored.len(),
        observed(&computed),
        computed.len(),
        bits(Unknown),
        bits(Unmasked),
        bits(Unused),
    )
}
