use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use cyder_api::proxy::endpoint_contract::{
    EndpointId, EntryKind, ProtocolPolicy, PublishedOperation, published_routes,
};
use cyder_domain::{
    channel::{ChannelApiId, ChannelType},
    enums::{DownstreamProtocol, RequestOperation, UpstreamProtocol},
};
use serde::Deserialize;

const SCHEMA_VERSION: u32 = 15;
/// The accumulated executable contract this matrix describes. It keeps both
/// delivered channel increments visible instead of naming only the newest one.
const CURRENT_RELEASE: &str = "R10.6/R10.8, R10.4/R10.7, R10.5/R10.9, periodic pricing, database phase 3, and V24 facts, OpenCode Go, and Command Code";
const SOURCE_RELATIVE_PATH: &str = "docs/protocol-compatibility.yaml";
const GENERATED_RELATIVE_PATH: &str = "docs/protocol-compatibility.md";

include!("compatibility_matrix/catalog.rs");

fn main() -> ExitCode {
    match run() {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Compatibility matrix error: {error}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<String, String> {
    let mode = parse_mode(env::args().skip(1))?;
    let root = workspace_root()?;
    let source_path = root.join(SOURCE_RELATIVE_PATH);
    let generated_path = root.join(GENERATED_RELATIVE_PATH);
    let source = fs::read_to_string(&source_path)
        .map_err(|error| format!("read {}: {error}", source_path.display()))?;
    let matrix = parse_and_validate(&source)?;
    let rendered = render_markdown(&matrix);

    match mode {
        Mode::Write => {
            fs::write(&generated_path, rendered)
                .map_err(|error| format!("write {}: {error}", generated_path.display()))?;
            Ok(format!(
                "Wrote {} from {}.",
                GENERATED_RELATIVE_PATH, SOURCE_RELATIVE_PATH
            ))
        }
        Mode::Check => {
            let actual = fs::read_to_string(&generated_path)
                .map_err(|error| format!("read {}: {error}", generated_path.display()))?;
            verify_rendered(&rendered, &actual)?;
            Ok(format!(
                "{} is valid and {} is current.",
                SOURCE_RELATIVE_PATH, GENERATED_RELATIVE_PATH
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Write,
    Check,
}

fn parse_mode(args: impl Iterator<Item = String>) -> Result<Mode, String> {
    let args = args.collect::<Vec<_>>();
    match args.as_slice() {
        [arg] if arg == "--write" => Ok(Mode::Write),
        [arg] if arg == "--check" => Ok(Mode::Check),
        _ => Err("specify exactly one of --write or --check".to_string()),
    }
}

fn workspace_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "server manifest directory has no workspace parent".to_string())
}

include!("compatibility_matrix/validate.rs");
include!("compatibility_matrix/render.rs");
include!("compatibility_matrix/tests.rs");
