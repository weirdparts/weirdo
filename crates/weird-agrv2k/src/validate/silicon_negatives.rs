//! Fail-closed registries for retained silicon failures (`silicon_negatives.py`).

use super::pyjson::dumps_sorted;
use crate::options::Options;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Map, Value};
use std::sync::LazyLock;

pub const LOGICAL_DESIGN_DIGEST_SCHEMA: i64 = 1;

pub const KNOWN_SILICON_NEGATIVE_IMAGES: &[(&str, &str, &str)] = &[
    (
        "4925cf8d3bba45a401a1973ac07d8ac92323d862efff210c3a6651f2f6cc67a7",
        "VP-GPT6-002",
        "waitstate16 tiered image hart hang",
    ),
    (
        "73c9826375b7c3261e52e766f9793e457350402d143406dc8de1e66d78b3bf2c",
        "VP-GPT6-001",
        "waitstate16 dedicated-carry routed image",
    ),
    (
        "89ab69b5e78b8a4ba5624a8acbc248fff9c49226575ebf4f2a2ec5519ee821fe",
        "VP-AGM-001",
        "MCU ALU handshake",
    ),
    (
        "5f12964f70ae7ab2e7bdcd842bdcbc48b27cf6e801cb3b301de6b1930909f185",
        "VP-AGM-001",
        "MCU ALU handshake entry diagnostic",
    ),
    (
        "1ecd07d0be49d4daf488c956408bafb89c9ba070e907b5e93ccde6a36636d545",
        "VP-AGM-001",
        "MCU ALU handshake route diagnostic",
    ),
    (
        "93248ab06e9864eb7de7aff19a810863cfb4d7f7a41bf1e3bd99a099624963a8",
        "VP-AGM-003",
        "clock-enable FSM",
    ),
    (
        "5d31d39de66ba611859ce244537a68d5c022d885e481e409a1279b65201f7ad5",
        "VP-AGM-004",
        "rotate composition",
    ),
    (
        "99a5a6e08abfd2d14fde05f5b86dad60502c68fb69ec785a14cdc410b915d28f",
        "VP-AGM-005",
        "one-bit add/subtract reset composition",
    ),
    (
        "cebec70f82da2e5f43da880bd70d464b9e81d227f69441326167a33e9c869ea6",
        "VP-AGM-006",
        "initialized BRAM x1 Port-A read",
    ),
    (
        "d8712e1dfcc67f8099b5f4f188c140c3673ed8ea138ca6ec110635f0edf0160a",
        "VP-AGM-006",
        "initialized BRAM x18 Port-A read",
    ),
    (
        "f627c9741f2bd8a2c8565c9bc678863a87fb0cd25287f4dd67e2af278c5e8fc1",
        "VP-AGM-007",
        "PLL-fed five-site registered state",
    ),
    (
        "66e5a5da50bac8becf9e1e79b74fad92eb3d918c93a9b37257338a398716bb96",
        "VP-AGM-008",
        "PIN_12 held-input composition",
    ),
    (
        "66b22a0b204eda79e5d68b74445e90d88936c0d9b34ef957e89fb742d7dc035c",
        "VP-AGM-008",
        "PIN_10 held-input composition",
    ),
    (
        "ac659575e33e7e31160283a00d913e9b5883b933edeecebdf22c18686e1bd109",
        "VP-AGM-008",
        "PIN_10 pad-state diagnostic",
    ),
    (
        "f895ff5eb01b5aa34a8d975d8174ea4118d7ca91bc5d73c9b5f5be03d915cee8",
        "VP-AGM-008",
        "SPI0 MISO initial composition",
    ),
    (
        "b883504de4b28f3175c641d944d63899a262a8a880ba506c0071195193ef7ea6",
        "VP-AGM-008",
        "SPI0 MISO isolated composition",
    ),
    (
        "e6e1cf153eb519368a91c45737a16c25aeb6bc75462710734d1663f9b3c09fca",
        "VP-AGM-008",
        "SPI1 MISO initial composition",
    ),
    (
        "15da95aa610f581c352060fcc6bb70e99f989b38214b43bc1b256d390ca431a6",
        "VP-AGM-008",
        "SPI1 MISO isolated composition",
    ),
    (
        "2c95736439961f66638bd9e98dc141ca7fad0373fe802356d779311b64cd8955",
        "VP-AGM-009",
        "20-percent utilization composition",
    ),
    (
        "818ff992fea304d11fd02ca9ec09d6c1f1edb6550fc75354003bb663a40e4999",
        "VP-AGM-012",
        "4-bit add/subtract shared-constant emit",
    ),
    (
        "9ba3847c9e2170483eefaf71f287d0671a6e40ffe7ca8fea7d430c6bb7e2d02d",
        "VP-AGM-012",
        "8-bit add/subtract shared-constant emit",
    ),
    (
        "fbd0362495b0b1589171ee8774f2e1cb6da05867c37f719767a36a3bcda57f92",
        "VP-AGM-012",
        "8-bit priority shared-constant emit",
    ),
    (
        "f82dda520a9b57b3164f61a2b1fc996c3a480d147f78ee962f0ac2112ae7ffd0",
        "VP-AGM-012",
        "5-percent utilization shared-constant emit",
    ),
    (
        "b8ab756dba05ff4f678cf70a15ce033164144ab7266407bf380d2ff3d725226a",
        "VP-AGM-012",
        "8-bit logic shared-constant emit (hangs hart)",
    ),
    (
        "72ce36fc78be7569a689d217968598f7320c3e2d5dcccfd5c35e26edc296acb1",
        "VP-AGM-013",
        "5-percent utilization structural state digest",
    ),
    (
        "1e7098f2fc326c7611223a975271c771446c3e41abfc62682ed5a7d8641f8be0",
        "VP-AGM-014",
        "8-bit add/subtract structural newly-routable emit",
    ),
    (
        "e8b31fba4859937ab2993b9045cae113da4042e0d65c76d1c33fcb593b57a8bb",
        "VP-AGM-014",
        "8-bit compare structural newly-routable emit",
    ),
    (
        "a339ad6fd90dc4f3eefc5c432cc4a1bb3255d6f0ad24e176479188743295ac27",
        "VP-AGM-014",
        "8-bit logic newly-routable emit",
    ),
    (
        "48d2d5eabf1ac247259b8f805fa051c6f808cc80ed98ee9a6e8e04b564a0728c",
        "VP-AGM-015",
        "16-bit add/subtract structural rebuilt gap emit",
    ),
    (
        "b9ed8c4b9e7517d41be4618b502bc8dd365d389ecef4f1a37491b097293ff826",
        "VP-AGM-015",
        "paired 1/2/4-bit compare structural rebuilt gap emit",
    ),
    (
        "f82e5533be457e4b918ede13ab834690ebbc7e8fdf302a1f45271cb4a0d1118e",
        "VP-AGM-015",
        "dual 4-bit LFSR structural rebuilt gap emit",
    ),
    (
        "1f54814ad0ff4f24180b8b3cb695d3194564efc2fa22b5fb0ada72ea4b1f829e",
        "VP-AGM-015",
        "clock-enable FSM structural rebuilt gap emit",
    ),
    (
        "6d5e46d8c135c8f9ab1c266585e339c3afb8f33c48c4f83b77e32379bbfffcc4",
        "VP-AGM-015",
        "2-bit shift structural rebuilt gap emit",
    ),
    (
        "0486b52e41edeb31ff6ebeaef361244bb01301a79be238dbb559deb46e4e02ae",
        "VP-AGM-015",
        "4-bit right shift structural rebuilt gap emit",
    ),
    (
        "a0e6226f3e9e0bf5190e672799c495918c42dadb20b9676157411271ab5c9c82",
        "VP-AGM-016",
        "4-bit add/subtract structural rebuilt gap emit",
    ),
    (
        "4bf17468b9d29a1efdc5f258192925339579fb68e36b34b6fc7f3a7f25457f1f",
        "VP-AGM-016",
        "8-bit priority rebuilt gap emit",
    ),
    (
        "6cb7fb208f4c1dc8c520b7186cbb048d9aa3db7832c70bf6b297a2978c6fa0e6",
        "VP-AGM-016",
        "4-bit rotate structural rebuilt gap emit",
    ),
    (
        "60743d5fd59c9bfd034cb51d3cea8b337e84ff0c67fc4a623d139a21c07468c1",
        "VP-AGM-017",
        "4-bit multiply structural rebuilt gap emit",
    ),
    (
        "649dcc2f42008749f0cf107f66e2c7ec6cdee8c7edb03df95d1ce3389578f9ad",
        "VP-AGM-017",
        "5-percent utilization rebuilt gap emit",
    ),
    (
        "05cdaacfe1d438be9b7d24e820e5c60942b42437bf823242df0aec37e03427fc",
        "VP-AGM-019",
        "16-bit add/subtract structural, post-cofactor",
    ),
    (
        "35c975b0a38ed7252577c3d093f2bee6e5639bb26e2dddf7f2e422361e83deee",
        "VP-AGM-019",
        "16-bit add/subtract retained nonportable readback route",
    ),
    (
        "29793569a57a3ab04f7762daa17dcac6b3d41787f8e4bd0386ebad0ec5aca2c8",
        "VP-AGM-019",
        "4-bit multiply structural, post-cofactor",
    ),
    (
        "a30e319eb4e9395b8e2cdfb5be686dc7806eeed962b7901a23d46dfcb546e1a0",
        "VP-AGM-019",
        "5-percent utilization structural, post-cofactor",
    ),
    (
        "5032942cdfc30aee330b600a75eb44d41c85b1a9b7ab1af89de9814c04a36619",
        "VP-AGM-018",
        "PIN_10 held-input rebuilt gap emit",
    ),
];
pub const KNOWN_SILICON_NEGATIVE_DESIGNS: &[(&str, &str, &str)] = &[
    (
        "cfbe0b417c5c1e284f6e2f580bffb20ffbe9180d0e52831286e1f485de0b745f",
        "VP-AGM-001",
        "MCU ALU handshake logical composition",
    ),
    (
        "2a74d54a443eaf573a7097aee474bf011f3e8b256831e2a13e221fb1a7cd8c2e",
        "VP-AGM-003",
        "clock-enable FSM logical composition",
    ),
    (
        "3601986a419af8810c87442d9b573ae2418c7a94e227ccc49ca71a7ca38a4c18",
        "VP-AGM-004",
        "rotate logical composition",
    ),
    (
        "18f2a6ecf2f90da5ad8101ccff1f1a15f6ce414f9168e64ee618c99bdda3d9eb",
        "VP-AGM-005",
        "one-bit add/subtract logical composition",
    ),
    (
        "60c4598e7ad4bd5ab2ee10cb683c4a2ec6c1535b25d16a4c5801e19fb4d78bd8",
        "VP-AGM-008",
        "PIN_12 held-input logical composition",
    ),
    (
        "e551b97f97e43ecd91e6a08cbfdc04d8539162023cd71698cfeccf53d6a0aa8a",
        "VP-AGM-008",
        "PIN_10 held-input logical composition",
    ),
    (
        "e03cb683f11999ccdede468b1ccfaf95aa62b0e027a097b714242c82b40e07b5",
        "VP-AGM-009",
        "20-percent utilization logical composition",
    ),
    (
        "091d55a8274b135088e4ce4013ed2a43d670ac0e303acb331ed9bcadae7a3301",
        "VP-AGM-012",
        "4-bit add/subtract shared-constant logical composition",
    ),
    (
        "feb8618c8d8a0aaee93d2f0ae7d753cd7a6f89ce5895037b693105e418dae6ca",
        "VP-AGM-012",
        "8-bit add/subtract shared-constant logical composition",
    ),
    (
        "536d9d0c265b577b9515b56e97bc5c50738d87238f4d56cb2107e6d999b81c8c",
        "VP-AGM-012",
        "8-bit priority shared-constant logical composition",
    ),
    (
        "0bdc08a1dd69ef0c6a06943714918db58ed60179d35a3ccb92d91552dcc900be",
        "VP-AGM-012",
        "5-percent utilization shared-constant logical composition",
    ),
    (
        "1bddb34fd0711a1f07c0ed88670e1c5fef12f42e0e2553d43cc81f929140ba64",
        "VP-AGM-012",
        "8-bit logic shared-constant logical composition",
    ),
    (
        "cd9f9d9e4551f68f994e3c0fc85a2f3037262b3aa595eee7e79f52b680e254eb",
        "VP-AGM-013",
        "5-percent utilization structural logical composition",
    ),
    (
        "27dc3bcba2db80b18c04ed28a9bde721a332326f6a1df0a3d38bb04cf7aacd64",
        "VP-AGM-014",
        "8-bit add/subtract structural logical composition",
    ),
    (
        "31039d2cc78458800352464082efcbf6a3529e586e6c07bd29d0b1cc9e48c5d0",
        "VP-AGM-014",
        "8-bit compare structural logical composition",
    ),
    (
        "e5577bd862ccde73e854f2e13db109405bcdee767e433d19071757529dfe6a73",
        "VP-AGM-014",
        "8-bit logic logical composition",
    ),
    (
        "93b745d53b437110c5ba476870c2ff55625832ae8838df6e219e98a28f000d50",
        "VP-AGM-015",
        "16-bit add/subtract structural rebuilt gap emit logical composition",
    ),
    (
        "deb24066916574538432c3d8e95d99a4f08e15d0eea382750067302957fd2ebb",
        "VP-AGM-015",
        "paired 1/2/4-bit compare structural rebuilt gap emit logical composition",
    ),
    (
        "5c16a4db1af95a7b8958e8816b7fd9956762b95c954f6a7c94f2e4103ecc8ef5",
        "VP-AGM-015",
        "dual 4-bit LFSR structural rebuilt gap emit logical composition",
    ),
    (
        "c7098e8e052b700ba185e99273d86c69337b55dbe265f2bcf7c136913921c67c",
        "VP-AGM-015",
        "clock-enable FSM structural rebuilt gap emit logical composition",
    ),
    (
        "68bb2537c44e2cac039fa2e5d104ba95cd890177741406b3de5ca1d94822a6ad",
        "VP-AGM-015",
        "2-bit shift structural rebuilt gap emit logical composition",
    ),
    (
        "492f7d863175c0630ef88ab89900fac0ddc887c390e18a9f7be2a4fef49fa30e",
        "VP-AGM-015",
        "4-bit right shift structural rebuilt gap emit logical composition",
    ),
    (
        "6bf9b40d4afdac031a90ba6f751c810e4094dbecb11f6354ea655bfa799c88f3",
        "VP-AGM-016",
        "4-bit add/subtract structural rebuilt gap emit logical composition",
    ),
    (
        "307f9eaf9a083ab940eaf8cecace23c597ba5422876cb29b2ed005a0a27bde2b",
        "VP-AGM-016",
        "8-bit priority rebuilt gap emit logical composition",
    ),
    (
        "1fa3671f4a5e9dd1f7b18a4fefcbe28bfee3d76d83cc2d0f2b59ad2c17dc4bf6",
        "VP-AGM-016",
        "4-bit rotate structural rebuilt gap emit logical composition",
    ),
    (
        "4d8ebb927e4089e0e26826832087acd0359582815544324b98b4712cc5646920",
        "VP-AGM-017",
        "4-bit multiply structural rebuilt gap emit logical composition",
    ),
    (
        "a2ed91c29868a4757af518a7036f393ca2108745ad12e696c38901f543150f7c",
        "VP-AGM-017",
        "5-percent utilization rebuilt gap emit logical composition",
    ),
    (
        "237c0ae935ee109c91e8478ef047384a17bb9f67db9de08b896475f892c6ee01",
        "VP-AGM-018",
        "PIN_10 held-input rebuilt gap emit logical composition",
    ),
    (
        "5d7437c251a6f43b17cc74febc322e7c76e4cec7f6568a377f3933213454b484",
        "VP-AGM-019",
        "4-bit multiply structural post-cofactor logical composition",
    ),
    (
        "bf57c57162ca0c6014f1cc7f6e349d8913af26f7c4b384ed3ed74c6fbce9852f",
        "VP-AGM-019",
        "5-percent utilization structural post-cofactor logical composition",
    ),
];

