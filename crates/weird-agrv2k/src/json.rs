//! JSON netlists: nextpnr's generic frontend (`frontend_base.h` over
//! `json_frontend.cc`), `BaseCtx::attributesToArchInfo` and `jsonwrite.cc`.

use crate::collections::Dict;
use crate::ctx::{CellIdx, Ctx, HierarchicalCell, NetIdx, Port, PortRef, Strength};
use crate::device::PortType;
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;

/// The nextpnr version the reference outputs were written by.
pub const NEXTPNR_VERSION: &str = "nextpnr-0.10-82-g2b560ad0";

/// How [`read_json`] reads its input.
#[derive(Clone, Copy, Debug, Default)]
pub struct ImportOptions {
    /// Read a file written by nextpnr (or [`write_json`]) so that writing it
    /// back reproduces it byte for byte. nextpnr's own re-import is lossy: it
    /// visits keys sorted, drops unconnected ports and top-level ports, turns
    /// dummy bits into `$frontend$` nets, skips unconnected nets and reverses
    /// `ROUTING`. Checkpoint mode instead keeps file order, keeps all of
    /// those, and records the bit numbering for [`WriteOptions`].
    pub checkpoint: bool,
    /// Skip bels, wires and pips missing from the device instead of failing.
    pub tolerate_unknown_names: bool,
}

/// What [`read_json`] learnt besides the netlist.
#[derive(Clone, Debug, Default)]
pub struct Imported {
    /// Options that make [`write_json`] reproduce a checkpoint; defaults otherwise.
    pub write: WriteOptions,
    /// Bel, wire and pip names that were not found and skipped.
    pub unknown_names: Vec<String>,
}

/// Options for [`Ctx::attributes_to_arch_info`].
#[derive(Clone, Copy, Debug, Default)]
pub struct ArchInfoOptions {
    /// Skip bels, wires and pips missing from the device instead of failing.
    pub tolerate_unknown_names: bool,
    /// Bind `ROUTING` entries last to first, so the net's wire order (and the
    /// regenerated attribute) matches the string; nextpnr binds first to last.
    pub keep_routing_order: bool,
}

/// Options for [`write_json`].
#[derive(Clone, Debug)]
pub struct WriteOptions {
    /// The `creator` string.
    pub creator: String,
    /// Bit numbers to use instead of interned-name indices.
    pub numbering: Option<IdNumbering>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            creator: format!("Next Generation Place and Route (Version {NEXTPNR_VERSION})"),
            numbering: None,
        }
    }
}

/// The netlist bit number of each name, as nextpnr's `IdString` indices
/// were when it wrote a file. Unlisted names are numbered past them.
#[derive(Clone, Debug, Default)]
pub struct IdNumbering {
    /// Number of each name.
    pub index: HashMap<Id, i64>,
    /// One less than the first dummy bit number used for unconnected bits.
    pub dummy_base: Option<i64>,
}

/// Import a Yosys (or nextpnr) JSON netlist into `ctx` as nextpnr's JSON
/// frontend does, then bind recorded placement and routing.
pub fn read_json(ctx: &mut Ctx, text: &str, opts: &ImportOptions) -> Result<Imported> {
    let root: Value = serde_json::from_str(text).context("failed to parse JSON file")?;
    let Some(modules) = root.get("modules") else {
        bail!("JSON file doesn't look like a netlist (doesn't contain \"modules\" key)");
    };
    let mut fe = Frontend {
        ctx,
        checkpoint: opts.checkpoint,
        mods: Dict::new(),
        mod_refs: HashMap::new(),
        top: Id::NONE,
        net_flatindex: Vec::new(),
        net_old_indices: Vec::new(),
        const_autoidx: 0,
        numbering: HashMap::new(),
        min_dummy: None,
    };
    fe.find_top_module(modules)?;
    let top = fe.top;
    let top_name = fe.ctx.s(top).to_string();
    let mut m = HierModuleState {
        is_toplevel: true,
        path: top,
        ..Default::default()
    };
    fe.ctx.top_module = top;
    let data = fe.mod_refs[top_name.as_str()];
    fe.import_module(&mut m, &top_name, &top_name, data)?;
    let unknown_names = fe.ctx.attributes_to_arch_info(ArchInfoOptions {
        tolerate_unknown_names: opts.tolerate_unknown_names,
        keep_routing_order: opts.checkpoint,
    })?;
    let mut write = WriteOptions::default();
    if opts.checkpoint {
        if let Some(c) = root.get("creator").and_then(Value::as_str) {
            write.creator = c.to_string();
        }
        write.numbering = Some(IdNumbering {
            index: fe.numbering,
            dummy_base: fe.min_dummy.map(|d| d - 1),
        });
    }
    Ok(Imported {
        write,
        unknown_names,
    })
}

#[derive(Default)]
struct ModuleInfo {
    is_top: bool,
    is_blackbox: bool,
    is_whitebox: bool,
    instantiated_celltypes: Dict<Id, ()>,
}

impl ModuleInfo {
    fn is_box(&self) -> bool {
        self.is_blackbox || self.is_whitebox
    }
}

#[derive(Default)]
struct HierModuleState {
    is_toplevel: bool,
    prefix: String,
    parent_path: Id,
    path: Id,
    index_to_net_flatindex: Vec<i32>,
    port_to_bus: Dict<Id, Vec<i32>>,
    net_names: Vec<Vec<String>>,
}

impl HierModuleState {
    fn net_by_idx(&mut self, idx: i32) -> Result<&mut i32> {
        if idx < 0 {
            bail!("negative net index {idx}");
        }
        let idx = idx as usize;
        if idx >= self.index_to_net_flatindex.len() {
            self.index_to_net_flatindex.resize(idx + 1, -1);
        }
        Ok(&mut self.index_to_net_flatindex[idx])
    }
}

struct Frontend<'c, 'j> {
    ctx: &'c mut Ctx,
    checkpoint: bool,
    mods: Dict<Id, ModuleInfo>,
    mod_refs: HashMap<&'j str, &'j Value>,
    top: Id,
    net_flatindex: Vec<NetIdx>,
    net_old_indices: Vec<Vec<usize>>,
    const_autoidx: i32,
    numbering: HashMap<Id, i64>,
    min_dummy: Option<i64>,
}

/// json11's `int_value`.
fn int_value(v: &Value) -> i32 {
    if let Some(i) = v.as_i64() {
        i as i32
    } else {
        v.as_f64().map_or(0, |f| f as i32)
    }
}

fn parse_property(v: &Value) -> Result<Property> {
    if v.is_number() {
        let f = v.as_f64().unwrap_or(f64::NAN);
        if f.fract() != 0.0 || f < i32::MIN as f64 || f > i32::MAX as f64 {
            bail!(
                "Found an out-of-range integer parameter in the JSON file.\n\
                 Please regenerate the input file with an up-to-date version of yosys."
            );
        }
        Ok(Property::int(f as i64, 32))
    } else {
        Ok(Property::from_string(v.as_str().unwrap_or("")))
    }
}

fn lookup_portdir(dir: &str) -> Result<PortType> {
    match dir {
        "input" => Ok(PortType::In),
        "inout" => Ok(PortType::Inout),
        "output" => Ok(PortType::Out),
        _ => bail!("invalid json port direction: '{dir}'"),
    }
}

fn port_dir(port: &Value) -> Result<PortType> {
    lookup_portdir(port.get("direction").and_then(Value::as_str).unwrap_or(""))
}

fn array_offset(v: &Value) -> i32 {
    v.get("offset").map_or(0, int_value)
}

