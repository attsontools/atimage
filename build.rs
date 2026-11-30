use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let target = env::var("TARGET").unwrap();
    assert!(target
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
    let metadata = format!(
        "{{\"schemaVersion\":1,\"appId\":\"com.attson.image\",\"service\":\"atimage-service\",\"version\":\"{version}\",\"target\":\"{target}\"}}"
    );
    let mut record = b"\0ATIMAGE_SERVICE_METADATA_V1\0".to_vec();
    record.extend((metadata.len() as u32).to_le_bytes());
    record.extend(metadata.as_bytes());
    record.extend(b"\0ATIMAGE_SERVICE_METADATA_END\0");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("service-metadata.bin"),
        record,
    )
    .unwrap();
}
