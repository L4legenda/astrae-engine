//! Copy untouched FBX records verbatim. Refuse the edit if the wire layout
//! cannot be matched exactly to the ordered nodes returned by ufbx.
use super::{Edit, Edits};
use anyhow::{Context, Result, ensure};
use ufbx::{DomNode, Metadata};

const INVALID: &str = "Неподдерживаемая структура FBX";

pub(super) fn rewrite(
    input: &[u8],
    root: &DomNode,
    meta: &Metadata,
    mut edits: Edits,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    if meta.ascii {
        ascii(input, root, &mut edits, &mut out)?;
    } else {
        let width = if meta.version >= 7500 { 8 } else { 4 };
        ensure!(
            input.starts_with(b"Kaydara FBX Binary  \0\x1a\0") && input.len() >= 27,
            INVALID
        );
        out.extend_from_slice(&input[..27]);
        let mut pos = 27;
        for node in &root.children {
            pos = binary(input, pos, width, node, &mut edits, &mut out)?;
        }
        let end = pos + 3 * width + 1;
        let null = input.get(pos..end).context(INVALID)?;
        ensure!(null.iter().all(|&b| b == 0), INVALID);
        out.extend_from_slice(null);
        let footer = &input[end..];
        // The version word follows a 16-byte ID, four zeros and 1..16
        // padding bytes. Re-align it after shrinking the object records.
        if (160..=176).contains(&footer.len()) && (input.len() - 140).is_multiple_of(16) {
            let version = footer.len() - 140;
            ensure!(
                footer[16..version].iter().all(|&b| b == 0)
                    && footer[version..version + 4] == meta.version.to_le_bytes(),
                INVALID
            );
            out.extend_from_slice(&footer[..20]);
            out.resize((out.len() + 1).next_multiple_of(16), 0);
            out.extend_from_slice(&footer[version..]);
        } else {
            out.extend_from_slice(footer);
        }
    }
    ensure!(edits.is_empty(), INVALID);
    Ok(out)
}

// Each record stores an absolute end offset, even within unchanged subtrees.
fn binary(
    input: &[u8],
    pos: usize,
    width: usize,
    node: &DomNode,
    edits: &mut Edits,
    out: &mut Vec<u8>,
) -> Result<usize> {
    let number = |at| -> Result<usize> {
        let mut word = [0; 8];
        word[..width].copy_from_slice(input.get(at..at + width).context(INVALID)?);
        Ok(usize::try_from(u64::from_le_bytes(word))?)
    };
    let end = number(pos)?;
    let len = number(pos + 2 * width)?;
    let start = pos + 3 * width + 1;
    let props = start + *input.get(start - 1).context(INVALID)? as usize;
    let mut child = props.checked_add(len).context(INVALID)?;
    ensure!(
        child <= end && end <= input.len() && &input[start..props] == node.name.as_bytes(),
        INVALID
    );
    let offset = out.len();
    match edits.remove(&std::ptr::from_ref(node)) {
        Some(Edit::Drop) => return Ok(end),
        Some(Edit::Count(count)) => {
            ensure!(len == 5 && input[props] == b'I', INVALID);
            out.extend_from_slice(&input[pos..props + 1]);
            out.extend_from_slice(&count.to_le_bytes());
        }
        None => out.extend_from_slice(&input[pos..child]),
    }
    for nested in &node.children {
        child = binary(input, child, width, nested, edits, out)?;
    }
    let tail = input.get(child..end).context(INVALID)?;
    ensure!(
        tail.is_empty() || (tail.len() == 3 * width + 1 && tail.iter().all(|&b| b == 0)),
        INVALID
    );
    out.extend_from_slice(tail);
    let new_end = (out.len() as u64).to_le_bytes();
    out[offset..offset + width].copy_from_slice(&new_end[..width]);
    Ok(end)
}

// Limit ASCII edits to the structural records. Everything inside mesh,
// array and curve bodies is copied as one opaque slice.
fn ascii(input: &[u8], parent: &DomNode, edits: &mut Edits, out: &mut Vec<u8>) -> Result<()> {
    let mut pos = 0;
    for node in &parent.children {
        let gap = pos;
        while let Some(&b) = input.get(pos) {
            if b == b';' {
                while pos < input.len() && input[pos] != b'\n' {
                    pos += 1;
                }
            } else if b.is_ascii_whitespace() {
                pos += 1;
            } else {
                break;
            }
        }
        out.extend_from_slice(&input[gap..pos]);
        let begin = pos;
        while pos < input.len() && input[pos] != b':' {
            pos += 1;
        }
        ensure!(
            pos < input.len() && input[begin..pos].trim_ascii() == node.name.as_bytes(),
            INVALID
        );
        pos += 1;
        let props = pos;
        let mut open = None;
        let mut depth = 0;
        let mut quoted = false;
        while pos < input.len() {
            let b = input[pos];
            if b == b'"' {
                quoted = !quoted;
            } else if !quoted {
                match b {
                    b'{' => {
                        if depth == 0 {
                            open = Some(pos);
                        }
                        depth += 1;
                    }
                    b'}' => {
                        ensure!(depth > 0, INVALID);
                        depth -= 1;
                        if depth == 0 {
                            pos += 1;
                            break;
                        }
                    }
                    b'\n' | b'\r' | b';' if depth == 0 => break,
                    b';' => {
                        while pos < input.len() && input[pos] != b'\n' {
                            pos += 1;
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            pos += 1;
        }
        ensure!(!quoted && depth == 0, INVALID);
        match edits.remove(&std::ptr::from_ref(node)) {
            Some(Edit::Drop) => {}
            Some(Edit::Count(n)) => {
                ensure!(open.is_none(), INVALID);
                out.extend_from_slice(&input[begin..props]);
                out.extend_from_slice(format!(" {n}").as_bytes());
            }
            None if matches!(
                node.name.as_ref(),
                "Objects"
                    | "Connections"
                    | "Definitions"
                    | "ObjectType"
                    | "Takes"
                    | "Documents"
                    | "Document"
            ) || (parent.name == "Document" && node.name == "Properties70") =>
            {
                let head = open.context(INVALID)? + 1;
                out.extend_from_slice(&input[begin..head]);
                ascii(&input[head..pos - 1], node, edits, out)?;
                out.push(b'}');
            }
            None => out.extend_from_slice(&input[begin..pos]),
        }
    }
    out.extend_from_slice(&input[pos..]);
    Ok(())
}
