//! Entry point: `fachverfahren-import <description.yaml> <target.gpkg>`.

use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use fachverfahren_import::{Description, Import, Wfs};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [path, target] = arguments.as_slice() else {
        return Err("usage: fachverfahren-import <description.yaml> <target.gpkg>".into());
    };
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let description = Description::parse(&text)?;
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    let import = Import {
        description: &description,
        folder: path.parent().unwrap_or(Path::new("")),
        service: &Wfs {
            url: description.source.wfs.clone().unwrap_or_default(),
        },
        now: Utc::now(),
    };
    for (layer, count) in import.run(target)? {
        println!("{layer}: {count} objects");
    }
    println!("written to {}", target.display());
    Ok(())
}
