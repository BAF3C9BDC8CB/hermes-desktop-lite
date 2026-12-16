use super::{digest, normalized};
use crate::gateway::Gateway;
use std::{ops::Range, path::PathBuf};

pub(super) fn baseline(gateway: &Gateway, profile: &str, name: &str) -> Option<PathBuf> {
    let key = digest(&serde_json::to_string(&(gateway.device_key(), profile, name)).ok()?);
    Some(
        crate::settings::Settings::config_dir()
            .ok()?
            .join("skill-bases")
            .join(key),
    )
}

pub(super) fn remember(path: Option<&PathBuf>, bundled: &str) {
    let Some(path) = path else { return };
    if std::fs::read_to_string(path).ok().as_deref() == Some(bundled) {
        return;
    }
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_ok()
        && let Ok(mut temp) = tempfile::NamedTempFile::new_in(dir)
    {
        use std::io::Write;
        if temp.write_all(bundled.as_bytes()).is_ok() {
            let _ = temp.persist(path);
        }
    }
}

#[derive(PartialEq)]
struct Hunk {
    span: Range<usize>,
    lines: Vec<String>,
}
fn changes(base: &str, other: &str) -> Vec<Hunk> {
    let diff = similar::TextDiff::from_lines(base, other);
    diff.ops()
        .iter()
        .filter(|op| op.tag() != similar::DiffTag::Equal)
        .map(|op| Hunk {
            span: op.old_range(),
            lines: diff.new_slices()[op.new_range()]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        })
        .collect()
}

/// Merge independent edits only. Deletions, inserts and changes sharing a boundary
/// must never silently erase profile-specific instructions.
pub(super) fn merge(base: &str, edited: &str, bundled: &str) -> Option<String> {
    if base.len().max(edited.len()).max(bundled.len()) > 256 * 1024 {
        return None;
    }
    let base = normalized(base);
    let edited = normalized(edited);
    let bundled = normalized(bundled);
    let name = |s: &str| {
        s.lines()
            .take(12)
            .find(|l| l.starts_with("name:"))
            .map(str::to_owned)
    };
    if name(&base).is_none() || name(&base) != name(&edited) || name(&base) != name(&bundled) {
        return None;
    }
    let mut patches = changes(&base, &edited);
    for h in changes(&base, &bundled) {
        if patches.contains(&h) {
            continue;
        }
        if patches.iter().any(|p| {
            p.span.start == h.span.start || (p.span.start < h.span.end && h.span.start < p.span.end)
        }) {
            return None;
        }
        patches.push(h)
    }
    patches.sort_by_key(|h| h.span.start);
    let mut lines = base
        .split_inclusive('\n')
        .map(String::from)
        .collect::<Vec<_>>();
    for h in patches.into_iter().rev() {
        lines.splice(h.span, h.lines);
    }
    Some(lines.concat())
}
