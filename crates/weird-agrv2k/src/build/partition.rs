//! Keep strongly connected registers together without changing the netlist.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Near-capacity dense Q32 designs need room for logic beside enable groups.
pub fn near_capacity(doc: &Value) -> bool {
    doc["modules"]["top"]["cells"]
        .as_object()
        .is_some_and(|cells| cells.values().filter(|c| c["type"] == "LUT").count() >= 2000)
}

/// Reorder entries only. Register dependencies through up to eight LUT levels
/// drive balanced pair swaps between sixteen-register partitions. The packer
/// can then subdivide these partitions into smaller physical enable groups.
pub fn reorder(doc: &mut Value) -> usize {
    let Some(cells) = doc["modules"]["top"]["cells"].as_object() else {
        return 0;
    };
    let mut drivers = HashMap::new();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, cell) in cells {
        if let Some(conns) = cell["connections"].as_object() {
            for (port, bits) in conns {
                if cell["port_directions"][port] == "output" {
                    for bit in bits
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                    {
                        drivers.insert(bit, name.as_str());
                    }
                }
            }
        }
        if cell["type"] == "DFFE" && cell["attributes"].get("BEL").is_none() {
            groups
                .entry(cell["connections"]["EN"].to_string())
                .or_default()
                .push(name.clone());
        }
    }
    let mut orders = HashMap::new();
    let mut changed = 0;
    for group in groups.values().filter(|g| g.len() > 16 && g.len() <= 64) {
        let n = group.len();
        let idx: HashMap<&str, usize> = group
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        let mut weights = vec![vec![0i32; n]; n];
        for (i, name) in group.iter().enumerate() {
            let mut todo: Vec<_> = cells[name]["connections"]["D"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .map(|b| (b, 0))
                .collect();
            let mut seen = HashSet::new();
            let mut found = HashSet::new();
            while let Some((bit, depth)) = todo.pop() {
                if depth > 8 || !seen.insert(bit) {
                    continue;
                }
                let Some(&driver) = drivers.get(&bit) else {
                    continue;
                };
                if let Some(&j) = idx.get(driver) {
                    found.insert(j);
                    continue;
                }
                let c = &cells[driver];
                if (c["type"] == "LUT" || c["type"] == "$buf")
                    && let Some(conns) = c["connections"].as_object()
                {
                    for (p, bits) in conns {
                        if c["port_directions"][p] == "input" {
                            todo.extend(
                                bits.as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(Value::as_i64)
                                    .map(|b| (b, depth + 1)),
                            );
                        }
                    }
                }
            }
            for j in found {
                if i != j {
                    weights[i][j] += 1;
                    weights[j][i] += 1;
                }
            }
        }
        let mut assignment: Vec<_> = (0..n).map(|i| i / 16).collect();
        for _ in 0..n * n {
            let mut best = 0;
            let mut pair = None;
            for i in 0..n {
                for j in 0..i {
                    let (ai, aj) = (assignment[i], assignment[j]);
                    if ai == aj {
                        continue;
                    }
                    let gain: i32 = (0..n)
                        .filter(|&k| k != i && k != j)
                        .map(|k| {
                            (weights[i][k] - weights[j][k])
                                * if assignment[k] == aj {
                                    1
                                } else if assignment[k] == ai {
                                    -1
                                } else {
                                    0
                                }
                        })
                        .sum();
                    if gain > best {
                        best = gain;
                        pair = Some((i, j));
                    }
                }
            }
            let Some((i, j)) = pair else { break };
            assignment.swap(i, j);
        }
        let mut indices: Vec<_> = (0..n).collect();
        indices.sort_by_key(|&i| assignment[i]);
        for (old, i) in group.iter().zip(indices) {
            changed += usize::from(old != &group[i]);
            orders.insert(old.as_str(), group[i].as_str());
        }
    }
    let reordered: Map<String, Value> = cells
        .keys()
        .map(|name| {
            let target = orders.get(name.as_str()).copied().unwrap_or(name);
            (target.to_string(), cells[target].clone())
        })
        .collect();
    doc["modules"]["top"]["cells"] = Value::Object(reordered);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partition_keeps_every_cell_and_connection_and_groups_connected_pairs() {
        let mut cells = Map::new();
        // Every register in the first half depends on one in the second half.
        for i in 0..32 {
            cells.insert(
                format!("ff{i}"),
                json!({"type":"DFFE", "attributes":{},
                "connections":{"D":[100+(i+16)%32],"Q":[100+i],"EN":[1]},
                "port_directions":{"D":"input","Q":"output","EN":"input"}}),
            );
        }
        let mut doc = json!({"modules":{"top":{"cells":cells}}});
        let before = doc["modules"]["top"]["cells"].clone();
        assert!(reorder(&mut doc) > 0);
        let after = doc["modules"]["top"]["cells"].as_object().unwrap();
        assert_eq!(before.as_object().unwrap().len(), after.len());
        for (name, cell) in before.as_object().unwrap() {
            assert_eq!(after[name], *cell);
        }
        let order: HashMap<_, _> = after
            .keys()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i / 16))
            .collect();
        for i in 0..16 {
            assert_eq!(
                order[format!("ff{i}").as_str()],
                order[format!("ff{}", i + 16).as_str()]
            );
        }
        let mut again = json!({"modules":{"top":{"cells":before}}});
        reorder(&mut again);
        assert_eq!(doc.to_string(), again.to_string());
    }

    #[test]
    fn explicitly_placed_registers_are_not_reordered() {
        let mut cells = Map::new();
        for i in 0..32 {
            cells.insert(format!("ff{i}"),json!({"type":"DFFE","attributes":{"BEL":format!("X14Y8_SLICE{i}")},"connections":{"EN":[1]}}));
        }
        let mut doc = json!({"modules":{"top":{"cells":cells}}});
        let before = doc.to_string();
        assert_eq!(reorder(&mut doc), 0);
        assert_eq!(before, doc.to_string());
    }
}
