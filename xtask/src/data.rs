//! `data DECOMP SDK`: writes the symbol table of the US executable and the type layouts, both
//! taken from a checkout of the decompilation.
//!
//! `DECOMP` needs the DirectX 6.1 headers in `external/include/directx6/`. `SDK` holds the
//! MSVC and Windows SDK headers in the layout that xwin writes. The task loads libclang.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use belt_data::{Build, Source, Symbol, SymbolKind, SymbolTable, TypeTable};
use clang::Unsaved;

use crate::layouts;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The executable that the decompilation's addresses belong to, the US release.
const SHA256: &str = "023eb6a9459443b34d24cf685591bfeb3b95e1acf579405f6d8fa4407ccbdaf0";
const IMAGE_BASE: u32 = 0x0040_0000;

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let (Some(decomp), Some(sdk), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: cargo xtask data DECOMP SDK".into());
    };
    let (decomp, sdk) = (Path::new(&decomp), Path::new(&sdk));
    let src = decomp.join("src");

    // One translation unit that includes every header, with APPLY_FIXES undefined: the
    // decompilation defines it in Common.h, and it changes layouts of the original game.
    let mut source = String::from("#include \"Common.h\"\n#undef APPLY_FIXES\n");
    let mut markers = Vec::new();
    for file in files_in(&src).map_err(|error| format!("{}: {error}", src.display()))? {
        if file.extension().is_some_and(|extension| extension == "h") {
            let header = file.strip_prefix(&src)?.display();
            source += &format!("#include \"{header}\"\n");
        }
        let text =
            fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let found = crate::markers::scan(&text);
        markers.extend(found.map_err(|error| format!("{}:{error}", file.display()))?);
    }

    let include = |flag: &str, directory: &Path| format!("{flag}{}", directory.display());
    let arguments = [
        include("-I", &src),
        // The DirectX 6 headers. System headers contribute only the types that are used.
        include("-isystem", &decomp.join("external/include")),
        include("-isystem", &sdk.join("crt/include")),
        include("-isystem", &sdk.join("sdk/include/ucrt")),
        include("-isystem", &sdk.join("sdk/include/shared")),
        include("-isystem", &sdk.join("sdk/include/um")),
    ];
    // Some headers include these names in upper case. File names on Linux are case-sensitive.
    let redirects = [
        Unsaved::new(src.join("WINDOWS.H"), "#include <windows.h>\n"),
        Unsaved::new(src.join("STDIO.H"), "#include <stdio.h>\n"),
    ];
    // The compiler resolves the type of each global from its definition.
    let definitions: Vec<&str> = markers
        .iter()
        .filter_map(|marker| marker.definition.as_deref())
        .collect();
    let layouts = layouts::parse(&arguments, &redirects, &source, &definitions)?;

    let mut symbols = BTreeMap::new();
    let mut global_types = layouts.globals.into_iter();
    for marker in markers {
        let symbol = Symbol {
            kind: marker.kind,
            address: marker.address,
            ty: match marker.definition {
                Some(_) => global_types.next().flatten(),
                None => None,
            },
        };
        if symbols.insert(marker.name.clone(), symbol).is_some() {
            return Err(format!("two markers have the name {}", marker.name).into());
        }
    }

    let source = Source {
        decomp_commit: commit(decomp)?,
    };
    let table = SymbolTable {
        build: Build {
            label: "us".to_string(),
            sha256: SHA256.to_string(),
            image_base: IMAGE_BASE,
        },
        source: source.clone(),
        symbols,
    };
    let types = TypeTable {
        source,
        types: layouts.types,
    };
    let data = crate::root().join("data");
    crate::write_json(data.join("symbols/us.json"), &table)?;
    crate::write_json(data.join("types.json"), &types)?;

    let symbols = || table.symbols.values();
    let count = |kind| symbols().filter(|symbol| symbol.kind == kind).count();
    let untyped = |symbol: &&Symbol| symbol.kind == SymbolKind::Global && symbol.ty.is_none();
    println!(
        "data/symbols/us.json: {} global ({} without a type), {} function, {} stub, {} library",
        count(SymbolKind::Global),
        symbols().filter(untyped).count(),
        count(SymbolKind::Function),
        count(SymbolKind::Stub),
        count(SymbolKind::Library),
    );
    println!("data/types.json: {} types", types.types.len());
    Ok(())
}

/// The files in a directory and the directories inside it, sorted by path.
fn files_in(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(files_in(&path)?);
        } else {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// The commit that a checkout is at, with `-dirty` after it if tracked files are changed.
fn commit(checkout: &Path) -> Result<String> {
    let git = Command::new("git")
        .arg("-C")
        .arg(checkout)
        .args(["describe", "--always", "--dirty", "--abbrev=40"])
        // Without this, git names the commit after the nearest annotated tag.
        .arg("--exclude=*")
        .stderr(Stdio::inherit())
        .output()?;
    if !git.status.success() {
        return Err(format!("git describe failed in {}", checkout.display()).into());
    }
    Ok(String::from_utf8(git.stdout)?.trim().to_string())
}
