use std::{fs,path::Path};
use weird_agrv2k::{Options,bitgen,data::Data,logic::{carry,carry_validate,mcu_endpoint},validate::{special_routes,clock_validate,congestion}};
fn main()->anyhow::Result<()> {
 let args:Vec<_>=std::env::args().collect();
 let meta:serde_json::Value=serde_json::from_str(&fs::read_to_string(&args[5])?)?;
 let mut options=Options::from_vars(meta["environment"].as_object().unwrap().iter().map(|(k,v)|(k.clone(),v.as_str().unwrap().to_string())));
 let root=Path::new(&args[3]);let data=Data::new(root,None);
 let db=&args[4];
 let snapshot=special_routes::load_validated_routed_json(Path::new(&args[1]),"pre-emission",&data.chipdb,&options,Some(db))?;
 let top=&snapshot.document["modules"]["top"];
 carry_validate::validate_routed_carry(top,&carry::load_qualified_sites(&data)?,16,&options)?;
 let canonical=special_routes::canonical_routed_sha256(&snapshot.raw);
 clock_validate::validate_routed_clock(&snapshot.document,&data.chipdb,&options,Some(&canonical),true)?;
 mcu_endpoint::validate_module_mcu_endpoints(top,&data)?;
 congestion::validate_document(&snapshot.document,&data.chipdb,Some("AGRV2KQ32"))?;
 let staged=format!("{}.validated.json",args[2]);fs::write(&staged,&snapshot.raw)?;
 options.set("AGRV2K_VALIDATED_ROUTED_SHA256",&snapshot.sha256);
 let out=bitgen::to_bin(Path::new(&staged),Path::new(&args[2]),root,&options)?;
 for l in out.log {println!("{l}");}println!("PASS: all pre-emission guards, {} image bytes",out.image.len());Ok(())
}