/// The route/placement-independent part of a routed top module.
fn logical_design_projection(module: &Map<String, Value>) -> Map<String, Value> {
    let mut projection = Map::new();
    for (key, value) in module {
        if key == "attributes" || key == "settings" {
            continue;
        }
        if key == "cells" || key == "netnames" {
            let mut items = Map::new();
            if let Some(map) = value.as_object() {
                for (name, item) in map {
                    let stripped: Map<String, Value> = item
                        .as_object()
                        .map(|item| {
                            item.iter()
                                .filter(|(k, _)| *k != "attributes")
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect()
                        })
                        .unwrap_or_default();
                    items.insert(name.clone(), Value::Object(stripped));
                }
            }
            projection.insert(key.clone(), Value::Object(items));
        } else {
            projection.insert(key.clone(), value.clone());
        }
    }
    projection
}

/// Hash a synthesized module without placement or routing annotations.
pub fn logical_design_digest(module: &Map<String, Value>) -> String {
    let mut document = Map::new();
    document.insert("schema".into(), Value::from(LOGICAL_DESIGN_DIGEST_SCHEMA));
    document.insert(
        "module".into(),
        Value::Object(logical_design_projection(module)),
    );
    crate::py::sha256_hex(dumps_sorted(&Value::Object(document)).as_bytes())
}

static BEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());
static HOP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"X(\d+)Y(\d+)_OMUX(\d+)\.X\d+Y\d+_OMUX(\d+)").unwrap());

/// Nets where a combinational slice presents on two OMUX wires at once.
pub fn combinational_copresentations(module: &Map<String, Value>) -> Result<Vec<String>> {
    let mut registered = std::collections::HashMap::new();
    let empty = Map::new();
    let cells = module
        .get("cells")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for cell in cells.values() {
        let attrs = cell
            .get("attributes")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let bel = attrs
            .get("NEXTPNR_BEL")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(c) = BEL.captures(bel) {
            let params = cell
                .get("parameters")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let used = super::pyjson::py_str(Some(
                params.get("FF_USED").unwrap_or(&Value::String("0".into())),
            ));
            let used = i64::from_str_radix(used.trim(), 2)?;
            registered.insert(
                (
                    c[1].parse::<i64>()?,
                    c[2].parse::<i64>()?,
                    c[3].parse::<i64>()?,
                ),
                used != 0,
            );
        }
    }
    let mut found = Vec::new();
    let netnames = module
        .get("netnames")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for (name, net) in netnames {
        let attrs = net
            .get("attributes")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let route = attrs.get("ROUTING").and_then(Value::as_str).unwrap_or("");
        for c in HOP.captures_iter(route) {
            let (x, y): (i64, i64) = (c[1].parse()?, c[2].parse()?);
            let (src, dst): (i64, i64) = (c[3].parse()?, c[4].parse()?);
            if src % 3 != 2 || dst != src - 1 || (x, y) == (14, 4) {
                continue;
            }
            if !registered.get(&(x, y, src / 3)).copied().unwrap_or(false) {
                found.push(format!("{name} @ X{}Y{}_SLICE{}", &c[1], &c[2], src / 3));
            }
        }
    }
    Ok(found)
}