fn is_array_upto(v: &Value) -> bool {
    v.get("upto").is_some_and(|u| int_value(u) != 0)
}

fn bits_of<'j>(v: &'j Value, key: &str) -> &'j [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn bit_constval(b: &Value) -> Result<u8> {
    match b.as_str() {
        Some(s) if s.len() == 1 => Ok(s.as_bytes()[0]),
        _ => bail!("invalid constant bit {b}"),
    }
}

fn bit_signal(b: &Value) -> Result<i32> {
    if !b.is_number() {
        bail!("invalid signal bit {b}");
    }
    Ok(int_value(b))
}

fn get_bit_name(base: &str, index: usize, length: usize, offset: i32, upto: bool) -> String {
    if length == 1 && offset == 0 {
        return base.to_string();
    }
    let real_index = if upto {
        offset + length as i32 - index as i32 - 1
    } else {
        offset + index as i32
    };
    format!("{base}[{real_index}]")
}

impl<'j> Frontend<'_, 'j> {
    /// Object members in json11's order (sorted), or reversed file order in
    /// checkpoint mode so that newest-first dicts iterate in file order.
    fn items(&self, v: Option<&'j Value>) -> Vec<(&'j str, &'j Value)> {
        let Some(obj) = v.and_then(Value::as_object) else {
            return Vec::new();
        };
        let mut items: Vec<_> = obj.iter().map(|(k, v)| (k.as_str(), v)).collect();
        if self.checkpoint {
            items.reverse();
        } else {
            items.sort_unstable_by(|a, b| a.0.cmp(b.0));
        }
        items
    }

    fn id(&mut self, s: &str) -> Id {
        self.ctx.id(s)
    }

    fn find_top_module(&mut self, modules: &'j Value) -> Result<()> {
        for (name, module) in self.items(Some(modules)) {
            let mod_id = self.id(name);
            self.mod_refs.entry(name).or_insert(module);
            let mut mi = ModuleInfo::default();
            for (attr, value) in self.items(module.get("attributes")) {
                let value = parse_property(value)?;
                match attr {
                    "top" => mi.is_top = value.intval != 0,
                    "blackbox" => mi.is_blackbox = value.intval != 0,
                    "whitebox" => mi.is_whitebox = value.intval != 0,
                    _ => {}
                }
            }
            for (_, cell) in self.items(module.get("cells")) {
                let ty = self.id(cell.get("type").and_then(Value::as_str).unwrap_or(""));
                mi.instantiated_celltypes.insert(ty, ());
            }
            self.mods.insert(mod_id, mi);
        }
        let top_key = self.id("frontend/top");
        if let Some(user_top) = self.ctx.settings.get(&top_key) {
            let user_top = user_top.str.clone();
            let user_top = self.id(&user_top);
            if !self.mods.contains_key(&user_top) {
                bail!("Top module '{}' not found!", self.ctx.s(user_top));
            }
            self.top = user_top;
            return Ok(());
        }
        let mut top_by_attr = Id::NONE;
        for (&name, mi) in self.mods.iter() {
            if mi.is_top && !mi.is_box() {
                if !top_by_attr.is_none() {
                    bail!(
                        "Found multiple modules with (* top *) set (including {} and {}).",
                        self.ctx.s(top_by_attr),
                        self.ctx.s(name)
                    );
                }
                top_by_attr = name;
            }
        }
        if !top_by_attr.is_none() {
            self.top = top_by_attr;
            return Ok(());
        }
        let mut candidate_top: Dict<Id, ()> = Dict::new();
        for (&name, mi) in self.mods.iter() {
            if !mi.is_box() {
                candidate_top.insert(name, ());
            }
        }
        for mi in self.mods.values() {
            for c in mi.instantiated_celltypes.keys() {
                candidate_top.remove(c);
            }
        }
        if candidate_top.len() != 1 {
            let names: Vec<&str> = candidate_top.keys().map(|&c| self.ctx.s(c)).collect();
            bail!(
                "Failed to autodetect top module, please specify using --top (candidates: {names:?})."
            );
        }
        self.top = *candidate_top.keys().next().unwrap();
        Ok(())
    }

    fn unique_name(&mut self, base: &str, suffix: &str, is_net: bool) -> Id {
        let mut incr = 0;
        loop {
            let mut comb = format!("{base}{suffix}");
            if incr > 0 {
                write!(comb, "__unique__{incr}").unwrap();
            }
            let name = self.id(&comb);
            incr += 1;
            let taken = if is_net {
                self.ctx.nets.contains_key(&name) || self.ctx.net_aliases.contains_key(&name)
            } else {
                self.ctx.cells.contains_key(&name)
            };
            if !taken {
                return name;
            }
        }
    }

    fn import_module(
        &mut self,
        m: &mut HierModuleState,
        name: &str,
        ty: &str,
        data: &'j Value,
    ) -> Result<()> {
        assert!(!self.ctx.hierarchy.contains_key(&m.path));
        let hc = HierarchicalCell {
            name: self.id(name),
            ty: self.id(ty),
            parent: m.parent_path,
            fullpath: m.path,
            ..Default::default()
        };
        self.ctx.hierarchy.insert(m.path, hc);
        if !m.is_toplevel {
            self.import_port_connections(m, data)?;
        } else {
            for (port, _) in self.items(data.get("ports")) {
                let port = self.id(port);
                m.port_to_bus.entry_or_default(port);
            }
            for (k, v) in self.items(data.get("attributes")) {
                let k = self.id(k);
                self.ctx.attrs.insert(k, parse_property(v)?);
            }
            for (k, v) in self.items(data.get("settings")) {
                let k = self.id(k);
                self.ctx.settings.insert(k, parse_property(v)?);
            }
        }
        self.import_module_netnames(m, data)?;
        if self.checkpoint && m.is_toplevel {
            self.create_checkpoint_nets(m, data)?;
        }
        self.import_module_cells(m, data)?;
        self.import_net_attrs(m, data)?;
        if m.is_toplevel {
            if self.checkpoint {
                self.import_checkpoint_ports(m, data)?;
            } else {
                self.import_toplevel_ports(m, data)?;
            }
            let synth = self.id("synth");
            self.ctx.settings.insert(synth, Property::int(1, 32));
        }
        Ok(())
    }

    fn prefer_netlabel(&self, m: &HierModuleState, a: &str, b: &str) -> bool {
        let is_port = |s: &str| {
            self.ctx
                .ids
                .lookup(s)
                .is_some_and(|id| m.port_to_bus.contains_key(&id))
        };
        if is_port(a) {
            return true;
        }
        if is_port(b) {
            return false;
        }
        if b.is_empty() {
            return true;
        }
        let count = |s: &str, c: u8| s.bytes().filter(|&x| x == c).count();
        let (ad, bd) = (count(a, b'$'), count(b, b'$'));
        if ad != bd {
            return ad < bd;
        }
        let (ad, bd) = (count(a, b'.'), count(b, b'.'));
        if ad != bd {
            return ad < bd;
        }
        a < b
    }

    fn create_or_get_net(&mut self, m: &mut HierModuleState, idx: i32) -> Result<NetIdx> {
        let midx = *m.net_by_idx(idx)?;
        if midx != -1 {
            return Ok(self.net_flatindex[midx as usize]);
        }
        let names = m
            .net_names
            .get(idx as usize)
            .filter(|n| !n.is_empty())
            .cloned();
        let name = match &names {
            Some(names) => {
                let mut name = &names[0];
                for cand in &names[1..] {
                    if self.prefer_netlabel(m, cand, name) {
                        name = cand;
                    }
                }
                name.clone()
            }
            None => format!("$frontend${idx}"),
        };
        let net_name = self.unique_name(&m.prefix.clone(), &name, true);
        let net = self.ctx.create_net(net_name);
        let flat = self.net_flatindex.len();
        self.ctx.net_mut(net).udata = flat as i32;
        self.net_flatindex.push(net);
        self.net_old_indices.push(Vec::new());
        *m.net_by_idx(idx)? = flat as i32;
        match names {
            Some(names) => {
                for alias in names {
                    let alias = self.id(&alias);
                    self.ctx.net_mut(net).aliases.push(alias);
                    self.ctx.net_aliases.insert(alias, net_name);
                }
            }
            None => {
                self.ctx.net_mut(net).aliases.push(net_name);
                self.ctx.net_aliases.insert(net_name, net_name);
            }
        }
        Ok(net)
    }

    fn import_module_netnames(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for (basename, nn) in self.items(data.get("netnames")) {
            let upto = is_array_upto(nn);
            let offset = array_offset(nn);
            let bits = bits_of(nn, "bits");
            for (i, bit) in bits.iter().enumerate() {
                if bit.is_string() {
                    continue;
                }
                let bit_name = get_bit_name(basename, i, bits.len(), offset, upto);
                let net_bit = bit_signal(bit)?;
                let mapped = *m.net_by_idx(net_bit)?;
                if mapped == -1 {
                    let net_bit = net_bit as usize;
                    if net_bit >= m.net_names.len() {
                        m.net_names.resize(net_bit + 1, Vec::new());
                    }
                    m.net_names[net_bit].push(bit_name);
                } else {
                    let ni = self.net_flatindex[mapped as usize];
                    let alias = self.id(&format!("{}{bit_name}", m.prefix));
                    if self.ctx.net_aliases.contains_key(&alias) {
                        continue;
                    }
                    let name = self.ctx.net(ni).name;
                    self.ctx.net_aliases.insert(alias, name);
                    self.ctx.net_mut(ni).aliases.push(alias);
                }
            }
        }
        Ok(())
    }

    /// Create every named net up front, in file order, and record its number.
    fn create_checkpoint_nets(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for (basename, nn) in self.items(data.get("netnames")) {
            let bits = bits_of(nn, "bits");
            for bit in bits.iter().filter(|b| !b.is_string()) {
                let bit = bit_signal(bit)?;
                self.create_or_get_net(m, bit)?;
            }
            if let [bit] = bits
                && let Some(bit) = bit.as_i64()
            {
                let name = self.id(basename);
                self.numbering.insert(name, bit);
            }
        }
        Ok(())
    }

    fn import_net_attrs(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for (_, nn) in self.items(data.get("netnames")) {
            for bit in bits_of(nn, "bits") {
                if bit.is_string() {
                    continue;
                }
                let mapped = *m.net_by_idx(bit_signal(bit)?)?;
                if mapped != -1 {
                    let ni = self.net_flatindex[mapped as usize];
                    for (k, v) in self.items(nn.get("attributes")) {
                        let k = self.id(k);
                        let v = parse_property(v)?;
                        self.ctx.net_mut(ni).attrs.insert(k, v);
                    }
                }
            }
        }
        Ok(())
    }

    fn create_constant_net(
        &mut self,
        m: &HierModuleState,
        name_hint: &str,
        constval: u8,
    ) -> Result<NetIdx> {
        let name = self.unique_name(&m.prefix, name_hint, true);
        let net = self.ctx.create_net(name);
        self.add_constant_driver(m, net, constval)?;
        Ok(net)
    }

    fn import_leaf_cell(
        &mut self,
        m: &mut HierModuleState,
        name: &str,
        cd: &'j Value,
    ) -> Result<()> {
        let cell_type = cd.get("type").and_then(Value::as_str).unwrap_or("");
        if matches!(cell_type, "$scopeinfo" | "$print" | "$check") {
            return Ok(());
        }
        let inst_name = self.unique_name(&m.prefix, name, false);
        let local = self.id(name);
        let hc = self.ctx.hierarchy.get_mut(&m.path).unwrap();
        hc.leaf_cells_by_gname.insert(inst_name, local);
        hc.leaf_cells.insert(local, inst_name);
        let ty = self.id(cell_type);
        let ci = self.ctx.create_cell(inst_name, ty);
        self.ctx.cell_mut(ci).hierpath = m.path;
        let mut port_dirs = Dict::new();
        if let Some(dirs) = cd.get("port_directions").and_then(Value::as_object) {
            for (port, dir) in dirs {
                let port = self.id(port);
                port_dirs.insert(port, lookup_portdir(dir.as_str().unwrap_or(""))?);
            }
        }
        for (pname, bits) in self.items(cd.get("connections")) {
            let port_id = self.id(pname);
            let Some(&dir) = port_dirs.get(&port_id) else {
                bail!(
                    "Failed to get direction for port '{pname}' of cell '{}'",
                    self.ctx.s(inst_name)
                );
            };
            let bits = bits.as_array().map_or(&[][..], Vec::as_slice);
            if self.checkpoint && bits.is_empty() {
                self.ctx.add_port(ci, port_id, dir);
            }
            for (i, bit) in bits.iter().enumerate() {
                let port_bit_name = get_bit_name(pname, i, bits.len(), 0, false);
                let port_bit = self.id(&port_bit_name);
                self.ctx.add_port(ci, port_bit, dir);
                let net = if bit.as_str() == Some("x") {
                    continue;
                } else if bit.is_string() {
                    let hint = format!("{}.{port_bit_name}$const", self.ctx.s(inst_name));
                    self.create_constant_net(m, &hint, bit_constval(bit)?)?
                } else {
                    let sig = bit_signal(bit)?;
                    if self.checkpoint && *m.net_by_idx(sig)? == -1 {
                        self.min_dummy =
                            Some(self.min_dummy.map_or(sig as i64, |d| d.min(sig as i64)));
                        continue;
                    }
                    self.create_or_get_net(m, sig)?
                };
                if dir == PortType::Out
                    && let Some(drv) = self.ctx.net(net).driver
                {
                    bail!(
                        "Net '{}' is multiply driven by cell ports {}.{} and {}.{port_bit_name}",
                        self.ctx.net_name(net),
                        self.ctx.cell_name(drv.cell),
                        self.ctx.s(drv.port),
                        self.ctx.s(inst_name)
                    );
                }
                self.ctx.connect_port(ci, port_bit, net);
            }
        }
        for (k, v) in self.items(cd.get("attributes")) {
            let k = self.id(k);
            let v = parse_property(v)?;
            self.ctx.cell_mut(ci).attrs.insert(k, v);
        }
        for (k, v) in self.items(cd.get("parameters")) {
            let k = self.id(k);
            let v = parse_property(v)?;
            self.ctx.cell_mut(ci).params.insert(k, v);
        }
        Ok(())
    }

    fn import_submodule_cell(
        &mut self,
        m: &mut HierModuleState,
        name: &str,
        cd: &'j Value,
    ) -> Result<()> {
        let mut submod = HierModuleState::default();
        for (pname, bits) in self.items(cd.get("connections")) {
            let bits = bits.as_array().map_or(&[][..], Vec::as_slice);
            let port_id = self.id(pname);
            for (i, bit) in bits.iter().enumerate() {
                let net_ref = if bit.is_string() {
                    let port_bit_name = get_bit_name(pname, i, bits.len(), 0, false);
                    let cnet = self.create_constant_net(
                        m,
                        &format!("{pname}.{port_bit_name}$const"),
                        bit_constval(bit)?,
                    )?;
                    let flat = self.net_flatindex.len();
                    self.ctx.net_mut(cnet).udata = flat as i32;
                    self.net_flatindex.push(cnet);
                    self.net_old_indices.push(Vec::new());
                    flat as i32
                } else {
                    let net = self.create_or_get_net(m, bit_signal(bit)?)?;
                    self.ctx.net(net).udata
                };
                submod.port_to_bus.entry_or_default(port_id).push(net_ref);
            }
        }
        submod.prefix = format!("{}{name}.", m.prefix);
        submod.parent_path = m.path;
        submod.path = self.id(&format!("{}/{name}", self.ctx.s(m.path)));
        let local = self.id(name);
        self.ctx
            .hierarchy
            .get_mut(&m.path)
            .unwrap()
            .hier_cells
            .insert(local, submod.path);
        let ty = cd.get("type").and_then(Value::as_str).unwrap_or("");
        let data = *self
            .mod_refs
            .get(ty)
            .ok_or_else(|| anyhow!("module '{ty}' not found"))?;
        self.import_module(&mut submod, name, ty, data)?;
        for (k, v) in self.items(cd.get("attributes")) {
            let k = self.id(k);
            let v = parse_property(v)?;
            self.ctx
                .hierarchy
                .get_mut(&submod.path)
                .unwrap()
                .attrs
                .insert(k, v);
        }
        Ok(())
    }

    fn import_module_cells(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for (cellname, cd) in self.items(data.get("cells")) {
            let ty = self.id(cd.get("type").and_then(Value::as_str).unwrap_or(""));
            if self.mods.get(&ty).is_some_and(|mi| !mi.is_box()) {
                self.import_submodule_cell(m, cellname, cd)?;
            } else {
                self.import_leaf_cell(m, cellname, cd)?;
            }
        }
        Ok(())
    }

    fn create_iobuf(
        &mut self,
        mut net: NetIdx,
        dir: PortType,
        name: &str,
    ) -> Result<Option<CellIdx>> {
        if self
            .ctx
            .ids
            .lookup("synth")
            .is_some_and(|s| self.ctx.settings.contains_key(&s))
        {
            return Ok(None);
        }
        let name_id = self.id(name);
        if let Some(&c) = self.ctx.cells.get(&name_id) {
            bail!(
                "Cell '{name}' of type '{}' with the same name as a top-level IO is not allowed.",
                self.ctx.s(self.ctx.cell(c).ty)
            );
        }
        let ty = self.id("unknown_iob");
        let iobuf = self.ctx.create_cell(name_id, ty);
        let attrs: Vec<(Id, Property)> = self
            .ctx
            .net(net)
            .attrs
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (k, v) in attrs {
            self.ctx.cell_mut(iobuf).attrs.insert(k, v);
        }
        let (i, o) = (self.id("I"), self.id("O"));
        match dir {
            PortType::In => {
                let (ibuf, iob) = (self.id("$nextpnr_ibuf"), self.id("$nextpnr_iobuf"));
                self.ctx.cell_mut(iobuf).ty = ibuf;
                self.ctx.add_port(iobuf, o, PortType::Out);
                if let Some(drv) = self.ctx.net(net).driver {
                    if self.ctx.cell(drv.cell).ty != iob {
                        bail!(
                            "Net '{}' is multiply driven by cell port {}.{} and top level input '{name}'.",
                            self.ctx.net_name(net),
                            self.ctx.cell_name(drv.cell),
                            self.ctx.s(drv.port)
                        );
                    }
                    net = self
                        .ctx
                        .port_net(drv.cell, i)
                        .ok_or_else(|| anyhow!("inout buffer without input"))?;
                }
                assert!(self.ctx.net(net).driver.is_none());
                self.ctx.connect_port(iobuf, o, net);
            }
            PortType::Out => {
                let ty = self.id("$nextpnr_obuf");
                self.ctx.cell_mut(iobuf).ty = ty;
                self.ctx.add_port(iobuf, i, PortType::In);
                self.ctx.connect_port(iobuf, i, net);
            }
            PortType::Inout => {
                let ty = self.id("$nextpnr_iobuf");
                self.ctx.cell_mut(iobuf).ty = ty;
                self.ctx.add_port(iobuf, i, PortType::In);
                self.ctx.add_port(iobuf, o, PortType::Out);
                let split_name = self.unique_name("", &format!("${name}$iobuf_i"), true);
                let split = self.ctx.create_net(split_name);
                if let Some(drv) = self.ctx.net(net).driver {
                    self.ctx.disconnect_port(drv.cell, drv.port);
                    self.ctx.connect_port(drv.cell, drv.port, split);
                }
                self.ctx.connect_port(iobuf, i, split);
                assert!(self.ctx.net(net).driver.is_none());
                self.ctx.connect_port(iobuf, o, net);
            }
        }
        self.ctx.ports.insert(
            name_id,
            Port {
                name: name_id,
                dir,
                net: Some(net),
                user_idx: None,
            },
        );
        self.ctx.port_cells.insert(name_id, iobuf);
        Ok(Some(iobuf))
    }

    fn import_toplevel_ports(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for inout in [false, true] {
            for (portname, pd) in self.items(data.get("ports")) {
                let port_bv = bits_of(pd, "bits");
                let offset = array_offset(pd);
                let is_upto = is_array_upto(pd);
                let dir = port_dir(pd)?;
                if (dir == PortType::Inout) != inout {
                    continue;
                }
                for (i, bit) in port_bv.iter().enumerate() {
                    let pbit_name = get_bit_name(portname, i, port_bv.len(), offset, is_upto);
                    let port_net = if bit.is_string() {
                        self.create_constant_net(
                            m,
                            &format!("{pbit_name}$const"),
                            bit_constval(bit)?,
                        )?
                    } else {
                        self.create_or_get_net(m, bit_signal(bit)?)?
                    };
                    self.create_iobuf(port_net, dir, &pbit_name)?;
                }
            }
        }
        Ok(())
    }

    /// Record top-level ports as written, without buffers or new nets.
    fn import_checkpoint_ports(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for (portname, pd) in self.items(data.get("ports")) {
            let port_bv = bits_of(pd, "bits");
            let offset = array_offset(pd);
            let dir = port_dir(pd)?;
            for (i, bit) in port_bv.iter().enumerate() {
                let pbit_name = get_bit_name(portname, i, port_bv.len(), offset, is_array_upto(pd));
                let name = self.id(&pbit_name);
                let sig = bit_signal(bit)?;
                let mapped = *m.net_by_idx(sig)?;
                let net = (mapped != -1).then(|| self.net_flatindex[mapped as usize]);
                if net.is_none() || bus_bit(&pbit_name).is_none() {
                    self.numbering.insert(name, sig as i64);
                }
                self.ctx.ports.insert(
                    name,
                    Port {
                        name,
                        dir,
                        net,
                        user_idx: None,
                    },
                );
            }
        }
        Ok(())
    }

    fn add_constant_driver(
        &mut self,
        m: &HierModuleState,
        net: NetIdx,
        constval: u8,
    ) -> Result<()> {
        if matches!(constval, b'x' | b'z') {
            return Ok(());
        }
        if !matches!(constval, b'0' | b'1') {
            bail!("invalid constant '{}'", constval as char);
        }
        let vcc = constval == b'1';
        let hint = format!(
            "{}{}{}",
            self.ctx.net_name(net),
            if vcc { "$VCC$" } else { "$GND$" },
            self.const_autoidx
        );
        self.const_autoidx += 1;
        let cell_name = self.unique_name(&m.prefix, &hint, false);
        let cc = self
            .ctx
            .create_cell(cell_name, if vcc { ids::VCC } else { ids::GND });
        let y = self.id("Y");
        self.ctx.add_port(cc, y, PortType::Out);
        if let Some(drv) = self.ctx.net(net).driver {
            bail!(
                "Net '{}' is multiply driven by port {}.{} and constant '{}'",
                self.ctx.net_name(net),
                self.ctx.cell_name(drv.cell),
                self.ctx.s(drv.port),
                constval as char
            );
        }
        self.ctx.connect_port(cc, y, net);
        Ok(())
    }

    fn merge_nets(&mut self, base: NetIdx, mergee: NetIdx) -> Result<()> {
        if base == mergee {
            return Ok(());
        }
        if let Some(drv) = self.ctx.net(mergee).driver {
            if self.ctx.net(base).driver.is_some() {
                bail!(
                    "Attempting to merge nets '{}' and '{}' due to port connectivity; but this would result in a multiply driven net",
                    self.ctx.net_name(base),
                    self.ctx.net_name(mergee)
                );
            }
            self.ctx
                .cell_mut(drv.cell)
                .ports
                .get_mut(&drv.port)
                .unwrap()
                .net = Some(base);
            self.ctx.net_mut(base).driver = Some(drv);
        }
        let users: Vec<PortRef> = self.ctx.net(mergee).users.iter().map(|(_, u)| *u).collect();
        for usr in users {
            let idx = self.ctx.net_mut(base).users.add(usr);
            let port = self
                .ctx
                .cell_mut(usr.cell)
                .ports
                .get_mut(&usr.port)
                .unwrap();
            port.net = Some(base);
            port.user_idx = Some(idx);
        }
        let base_name = self.ctx.net(base).name;
        for alias in self.ctx.net(mergee).aliases.clone() {
            self.ctx.net_aliases.insert(alias, base_name);
            self.ctx.net_mut(base).aliases.push(alias);
        }
        let mergee_name = self.ctx.net(mergee).name;
        self.ctx.net_aliases.insert(mergee_name, base_name);
        let (bu, mu) = (
            self.ctx.net(base).udata as usize,
            self.ctx.net(mergee).udata as usize,
        );
        for old in std::mem::take(&mut self.net_old_indices[mu]) {
            self.net_old_indices[bu].push(old);
            self.net_flatindex[old] = base;
        }
        self.net_old_indices[bu].push(mu);
        self.net_flatindex[mu] = base;
        self.ctx.forget_net(mergee);
        Ok(())
    }

    fn import_port_connections(&mut self, m: &mut HierModuleState, data: &'j Value) -> Result<()> {
        for (name, port) in self.items(data.get("ports")) {
            let Some(p2b) = self
                .ctx
                .ids
                .lookup(name)
                .and_then(|id| m.port_to_bus.get(&id))
                .cloned()
            else {
                continue;
            };
            let dir = port_dir(port)?;
            let bv = bits_of(port, "bits");
            for (i, bit) in bv.iter().enumerate().take(p2b.len()) {
                let conn_net = p2b[i];
                if conn_net == -1 {
                    continue;
                }
                let conn_ni = self.net_flatindex[conn_net as usize];
                if bit.is_string() {
                    let constval = bit_constval(bit)?;
                    if dir == PortType::In {
                        bail!(
                            "Input port {}{name}[{i}] cannot be driving a constant '{}'.",
                            m.prefix,
                            constval as char
                        );
                    }
                    self.add_constant_driver(m, conn_ni, constval)?;
                } else {
                    let submod_net = m.net_by_idx(bit_signal(bit)?)?;
                    if *submod_net == -1 {
                        *submod_net = conn_net;
                    } else {
                        let base = self.net_flatindex[*submod_net as usize];
                        self.merge_nets(base, conn_ni)?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl Ctx {
    /// Bind cells and nets from their `NEXTPNR_BEL`/`BEL_STRENGTH` and
    /// `ROUTING` attributes, as `BaseCtx::attributesToArchInfo`. Returns the
    /// names skipped as unknown when tolerated.
    pub fn attributes_to_arch_info(&mut self, opts: ArchInfoOptions) -> Result<Vec<String>> {
        let mut unknown = Vec::new();
        for c in self.cell_list() {
            let cell = self.cell(c);
            let Some(bel) = cell.attrs.get(&ids::NEXTPNR_BEL) else {
                continue;
            };
            let strength = match cell.attrs.get(&ids::BEL_STRENGTH) {
                Some(p) if p.is_string => {
                    bail!("BEL_STRENGTH of {} is not an integer", self.cell_name(c))
                }
                Some(p) => Strength::from_i64(p.intval),
                None => Strength::User,
            };
            if !bel.is_string {
                bail!("NEXTPNR_BEL of {} is not a string", self.cell_name(c));
            }
            match self
                .ids
                .lookup(&bel.str)
                .and_then(|id| self.dev.bel_by_name.get(&id))
            {
                Some(&b) => self.bind_bel(b, c, strength),
                None if opts.tolerate_unknown_names => unknown.push(bel.str.clone()),
                None => bail!("no bel named {}", bel.str),
            }
        }
        for n in self.net_list() {
            let Some(routing) = self.net(n).attrs.get(&ids::ROUTING) else {
                continue;
            };
            if !routing.is_string {
                bail!("ROUTING of {} is not a string", self.net_name(n));
            }
            let strs: Vec<String> = routing.str.split(';').map(str::to_string).collect();
            let mut entries: Vec<&[String]> = strs.chunks_exact(3).collect();
            if opts.keep_routing_order {
                entries.reverse();
            }
            for e in entries {
                let strength = Strength::from_i64(
                    e[2].trim_start()
                        .parse()
                        .with_context(|| format!("bad routing strength '{}'", e[2]))?,
                );
                if e[1].is_empty() {
                    match self
                        .ids
                        .lookup(&e[0])
                        .and_then(|id| self.dev.wire_by_name.get(&id))
                    {
                        Some(&w) => self.bind_wire(w, n, strength),
                        None if opts.tolerate_unknown_names => unknown.push(e[0].clone()),
                        None => bail!("no wire named {}", e[0]),
                    }
                } else {
                    match self
                        .ids
                        .lookup(&e[1])
                        .and_then(|id| self.dev.pip_by_name.get(&id))
                    {
                        Some(&p) => self.bind_pip(p, n, strength),
                        None if opts.tolerate_unknown_names => unknown.push(e[1].clone()),
                        None => bail!("no pip named {}", e[1]),
                    }
                }
            }
        }
        Ok(unknown)
    }
}

fn push_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        if c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
}

fn write_parameters(out: &mut String, ctx: &Ctx, params: &Dict<Id, Property>, for_module: bool) {
    for (i, (k, v)) in params.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str(if for_module {
            "        "
        } else {
            "            "
        });
        push_string(out, ctx.s(*k));
        out.push_str(": ");
        push_string(out, &v.to_json_string());
    }
}

struct PortGroup {
    name: String,
    grouped_bits: Vec<(i32, i64)>,
    bits: Vec<i64>,
    dir: PortType,
    offset: i32,
}

/// `std::stoi`: optional whitespace and sign, then at least one digit.
fn stoi(s: &str) -> Option<i32> {
    let t = s.trim_start();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let end = digits
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(digits.len());
    let v: i64 = digits[..end].parse().ok()?;
    i32::try_from(if neg { -v } else { v }).ok()
}

/// The split of a `base[index]` port name, as the writer groups ports.
fn bus_bit(name: &str) -> Option<(usize, i32)> {
    match name.rfind('[') {
        Some(off) if name.ends_with(']') => stoi(&name[off + 1..name.len() - 1]).map(|i| (off, i)),
        _ => None,
    }
}

struct Writer<'a> {
    ctx: &'a Ctx,
    numbering: Option<&'a HashMap<Id, i64>>,
    fallback: i64,
    dummy_idx: i64,
}

impl Writer<'_> {
    fn index(&self, id: Id) -> i64 {
        match self.numbering {
            None => id.0 as i64,
            Some(map) => map.get(&id).copied().unwrap_or(self.fallback + id.0 as i64),
        }
    }

    fn group_ports(&self, ports: &Dict<Id, Port>, is_cell: bool) -> Vec<PortGroup> {
        let mut groups: Vec<PortGroup> = Vec::new();
        let mut base_to_group: HashMap<&str, usize> = HashMap::new();
        for (&key, port) in ports.iter() {
            let name = self.ctx.s(port.name);
            // A top-level port keeps pointing at a net the packer erased (a
            // dangling `NetInfo*` in nextpnr, written as a bit no net carries).
            let net_index = port
                .net
                .filter(|&n| self.ctx.net_alive(n))
                .map(|n| self.index(self.ctx.net(n).name));
            match bus_bit(name) {
                None => {
                    let bit = if is_cell {
                        net_index.unwrap_or(-1)
                    } else {
                        self.index(key)
                    };
                    groups.push(PortGroup {
                        name: name.to_string(),
                        grouped_bits: vec![(0, bit)],
                        bits: Vec::new(),
                        dir: port.dir,
                        offset: 0,
                    });
                }
                Some((off, index)) => {
                    let basename = &name[..off];
                    let g = *base_to_group.entry(basename).or_insert_with(|| {
                        groups.push(PortGroup {
                            name: basename.to_string(),
                            grouped_bits: Vec::new(),
                            bits: Vec::new(),
                            dir: port.dir,
                            offset: 0,
                        });
                        groups.len() - 1
                    });
                    let bit = net_index.unwrap_or(if is_cell { -1 } else { self.index(key) });
                    groups[g].grouped_bits.push((index, bit));
                }
            }
        }
        for g in &mut groups {
            g.offset = g.grouped_bits.iter().min().unwrap().0;
            for &(index, bit) in &g.grouped_bits {
                let vec_idx = (index - g.offset) as usize;
                if vec_idx >= g.bits.len() {
                    g.bits.resize(vec_idx + 1, -1);
                }
                assert_eq!(
                    g.bits[vec_idx], -1,
                    "duplicate bit {index} in port {}",
                    g.name
                );
                g.bits[vec_idx] = bit;
            }
        }
        groups
    }

    fn port_bits(&mut self, out: &mut String, g: &PortGroup) {
        out.push_str("[ ");
        if g.bits.len() != 1 || g.bits[0] != -1 {
            for (i, &bit) in g.bits.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let v = if bit == -1 {
                    self.dummy_idx += 1;
                    self.dummy_idx
                } else {
                    bit
                };
                write!(out, "{v}").unwrap();
            }
        }
        out.push_str(" ]");
    }
}

