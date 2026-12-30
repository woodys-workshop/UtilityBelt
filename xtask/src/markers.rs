//! The address markers in the decompilation source.
//!
//! A marker is a comment line above a definition, in the form that reccmp reads:
//! `// GLOBAL: TOY2 0x0052F300`. Text after the address is ignored.

use belt_data::SymbolKind;

#[derive(Debug, PartialEq, Eq)]
pub struct Marker {
    pub kind: SymbolKind,
    pub address: u32,
    /// Fully qualified.
    pub name: String,
    /// For a global defined in code: a line of C++ that defines it inside its namespaces,
    /// without the initialiser.
    pub definition: Option<String>,
}

/// Finds the markers in the text of one source file. Errors start with the line number.
///
/// The decompilation is formatted by clang-format: the contents of a namespace are one tab
/// deeper than the namespace and braces have their own lines. The number of tabs before a
/// `namespace` line or a closing brace is therefore the number of namespaces around it.
/// A marker with fewer tabs than that is in a file with another layout, and is an error.
pub fn scan(source: &str) -> Result<Vec<Marker>, String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut namespaces: Vec<&str> = Vec::new();
    let mut markers = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let text = line.trim_start_matches('\t');
        let depth = line.len() - text.len();
        let mut words = text.split_whitespace();
        match (words.next(), words.next(), words.next(), words.next()) {
            (Some("namespace"), name, ..) => {
                namespaces.truncate(depth);
                namespaces.push(name.unwrap_or_default());
            }
            (Some("}"), None, ..) => namespaces.truncate(depth),
            (Some("//"), Some(kind), Some("TOY2"), Some(address)) => {
                let kind = match kind {
                    "GLOBAL:" => SymbolKind::Global,
                    "FUNCTION:" => SymbolKind::Function,
                    "STUB:" => SymbolKind::Stub,
                    "LIBRARY:" => SymbolKind::Library,
                    _ => continue,
                };
                let marker = if depth < namespaces.len() {
                    Err("marker indented less than its namespaces".to_string())
                } else {
                    marker(kind, address, &namespaces, &lines[index + 1..])
                };
                markers.push(marker.map_err(|problem| format!("{}: {problem}", index + 1))?);
            }
            _ => {}
        }
    }
    Ok(markers)
}

/// Reads one marker: its kind and the text of its address, the namespaces around it and the
/// lines after it.
fn marker(
    kind: SymbolKind,
    address: &str,
    namespaces: &[&str],
    rest: &[&str],
) -> Result<Marker, String> {
    // Two markers have a semicolon after the address.
    let address = address
        .strip_prefix("0x")
        .and_then(|digits| u32::from_str_radix(digits.trim_end_matches(';'), 16).ok())
        .ok_or("bad address in the marker")?;

    // The C runtime has no code in the decompilation. A comment gives the name.
    if let Some(name) = rest.first().and_then(|next| next.trim().strip_prefix("//")) {
        let name = name.trim().to_string();
        return Ok(Marker {
            kind,
            address,
            name,
            definition: None,
        });
    }

    let end: &[char] = match kind {
        SymbolKind::Global => &['=', ';'],
        _ => &['('],
    };
    let declaration = declaration(rest, end).ok_or("no declaration after the marker")?;
    let name = declared_name(&declaration);
    if name.is_empty() {
        return Err("no name in the declaration after the marker".to_string());
    }
    let definition = (kind == SymbolKind::Global).then(|| {
        let open: String = namespaces
            .iter()
            .map(|name| format!("namespace {name} {{ "))
            .collect();
        format!("{open}{declaration};{}", " }".repeat(namespaces.len()))
    });
    let name = [namespaces, &[name]].concat().join("::");
    Ok(Marker {
        kind,
        address,
        name,
        definition,
    })
}

