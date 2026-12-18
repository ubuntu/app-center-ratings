// Copyright 2023 Canonical Ltd.
// See LICENSE file for licensing details.

use std::path::Path;

fn init_proto() -> Result<(), Box<dyn std::error::Error>> {
    // Define the path to the output directory within the `src` folder
    let out_dir = Path::new("src/proto");
    std::fs::create_dir_all(out_dir)?;

    let descriptor_set_path = format!(
        "{}/ratings_descriptor.bin",
        std::env::var("OUT_DIR").unwrap()
    );

    let files = &[
        "proto/ratings_features_app.proto",
        "proto/ratings_features_chart.proto",
        "proto/ratings_features_user.proto",
        "proto/ratings_features_common.proto",
    ];

    tonic_prost_build::configure()
        .protoc_arg("--experimental_allow_proto3_optional") // needed to run on GHA because it's jammy
        .build_server(true)
        .file_descriptor_set_path(descriptor_set_path)
        .out_dir(out_dir)
        .type_attribute("Category", "#[derive(sqlx::Type, strum::EnumString)]")
        .type_attribute(
            "Category",
            r#"#[strum(serialize_all = "kebab_case", ascii_case_insensitive)]"#,
        )
        .compile_protos(files, &["proto"])?;

    if std::env::var("SKIP_CACHE").is_ok() {
        println!("cargo:rustc-cfg=feature=\"skip_cache\"");
    }

    Ok(())
}

fn update_rock_version() -> Result<(), Box<dyn std::error::Error>> {
    let version = env!("CARGO_PKG_VERSION");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("rockcraft.yaml");
    println!("cargo:rerun-if-changed={}", manifest.display());

    let original = std::fs::read_to_string(&manifest)?;
    let mut updated = String::with_capacity(original.len());
    let mut found = false;

    // Rockcraft uses a top-level scalar version. Preserve the rest of the YAML verbatim.
    for line in original.split_inclusive('\n') {
        let Some(value) = line.strip_prefix("version:") else {
            updated.push_str(line);
            continue;
        };
        if found {
            return Err(format!("Duplicate top-level version in {}", manifest.display()).into());
        }
        found = true;

        let suffix = value.find('#').unwrap_or(value.len());
        let (scalar, comment) = value.split_at(suffix);
        let trimmed = scalar.trim_end();
        updated.push_str("version: ");
        updated.push_str(version);
        updated.push_str(&scalar[trimmed.len()..]);
        updated.push_str(comment);
    }

    if !found {
        return Err(format!("Missing top-level version in {}", manifest.display()).into());
    }
    if updated != original {
        std::fs::write(&manifest, updated)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_proto()?;
    update_rock_version()?;

    Ok(())
}