fn dir_name(dir: PortType) -> &'static str {
    match dir {
        PortType::In => "input",
        PortType::Out => "output",
        PortType::Inout => "inout",
    }
}

/// Write the design as nextpnr's `write_json_file` does.
pub fn write_json(ctx: &Ctx, opts: &WriteOptions) -> String {
    let numbering = opts.numbering.as_ref();
    let fallback = numbering.map_or(0, |n| n.index.values().copied().max().unwrap_or(0) + 1);
    let dummy_base = match numbering {
        None => ctx.ids.len() as i64 + 1000,
        Some(n) => {
            let all_known = ctx.nets.keys().all(|k| n.index.contains_key(k))
                && ctx.ports.iter().all(|(k, p)| {
                    n.index.contains_key(k) || (p.net.is_some() && bus_bit(ctx.s(p.name)).is_some())
                });
            let safe = fallback + ctx.ids.len() as i64 + 1000;
            match n.dummy_base {
                Some(base) if all_known => base,
                Some(base) => base.max(safe),
                None => safe,
            }
        }
    };
    let mut w = Writer {
        ctx,
        numbering: numbering.map(|n| &n.index),
        fallback,
        dummy_idx: dummy_base,
    };
    let mut out = String::with_capacity(1 << 20);
    out.push_str("{\n  \"creator\": ");
    push_string(&mut out, &opts.creator);
    out.push_str(",\n  \"modules\": {\n    ");
    let module = ctx.ids.lookup("module").and_then(|m| ctx.attrs.get(&m));
    push_string(&mut out, module.map_or("top", |p| p.str.as_str()));
    out.push_str(": {\n      \"settings\": {");
    write_parameters(&mut out, ctx, &ctx.settings, true);
    out.push_str("\n      },\n      \"attributes\": {");
    write_parameters(&mut out, ctx, &ctx.attrs, true);
    out.push_str("\n      },\n      \"ports\": {");
    let ports = w.group_ports(&ctx.ports, false);
    for (i, g) in ports.iter().enumerate() {
        out.push_str(if i == 0 { "\n        " } else { ",\n        " });
        push_string(&mut out, &g.name);
        write!(
            out,
            ": {{\n          \"direction\": \"{}\",\n",
            dir_name(g.dir)
        )
        .unwrap();
        if g.offset != 0 {
            writeln!(out, "          \"offset\": {},", g.offset).unwrap();
        }
        out.push_str("          \"bits\": ");
        w.port_bits(&mut out, g);
        out.push_str("\n        }");
    }
    out.push_str("\n      },\n      \"cells\": {");
    for (i, &c) in ctx.cells.values().enumerate() {
        let cell = ctx.cell(c);
        let groups = w.group_ports(&cell.ports, true);
        let name = ctx.s(cell.name);
        out.push_str(if i == 0 { "\n        " } else { ",\n        " });
        push_string(&mut out, name);
        let hide = if name.starts_with('$') { 1 } else { 0 };
        write!(
            out,
            ": {{\n          \"hide_name\": {hide},\n          \"type\": "
        )
        .unwrap();
        push_string(&mut out, ctx.s(cell.ty));
        out.push_str(",\n          \"parameters\": {");
        write_parameters(&mut out, ctx, &cell.params, false);
        out.push_str("\n          },\n          \"attributes\": {");
        write_parameters(&mut out, ctx, &cell.attrs, false);
        out.push_str("\n          },\n          \"port_directions\": {");
        for (j, g) in groups.iter().enumerate() {
            out.push_str(if j == 0 {
                "\n            "
            } else {
                ",\n            "
            });
            push_string(&mut out, &g.name);
            write!(out, ": \"{}\"", dir_name(g.dir)).unwrap();
        }
        out.push_str("\n          },\n          \"connections\": {");
        for (j, g) in groups.iter().enumerate() {
            out.push_str(if j == 0 {
                "\n            "
            } else {
                ",\n            "
            });
            push_string(&mut out, &g.name);
            out.push_str(": ");
            w.port_bits(&mut out, g);
        }
        out.push_str("\n          }\n        }");
    }
    out.push_str("\n      },\n      \"netnames\": {");
    for (i, (&key, &n)) in ctx.nets.iter().enumerate() {
        let net = ctx.net(n);
        let name = ctx.s(net.name);
        out.push_str(if i == 0 { "\n        " } else { ",\n        " });
        push_string(&mut out, name);
        let hide = if name.starts_with('$') { 1 } else { 0 };
        write!(
            out,
            ": {{\n          \"hide_name\": {hide},\n          \"bits\": [ {} ] ,\n          \"attributes\": {{",
            w.index(key)
        )
        .unwrap();
        write_parameters(&mut out, ctx, &net.attrs, false);
        out.push_str("\n          }\n        }");
    }
    out.push_str("\n      }\n    }\n  }\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Device;
    use crate::id::Interner;

    fn import(text: &str) -> Ctx {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        read_json(&mut ctx, text, &ImportOptions::default()).unwrap();
        ctx
    }

    fn cell<'a>(ctx: &'a Ctx, name: &str) -> &'a crate::ctx::Cell {
        ctx.cell(ctx.cell_by_name(ctx.ids.lookup(name).unwrap()).unwrap())
    }

    fn net_on(ctx: &Ctx, cell_name: &str, port: &str) -> String {
        let c = cell(ctx, cell_name);
        ctx.net_name(c.port_net(ctx.ids.lookup(port).unwrap()).unwrap())
            .to_string()
    }

    fn names<T>(ctx: &Ctx, d: &Dict<Id, T>) -> Vec<String> {
        d.keys().map(|&k| ctx.s(k).to_string()).collect()
    }

    const FLAT: &str = r#"{"modules": {
      "lib": {"attributes": {"blackbox": 1}, "ports": {}},
      "top": {
        "attributes": {"top": "00000000000000000000000000000001", "src": "x.v"},
        "ports": {
          "a": {"direction": "input", "bits": [2, 3]},
          "y": {"direction": "output", "offset": 4, "bits": [4, "1"]},
          "io": {"direction": "inout", "bits": [5]}
        },
        "cells": {
          "u0": {"type": "lib", "parameters": {"INIT": "0101", "W": 7, "S": "hello"},
                 "attributes": {"keep": "1 "},
                 "port_directions": {"A": "input", "B": "input", "Y": "output", "Z": "output", "C": "input"},
                 "connections": {"A": [2, "0", "x"], "B": [3], "Y": [4], "Z": [5], "C": []}}
        },
        "netnames": {
          "a": {"hide_name": 0, "bits": [2, 3], "attributes": {"src": "a"}},
          "$abc$y": {"hide_name": 1, "bits": [4]},
          "y_alias": {"hide_name": 0, "bits": [4]},
          "io": {"bits": [5]}
        }
      }}}"#;

    #[test]
    fn flat_import() {
        let ctx = import(FLAT);
        assert_eq!(ctx.s(ctx.top_module), "top");
        let u0 = cell(&ctx, "u0");
        // Unconnected (empty) ports are not created.
        assert_eq!(
            names(&ctx, &u0.ports),
            ["Z", "Y", "B", "A[2]", "A[1]", "A[0]"]
        );
        assert_eq!(
            u0.params.get(&ctx.ids.lookup("W").unwrap()),
            Some(&Property::int(7, 32))
        );
        assert_eq!(
            u0.params
                .get(&ctx.ids.lookup("INIT").unwrap())
                .unwrap()
                .as_int64(),
            5
        );
        assert!(u0.port_net(ctx.ids.lookup("A[2]").unwrap()).is_none());
        // Bus bits of a netname get indexed names; the port name wins over others.
        assert_eq!(net_on(&ctx, "u0", "A[0]"), "a[0]");
        // No netname is a port name here: fewest `$`, then fewest `.`, then alphabetical.
        assert_eq!(net_on(&ctx, "u0", "Y"), "y_alias");
        // A constant cell input gets its own net and driver.
        assert_eq!(net_on(&ctx, "u0", "A[1]"), "u0.A[1]$const");
        let gnd = cell(&ctx, "u0.A[1]$const$GND$0");
        assert_eq!(ctx.s(gnd.ty), "GND");
        // Constant output port bit: VCC driver and an obuf.
        assert_eq!(net_on(&ctx, "y[5]", "I"), "y[5]$const");
        assert_eq!(ctx.s(cell(&ctx, "y[5]$const$VCC$1").ty), "VCC");
        // IO buffers, inouts last and split.
        assert_eq!(
            names(&ctx, &ctx.ports),
            ["io", "y[5]", "y[4]", "a[1]", "a[0]"]
        );
        assert_eq!(ctx.s(cell(&ctx, "a[0]").ty), "$nextpnr_ibuf");
        assert_eq!(ctx.s(cell(&ctx, "y[4]").ty), "$nextpnr_obuf");
        assert_eq!(ctx.s(cell(&ctx, "io").ty), "$nextpnr_iobuf");
        assert_eq!(net_on(&ctx, "u0", "Z"), "$io$iobuf_i");
        assert_eq!(net_on(&ctx, "io", "I"), "$io$iobuf_i");
        assert_eq!(net_on(&ctx, "io", "O"), "io");
        // Net attributes are copied onto the buffer.
        assert_eq!(
            cell(&ctx, "a[0]")
                .attrs
                .get(&ctx.ids.lookup("src").unwrap())
                .unwrap()
                .str,
            "a"
        );
        // Aliases.
        let y = ctx.net_by_name(ctx.ids.lookup("y_alias").unwrap()).unwrap();
        assert_eq!(
            ctx.net(y)
                .aliases
                .iter()
                .map(|&a| ctx.s(a))
                .collect::<Vec<_>>(),
            ["$abc$y", "y_alias"]
        );
        assert_eq!(
            ctx.net_aliases.get(&ctx.ids.lookup("$abc$y").unwrap()),
            Some(&ctx.net(y).name)
        );
        assert_eq!(
            ctx.settings.get(&ctx.ids.lookup("synth").unwrap()),
            Some(&Property::int(1, 32))
        );
    }

    #[test]
    fn writer_groups_buses() {
        let ctx = import(FLAT);
        let out = write_json(&ctx, &WriteOptions::default());
        let v: Value = serde_json::from_str(&out).unwrap();
        let top = &v["modules"]["top"];
        assert_eq!(top["ports"]["y"]["offset"], 4);
        assert_eq!(top["ports"]["y"]["bits"].as_array().unwrap().len(), 2);
        let u0 = &top["cells"]["u0"];
        assert!(u0["connections"].get("C").is_none());
        let a = u0["connections"]["A"].as_array().unwrap();
        assert!(a[2].as_i64().unwrap() > ctx.ids.len() as i64 + 1000);
        assert_eq!(
            a[0].as_i64().unwrap(),
            ctx.ids.lookup("a[0]").unwrap().0 as i64
        );
        assert_eq!(u0["parameters"]["S"], "hello");
        assert_eq!(u0["parameters"]["INIT"], "0101");
        assert_eq!(u0["attributes"]["keep"], "1 ");
        assert_eq!(u0["hide_name"], 0);
        assert_eq!(top["netnames"]["$io$iobuf_i"]["hide_name"], 1);
        assert!(out.contains("\"bits\": [ "));
        assert!(out.contains(" ] ,\n          \"attributes\""));
        assert_eq!(
            v["modules"].as_object().unwrap().keys().next().unwrap(),
            "top"
        );
    }

    #[test]
    fn hierarchy_flattens() {
        let ctx = import(
            r#"{"modules": {
          "sub": {
            "ports": {"i": {"direction": "input", "bits": [2]}, "o": {"direction": "output", "bits": [3]},
                      "o2": {"direction": "output", "bits": [3]}, "k": {"direction": "output", "bits": ["0"]}},
            "cells": {"lut": {"type": "LUT", "port_directions": {"A": "input", "Q": "output"},
                              "connections": {"A": [2], "Q": [3]}}},
            "netnames": {"i": {"bits": [2]}, "o": {"bits": [3]}, "$internal": {"bits": [3]}}
          },
          "top": {
            "ports": {"x": {"direction": "input", "bits": [2]}, "z": {"direction": "output", "bits": [3, 4, 5]}},
            "cells": {"s": {"type": "sub", "attributes": {"inst": "yes"},
                            "connections": {"i": [2], "o": [3], "o2": [4], "k": [5]}}},
            "netnames": {"x": {"bits": [2]}, "z": {"bits": [3, 4, 5]}}
          }}}"#,
        );
        assert_eq!(ctx.s(ctx.top_module), "top");
        let lut = cell(&ctx, "s.lut");
        assert_eq!(ctx.s(lut.hierpath), "top/s");
        assert_eq!(net_on(&ctx, "s.lut", "A"), "x");
        // o and o2 are the same submodule net: the parent nets z[0] and z[1] merge.
        assert_eq!(net_on(&ctx, "s.lut", "Q"), "z[0]");
        assert!(ctx.net_by_name(ctx.ids.lookup("z[1]").unwrap()).is_none());
        let z0 = ctx.net_by_name(ctx.ids.lookup("z[0]").unwrap()).unwrap();
        assert_eq!(
            ctx.net_aliases.get(&ctx.ids.lookup("z[1]").unwrap()),
            Some(&ctx.net(z0).name)
        );
        assert_eq!(
            ctx.net_aliases.get(&ctx.ids.lookup("s.$internal").unwrap()),
            Some(&ctx.net(z0).name)
        );
        assert_eq!(ctx.net(z0).users.len(), 2);
        // A constant output of the submodule drives the parent net.
        assert_eq!(ctx.s(cell(&ctx, "s.z[2]$GND$0").ty), "GND");
        let h = ctx
            .hierarchy
            .get(&ctx.ids.lookup("top/s").unwrap())
            .unwrap();
        assert_eq!(ctx.s(h.ty), "sub");
        assert_eq!(
            h.attrs.get(&ctx.ids.lookup("inst").unwrap()).unwrap().str,
            "yes"
        );
        assert_eq!(h.leaf_cells.len(), 1);
    }

    #[test]
    fn unique_names_and_labels() {
        let ctx = import(
            r#"{"modules": {"top": {"attributes": {"top": 1},
              "cells": {"c": {"type": "T", "port_directions": {"A": "input", "B": "input", "Q": "output"},
                              "connections": {"A": [7], "B": [8], "Q": [9]}},
                        "d": {"type": "T", "port_directions": {"Q": "output"}, "connections": {"Q": [10]}}},
              "netnames": {"$a$b": {"bits": [7]}, "x.y": {"bits": [7]}, "zz": {"bits": [7]},
                           "q.r": {"bits": [9]}, "q.s": {"bits": [9]}, "d": {"bits": [10]}}}}}"#,
        );
        assert_eq!(net_on(&ctx, "c", "A"), "zz");
        assert_eq!(net_on(&ctx, "c", "B"), "$frontend$8");
        assert_eq!(net_on(&ctx, "c", "Q"), "q.r");
        assert_eq!(net_on(&ctx, "d", "Q"), "d");
    }

    #[test]
    fn checkpoint_round_trip() {
        let ctx = import(FLAT);
        let first = write_json(&ctx, &WriteOptions::default());
        let mut again = Ctx::new(Interner::default(), Device::default());
        let opts = ImportOptions {
            checkpoint: true,
            ..Default::default()
        };
        let imported = read_json(&mut again, &first, &opts).unwrap();
        again.arch_info_to_attributes();
        let mut ctx = ctx;
        ctx.arch_info_to_attributes();
        let expect = write_json(&ctx, &WriteOptions::default());
        assert_eq!(write_json(&again, &imported.write), expect);
    }

    fn load_dev(dir: &str) -> Ctx {
        let mut ids = Interner::default();
        let dev = crate::devdb::load(std::path::Path::new(dir), &mut ids).unwrap();
        Ctx::new(ids, dev)
    }

    /// `AGRV2K_JSON_ROUNDTRIP`: space-separated nextpnr outputs;
    /// `AGRV2K_TEST_DEVDB`, optionally `AGRV2K_TEST_DEVDB_ALT`: devdb dirs to try in turn.
    #[test]
    #[ignore = "needs nextpnr outputs and a devdb"]
    fn nextpnr_outputs_round_trip() {
        let files = std::env::var("AGRV2K_JSON_ROUNDTRIP").unwrap();
        let mut devs = vec![std::env::var("AGRV2K_TEST_DEVDB").unwrap()];
        devs.extend(std::env::var("AGRV2K_TEST_DEVDB_ALT").ok());
        let bases: Vec<Ctx> = devs.iter().map(|d| load_dev(d)).collect();
        let mut failed = 0;
        for f in files.split_whitespace() {
            let text = std::fs::read_to_string(f).unwrap();
            for (dev, base) in devs.iter().zip(&bases) {
                let mut ctx = base.clone();
                let t = std::time::Instant::now();
                let opts = ImportOptions {
                    checkpoint: true,
                    tolerate_unknown_names: true,
                };
                let imported = read_json(&mut ctx, &text, &opts).unwrap();
                let t_import = t.elapsed();
                ctx.arch_info_to_attributes();
                let t = std::time::Instant::now();
                let out = write_json(&ctx, &imported.write);
                let t_write = t.elapsed();
                let same = out == text;
                eprintln!(
                    "{f} [{dev}]: {} cells {} nets, unknown {:?}, import {t_import:?} write {t_write:?}: {}",
                    ctx.cells.len(),
                    ctx.nets.len(),
                    &imported.unknown_names[..imported.unknown_names.len().min(5)],
                    if same { "identical" } else { "DIFFERS" }
                );
                if same {
                    break;
                }
                let line = text.lines().zip(out.lines()).position(|(a, b)| a != b);
                eprintln!("  first differing line: {line:?}");
                if dev == devs.last().unwrap() {
                    failed += 1;
                    std::fs::write("/tmp/agrv2k-json/out.json", &out).unwrap();
                }
            }
        }
        assert_eq!(failed, 0);
    }

    /// `AGRV2K_JSON_IMPORT`: space-separated Yosys or nextpnr JSON files to
    /// import as nextpnr would (without a device).
    #[test]
    #[ignore = "needs JSON netlists"]
    fn nextpnr_import_counts() {
        for f in std::env::var("AGRV2K_JSON_IMPORT")
            .unwrap()
            .split_whitespace()
        {
            let text = std::fs::read_to_string(f).unwrap();
            let mut ctx = Ctx::default();
            let t = std::time::Instant::now();
            let opts = ImportOptions {
                tolerate_unknown_names: true,
                ..Default::default()
            };
            let r = read_json(&mut ctx, &text, &opts);
            let t_import = t.elapsed();
            if let Err(e) = r {
                eprintln!("{f}: {e:#}");
                continue;
            }
            let mut types: Dict<Id, usize> = Dict::new();
            for &c in ctx.cells.values() {
                *types.entry_or_default(ctx.cell(c).ty) += 1;
            }
            let mut types: Vec<_> = types
                .iter()
                .map(|(&t, &n)| (ctx.s(t).to_string(), n))
                .collect();
            types.sort();
            let t = std::time::Instant::now();
            let out = write_json(&ctx, &WriteOptions::default());
            if let Ok(dir) = std::env::var("AGRV2K_JSON_DUMP") {
                std::fs::write(format!("{dir}/{}.json", f.replace('/', "_")), &out).unwrap();
            }
            eprintln!(
                "{f}: {} cells {} nets {} ports {} hier, import {t_import:?} write {:?} ({} bytes)\n  {types:?}",
                ctx.cells.len(),
                ctx.nets.len(),
                ctx.ports.len(),
                ctx.hierarchy.len(),
                t.elapsed(),
                out.len()
            );
        }
    }
}