/// The text from the start of `lines` to the first of the `end` characters, as one line.
fn declaration(lines: &[&str], end: &[char]) -> Option<String> {
    let mut declaration = String::new();
    for line in lines {
        match line.find(end) {
            Some(at) => {
                declaration += line[..at].trim();
                return Some(declaration);
            }
            None => {
                declaration += line.trim();
                declaration.push(' ');
            }
        }
    }
    None
}

/// The name that a declaration declares, with its qualifier: the identifier before the first
/// `[` or `)`, or else the last one. `char* (*Font::DrawText)(char* string)` declares
/// `Font::DrawText`.
fn declared_name(declaration: &str) -> &str {
    let head = declaration.split(['[', ')']).next().unwrap_or_default();
    head.trim_end()
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
        .next()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "\
// GLOBAL: TOY2 0x00500000
int32_t g_plain;

namespace Toy2
{
\tnamespace Game
\t{
\t\t// FUNCTION: TOY2 0x00401000 [MATCHED]
\t\tvoid MainLoop()
\t\t{
\t\t\t// GLOBAL: TOY2 0x00500004
\t\t\tstatic int32_t g_calls = 1;
\t\t}
\t}

\t// GLOBAL: TOY2 0x00500008;
\tCreatureActor g_levelActors[64];

\t// GLOBAL: TOY2 0x0050000C
\tTokenTableEntry g_table
\t\t[2] = { { 1, 2 }, { 3, 4 } };

\t// GLOBAL: TOY2 0x00500010
\tchar* (*Font::DrawText)(char* string) = Font::DrawTextString;

\t// STUB: TOY2 0x00401010
\tHRESULT WINAPI
\tFont::Draw(char* text, int32_t count)
\t{
\t}
}

// LIBRARY: TOY2 0x004CEB00
// __fpmath

// GLOBAL: TOY2 0x00E4ED1C
// __crtheap
";

    fn marker(kind: SymbolKind, address: u32, name: &str, definition: Option<&str>) -> Marker {
        Marker {
            kind,
            address,
            name: name.to_string(),
            definition: definition.map(str::to_string),
        }
    }

    #[test]
    fn finds_markers() {
        use SymbolKind::{Function, Global, Library, Stub};
        let expected = [
            marker(Global, 0x0050_0000, "g_plain", Some("int32_t g_plain;")),
            marker(Function, 0x0040_1000, "Toy2::Game::MainLoop", None),
            marker(
                Global,
                0x0050_0004,
                "Toy2::Game::g_calls",
                Some("namespace Toy2 { namespace Game { static int32_t g_calls; } }"),
            ),
            marker(
                Global,
                0x0050_0008,
                "Toy2::g_levelActors",
                Some("namespace Toy2 { CreatureActor g_levelActors[64]; }"),
            ),
            marker(
                Global,
                0x0050_000C,
                "Toy2::g_table",
                Some("namespace Toy2 { TokenTableEntry g_table [2]; }"),
            ),
            marker(
                Global,
                0x0050_0010,
                "Toy2::Font::DrawText",
                Some("namespace Toy2 { char* (*Font::DrawText)(char* string); }"),
            ),
            marker(Stub, 0x0040_1010, "Toy2::Font::Draw", None),
            marker(Library, 0x004C_EB00, "__fpmath", None),
            marker(Global, 0x00E4_ED1C, "__crtheap", None),
        ];
        assert_eq!(scan(SOURCE).unwrap(), expected);
    }

    #[test]
    fn rejects_broken_markers() {
        let address = scan("// GLOBAL: TOY2 52F300\nint32_t g_x;\n").unwrap_err();
        assert_eq!(address, "1: bad address in the marker");
        let declaration = scan("\n// FUNCTION: TOY2 0x00401000\nvoid Unfinished\n").unwrap_err();
        assert_eq!(declaration, "2: no declaration after the marker");
        let layout = scan("namespace A\n{\n// GLOBAL: TOY2 0x00500000\nint g;\n}\n").unwrap_err();
        assert_eq!(layout, "3: marker indented less than its namespaces");
    }
}
