pub static RECORD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/service-metadata.bin"));

#[cfg(test)]
mod tests {
    use super::RECORD;
    use serde_json::json;

    #[test]
    fn embedded_record_matches_build_identity_version_and_target() {
        let header = b"\0ATIMAGE_SERVICE_METADATA_V1\0";
        let footer = b"\0ATIMAGE_SERVICE_METADATA_END\0";
        assert!(RECORD.starts_with(header));
        let start = header.len() + 4;
        let length = u32::from_le_bytes(RECORD[header.len()..start].try_into().unwrap()) as usize;
        assert_eq!(&RECORD[start + length..], footer);
        let metadata: serde_json::Value =
            serde_json::from_slice(&RECORD[start..start + length]).unwrap();
        assert_eq!(
            metadata,
            json!({
                "schemaVersion": 1, "appId": "com.attson.image", "service": "atimage-service",
                "version": env!("CARGO_PKG_VERSION"),
                "target": if cfg!(target_os = "macos") {
                    if cfg!(target_arch = "aarch64") { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" }
                } else if cfg!(target_os = "linux") {
                    if cfg!(target_arch = "aarch64") { "aarch64-unknown-linux-gnu" } else { "x86_64-unknown-linux-gnu" }
                } else { "x86_64-pc-windows-msvc" }
            })
        );
    }
}
