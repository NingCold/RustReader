use super::*;
#[cfg(test)]
mod tests;

// ISO 32000-1 §12.3.2.3: /name looks in the catalog's /Dests dictionary;
// (name) looks in /Names/Dests. Equal bytes do not imply equal destinations.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    Name(Vec<u8>),
    String(Vec<u8>),
}
pub(super) type NamedDestinations = BTreeMap<Key, Object>;

fn read_tree(
    doc: &Document,
    node: &Object,
    names: &mut NamedDestinations,
    visited: &mut BTreeSet<ObjectId>,
) -> Result<()> {
    if let Ok(id) = node.as_reference()
        && !visited.insert(id)
    {
        return Err("目的地名称树包含循环或重复节点。".into());
    }
    let node = resolved(doc, node)?.as_dict()?;
    if let Ok(entries) = node.get(b"Names") {
        let entries = resolved(doc, entries)?.as_array()?;
        if entries.len() % 2 != 0 || node.has(b"Kids") {
            return Err("目的地名称树节点结构不正确。".into());
        }
        for [name, destination] in entries.as_chunks::<2>().0 {
            let key = Key::String(resolved(doc, name)?.as_str()?.to_vec());
            if names.insert(key, destination.clone()).is_some() {
                return Err("目的地名称树中存在重复的键。".into());
            }
        }
    } else if let Ok(kids) = node.get(b"Kids") {
        for kid in resolved(doc, kids)?.as_array()? {
            read_tree(doc, kid, names, visited)?;
        }
    }
    Ok(())
}

pub(super) fn named_destinations(doc: &Document) -> Result<NamedDestinations> {
    let mut names = BTreeMap::new();
    let cat = doc.catalog()?;
    if let Ok(legacy) = cat.get(b"Dests") {
        for (key, value) in resolved(doc, legacy)?.as_dict()? {
            names.insert(Key::Name(key.clone()), value.clone());
        }
    }
    if let Ok(dictionary) = cat.get(b"Names")
        && let Ok(tree) = resolved(doc, dictionary)?.as_dict()?.get(b"Dests")
    {
        read_tree(doc, tree, &mut names, &mut BTreeSet::new())?;
    }
    Ok(names)
}

pub(super) fn destination_array<'a>(
    doc: &'a Document,
    mut value: &'a Object,
    names: &'a NamedDestinations,
    seen: &mut BTreeSet<Key>,
) -> Result<Vec<Object>> {
    let mut refs = BTreeSet::new();
    loop {
        if let Object::Reference(id) = value
            && !refs.insert(*id)
        {
            return Err("目的地引用存在循环。".into());
        }
        let key = match resolved(doc, value)? {
            Object::Array(array) => return Ok(array.clone()),
            Object::Dictionary(dict) => {
                value = dict.get(b"D")?;
                continue;
            }
            Object::Name(key) => Key::Name(key.clone()),
            Object::String(key, _) => Key::String(key.clone()),
            _ => return Err("不支持的内部目的地，不能安全整理。".into()),
        };
        value = names
            .get(&key)
            .ok_or("对应的目的地字典或名称树中没有此目标。")?;
        if !seen.insert(key) {
            return Err("命名目的地存在循环。".into());
        }
    }
}

// Copy-on-write: an unrelated name tree may share a dictionary/leaf.
fn store_like(doc: &mut Document, original: &Object, dict: Dictionary) -> Object {
    if matches!(original, Object::Reference(_)) {
        doc.add_object(dict).into()
    } else {
        dict.into()
    }
}
struct Branch {
    object: Object,
    limits: Option<[Object; 2]>,
    changed: bool,
}
// read_tree already checked the structure. Preserve unaffected branches,
// original byte-string keys/values and unknown fields; update only actual bounds.
fn prune_tree(
    doc: &mut Document,
    node: &Object,
    gone: &BTreeSet<Vec<u8>>,
    root: bool,
) -> Result<Branch> {
    let mut dict = resolved(doc, node)?.as_dict()?.clone();
    let mut limits: Option<[Object; 2]> = None;
    let mut changed = false;
    let mut add = |first: &Object, last: &Object| {
        if let Some(range) = &mut limits {
            range[1] = last.clone();
        } else {
            limits = Some([first.clone(), last.clone()]);
        }
    };
    if let Ok(entries) = dict.get(b"Names") {
        let mut retained = Vec::new();
        for pair in resolved(doc, entries)?.as_array()?.as_chunks::<2>().0 {
            let key = resolved(doc, &pair[0])?;
            if gone.contains(key.as_str()?) {
                changed = true;
            } else {
                add(key, key);
                retained.extend_from_slice(pair);
            }
        }
        if changed {
            dict.set("Names", retained);
        }
    } else if let Ok(kids) = dict.get(b"Kids") {
        let kids = resolved(doc, kids)?.as_array()?.clone();
        let mut retained = Vec::with_capacity(kids.len());
        for kid in kids {
            let branch = prune_tree(doc, &kid, gone, false)?;
            changed |= branch.changed;
            if let Some([first, last]) = branch.limits {
                add(&first, &last);
                retained.push(branch.object);
            } else if !branch.changed {
                retained.push(kid);
            }
        }
        if changed {
            dict.set("Kids", retained);
        }
    }
    let object = if changed && limits.is_some() {
        if (!root || dict.has(b"Limits"))
            && let Some(range) = &limits
        {
            dict.set("Limits", range.to_vec());
        }
        store_like(doc, node, dict)
    } else {
        node.clone()
    };
    Ok(Branch {
        object,
        limits,
        changed,
    })
}

pub(super) fn trim(
    doc: &mut Document,
    names: &NamedDestinations,
    removed: &BTreeSet<ObjectId>,
) -> Result<usize> {
    let (mut legacy, mut modern) = (BTreeSet::new(), BTreeSet::new());
    for (key, value) in names {
        if removed.contains(&target(doc, value, names)?) {
            match key {
                Key::Name(bytes) => legacy.insert(bytes.clone()),
                Key::String(bytes) => modern.insert(bytes.clone()),
            };
        }
    }
    if !legacy.is_empty() {
        let original = doc.catalog()?.get(b"Dests")?.clone();
        let mut dict = resolved(doc, &original)?.as_dict()?.clone();
        for name in &legacy {
            dict.remove(name);
        }
        if dict.is_empty() {
            doc.catalog_mut()?.remove(b"Dests");
        } else {
            let value = store_like(doc, &original, dict);
            doc.catalog_mut()?.set("Dests", value);
        }
    }
    if !modern.is_empty() {
        let original = doc.catalog()?.get(b"Names")?.clone();
        let mut dict = resolved(doc, &original)?.as_dict()?.clone();
        let branch = prune_tree(doc, dict.get(b"Dests")?, &modern, true)?;
        if branch.limits.is_some() {
            dict.set("Dests", branch.object);
        } else {
            dict.remove(b"Dests");
        }
        let value = store_like(doc, &original, dict);
        doc.catalog_mut()?.set("Names", value);
    }
    Ok(legacy.len() + modern.len())
}