/// Refuse a routed module whose exact logical cell graph is retained bad.
pub fn refuse_known_silicon_negative_design(
    module: &Map<String, Value>,
    options: &Options,
) -> Result<()> {
    let digest = logical_design_digest(module);
    let Some((_, defect, scope)) = KNOWN_SILICON_NEGATIVE_DESIGNS
        .iter()
        .find(|(d, _, _)| *d == digest)
    else {
        return Ok(());
    };
    if options.env("AGRV2K_COPRESENT_REQUALIFY") == Some("1") {
        let offenders = combinational_copresentations(module)?;
        if offenders.is_empty() {
            eprintln!(
                "\n*** REQUALIFICATION BUILD -- NOT A RELEASE IMAGE ***\n{defect} ({scope}) is fenced \
                 silicon-negative, SHA-256 {digest}.\nThis route contains zero combinational co-presentations, so \
                 the fence is bypassed to produce an image for the board.\nThe result is UNWITNESSED. Do not score \
                 it, do not ship it, and do not lift the fence without a silicon result.\n"
            );
            return Ok(());
        }
        let text = format!(
            "AGRV2K_COPRESENT_REQUALIFY set but this route still has {} combinational co-presentation(s), e.g. \
             {}; refusing as usual.\n",
            offenders.len(),
            offenders[0]
        );
        print!("{text}");
        eprint!("{text}");
    }
    bail!(
        "known silicon-negative logical design for {defect} ({scope}), SHA-256 {digest}; refusing rerouted \
         variants of the retained composition"
    )
}

/// Refuse a canonical image digest if retained evidence says it is wrong.
pub fn refuse_known_silicon_negative_digest(digest: &str) -> Result<()> {
    let lower = digest.to_lowercase();
    if let Some((_, defect, scope)) = KNOWN_SILICON_NEGATIVE_IMAGES
        .iter()
        .find(|(d, _, _)| *d == lower)
    {
        bail!(
            "known silicon-negative image for {defect} ({scope}), SHA-256 {digest}; refusing exact image"
        );
    }
    Ok(())
}

/// Hash and check a CRC-finalized canonical uncompressed image.
pub fn refuse_known_silicon_negative_image(header: &[u8], image: &[u8]) -> Result<()> {
    let mut data = header.to_vec();
    data.extend_from_slice(image);
    refuse_known_silicon_negative_digest(&crate::py::sha256_hex(&data))
}
