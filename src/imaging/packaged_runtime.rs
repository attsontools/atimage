use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::ocr::OcrRuntime;
use crate::ImageError;

const MAX_DESCRIPTOR_BYTES: u64 = 256 * 1024;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Descriptor {
    schema_version: u32,
    target: String,
    tesseract: Value,
    tessdata: Value,
    gstreamer: Option<Value>,
    files: std::collections::BTreeMap<String, String>,
}

pub fn load_ocr_runtime(root: &Path) -> Result<OcrRuntime, ImageError> {
    if fs::symlink_metadata(root)
        .map_err(|_| unavailable())?
        .file_type()
        .is_symlink()
    {
        return Err(unavailable());
    }
    let root = root.canonicalize().map_err(|_| unavailable())?;
    let bytes = read_bounded(&root.join("manifest.json"), MAX_DESCRIPTOR_BYTES)?;
    let descriptor: Descriptor = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    let policy: Value = serde_json::from_str(include_str!("../../runtime-manifest.json"))
        .map_err(|_| unavailable())?;
    let target = current_target();
    if descriptor.schema_version != 1
        || descriptor.target != target
        || descriptor.tesseract != policy["tesseract"]
        || descriptor.tessdata != policy["tessdata"]
        || descriptor.gstreamer
            != if cfg!(target_os = "linux") {
                Some(policy["gstreamer"].clone())
            } else {
                None
            }
    {
        return Err(unavailable());
    }
    let expected = expected_files(&policy)?;
    if descriptor.files.keys().cloned().collect::<BTreeSet<_>>() != expected {
        return Err(unavailable());
    }
    let mut actual = BTreeSet::new();
    collect_files(&root, &root, &mut actual)?;
    let mut inventory = expected;
    inventory.insert("manifest.json".into());
    if inventory != actual {
        return Err(unavailable());
    }
    let mut total = 0_u64;
    for (relative, hash) in &descriptor.files {
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(unavailable());
        }
        let file = root.join(relative);
        if file.canonicalize().map_err(|_| unavailable())? != file {
            return Err(unavailable());
        }
        let limit = if relative.starts_with("tesseract/bin/") {
            64 * 1024 * 1024
        } else if relative.ends_with(".traineddata") {
            16 * 1024 * 1024
        } else if relative.starts_with("gstreamer/") {
            32 * 1024 * 1024
        } else {
            2 * 1024 * 1024
        };
        let bytes = read_bounded(&file, limit)?;
        total += bytes.len() as u64;
        if total > MAX_TOTAL_BYTES || hex::encode(Sha256::digest(&bytes)) != *hash {
            return Err(unavailable());
        }
    }
    if read_bounded(&root.join("tesseract/VERSION"), 32)? != b"5.5.3\n" {
        return Err(unavailable());
    }
    OcrRuntime::new(
        &root,
        root.join(format!(
            "tesseract/bin/tesseract{}",
            std::env::consts::EXE_SUFFIX
        )),
        Some(root.join("tesseract/tessdata")),
    )
}

pub fn for_current_executable() -> Option<OcrRuntime> {
    let executable = std::env::current_exe().ok()?;
    let root = runtime_root_for_executable(&executable)?;
    let runtime = load_ocr_runtime(&root).ok()?;
    #[cfg(target_os = "linux")]
    {
        std::env::set_var("GST_PLUGIN_PATH_1_0", root.join("gstreamer/plugins"));
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", "");
        std::env::set_var("GST_REGISTRY_FORK", "no");
    }
    Some(runtime)
}

fn runtime_root_for_executable(executable: &Path) -> Option<PathBuf> {
    let parent = executable.parent()?;
    let candidates = [
        Some(parent.join("runtime")),
        parent.parent().map(|root| root.join("runtime")),
        parent.parent().map(|root| root.join("Resources/runtime")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|root| root.join("manifest.json").is_file())
}
fn current_target() -> &'static str {
    if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "aarch64-apple-darwin"
        } else {
            "x86_64-apple-darwin"
        }
    } else if cfg!(target_os = "linux") {
        if cfg!(target_arch = "aarch64") {
            "aarch64-unknown-linux-gnu"
        } else {
            "x86_64-unknown-linux-gnu"
        }
    } else {
        "x86_64-pc-windows-msvc"
    }
}
fn expected_files(policy: &Value) -> Result<BTreeSet<String>, ImageError> {
    let mut paths = BTreeSet::from([
        "tesseract/VERSION".into(),
        format!("tesseract/bin/tesseract{}", std::env::consts::EXE_SUFFIX),
        "notices/tessdata-LICENSE".into(),
        "notices/THIRD_PARTY_NOTICES.md".into(),
    ]);
    for language in strings(&policy["tessdata"]["languages"])? {
        paths.insert(format!("tesseract/tessdata/{language}.traineddata"));
    }
    for license in strings(&policy["licenses"])?
        .into_iter()
        .chain(strings(&policy["targets"][current_target()]["licenses"])?)
    {
        paths.insert(format!("notices/licenses/{license}-copyright"));
    }
    if cfg!(target_os = "linux") {
        paths.insert("gstreamer/VERSION".into());
        for name in strings(&policy["gstreamer"]["plugins"])? {
            paths.insert(format!("gstreamer/plugins/{name}"));
        }
        for name in strings(&policy["gstreamer"]["libraries"])? {
            paths.insert(format!("gstreamer/lib/{name}"));
        }
        for name in [
            "GStreamer-LGPL-2.1.txt",
            "gstreamer-plugins-base-copyright",
            "gstreamer-plugins-good-copyright",
            "libvpx-copyright",
        ] {
            paths.insert(format!("notices/{name}"));
        }
    }
    Ok(paths)
}
fn strings(value: &Value) -> Result<Vec<&str>, ImageError> {
    value
        .as_array()
        .ok_or_else(unavailable)?
        .iter()
        .map(|value| value.as_str().ok_or_else(unavailable))
        .collect()
}
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, ImageError> {
    use std::io::Read;
    let metadata = fs::symlink_metadata(path).map_err(|_| unavailable())?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > limit {
        return Err(unavailable());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| unavailable())?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable())?;
    if bytes.len() as u64 > limit {
        return Err(unavailable());
    }
    Ok(bytes)
}
fn collect_files(
    root: &Path,
    directory: &Path,
    files: &mut BTreeSet<String>,
) -> Result<(), ImageError> {
    if files.len() > 64 {
        return Err(unavailable());
    }
    for entry in fs::read_dir(directory).map_err(|_| unavailable())? {
        let entry = entry.map_err(|_| unavailable())?;
        let kind = entry.file_type().map_err(|_| unavailable())?;
        if kind.is_dir() {
            if entry.path().components().count() > root.components().count() + 4 {
                return Err(unavailable());
            }
            collect_files(root, &entry.path(), files)?;
        } else if kind.is_file() {
            files.insert(
                entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|_| unavailable())?
                    .to_str()
                    .ok_or_else(unavailable)?
                    .replace('\\', "/"),
            );
        } else {
            return Err(unavailable());
        }
    }
    Ok(())
}
fn unavailable() -> ImageError {
    ImageError::new("IMAGE_OCR_RUNTIME_INVALID", "OCR runtime is unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::fs;

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let policy: Value =
            serde_json::from_str(include_str!("../../runtime-manifest.json")).unwrap();
        let mut files = serde_json::Map::new();
        let mut paths = vec![
            "tesseract/VERSION".to_string(),
            format!("tesseract/bin/tesseract{}", std::env::consts::EXE_SUFFIX),
            "notices/tessdata-LICENSE".to_string(),
            "notices/THIRD_PARTY_NOTICES.md".to_string(),
        ];
        for language in policy["tessdata"]["languages"].as_array().unwrap() {
            paths.push(format!(
                "tesseract/tessdata/{}.traineddata",
                language.as_str().unwrap()
            ));
        }
        for license in policy["licenses"].as_array().unwrap().iter().chain(
            policy["targets"][current_target()]["licenses"]
                .as_array()
                .unwrap(),
        ) {
            paths.push(format!(
                "notices/licenses/{}-copyright",
                license.as_str().unwrap()
            ));
        }
        #[cfg(target_os = "linux")]
        {
            paths.push("gstreamer/VERSION".into());
            for name in policy["gstreamer"]["plugins"].as_array().unwrap() {
                paths.push(format!("gstreamer/plugins/{}", name.as_str().unwrap()));
            }
            for name in policy["gstreamer"]["libraries"].as_array().unwrap() {
                paths.push(format!("gstreamer/lib/{}", name.as_str().unwrap()));
            }
            for name in [
                "GStreamer-LGPL-2.1.txt",
                "gstreamer-plugins-base-copyright",
                "gstreamer-plugins-good-copyright",
                "libvpx-copyright",
            ] {
                paths.push(format!("notices/{name}"));
            }
        }
        for path in paths {
            let bytes = if path == "tesseract/VERSION" {
                b"5.5.3\n".to_vec()
            } else {
                format!("fixture:{path}").into_bytes()
            };
            let destination = root.path().join(&path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::write(destination, &bytes).unwrap();
            files.insert(path, json!(hex::encode(Sha256::digest(bytes))));
        }
        let mut descriptor = json!({"schemaVersion":1,"target":current_target(),"tesseract":policy["tesseract"],"tessdata":policy["tessdata"],"files":files});
        if cfg!(target_os = "linux") {
            descriptor["gstreamer"] = policy["gstreamer"].clone();
        }
        fs::write(
            root.path().join("manifest.json"),
            serde_json::to_vec(&descriptor).unwrap(),
        )
        .unwrap();
        root
    }
    fn current_target() -> &'static str {
        if cfg!(target_os = "macos") {
            if cfg!(target_arch = "aarch64") {
                "aarch64-apple-darwin"
            } else {
                "x86_64-apple-darwin"
            }
        } else if cfg!(target_os = "linux") {
            if cfg!(target_arch = "aarch64") {
                "aarch64-unknown-linux-gnu"
            } else {
                "x86_64-unknown-linux-gnu"
            }
        } else {
            "x86_64-pc-windows-msvc"
        }
    }
    #[test]
    fn locates_only_packaged_plugin_and_desktop_runtime_roots() {
        for (executable, relative) in [
            ("package/native/atimage-service", "package/runtime"),
            (
                "AT.Image.app/Contents/MacOS/atimage-service",
                "AT.Image.app/Contents/Resources/runtime",
            ),
            ("desktop/atimage-service.exe", "desktop/runtime"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().join(relative);
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("manifest.json"), "{}").unwrap();
            assert_eq!(
                runtime_root_for_executable(&directory.path().join(executable)),
                Some(root)
            );
        }
        assert!(runtime_root_for_executable(Path::new("/unrelated/atimage-service")).is_none());
    }
    #[test]
    fn enables_ocr_only_from_a_complete_packaged_descriptor() {
        let root = fixture();
        assert!(load_ocr_runtime(root.path()).is_ok());
        fs::write(
            root.path().join("tesseract/tessdata/eng.traineddata"),
            "tampered",
        )
        .unwrap();
        let error = load_ocr_runtime(root.path()).unwrap_err();
        assert_eq!(error.code, "IMAGE_OCR_RUNTIME_INVALID");
        assert!(!error.message.contains(root.path().to_str().unwrap()));
    }
    #[test]
    fn rejects_wrong_target_version_extra_files_and_unbounded_descriptors() {
        for change in ["target", "version", "extra", "oversized"] {
            let root = fixture();
            let mut value: Value =
                serde_json::from_slice(&fs::read(root.path().join("manifest.json")).unwrap())
                    .unwrap();
            match change {
                "target" => value["target"] = json!("unsupported-target"),
                "version" => value["tesseract"]["version"] = json!("5.5.30"),
                "extra" => {
                    fs::write(root.path().join("rogue.dll"), "rogue").unwrap();
                }
                _ => {}
            }
            fs::write(
                root.path().join("manifest.json"),
                if change == "oversized" {
                    vec![b' '; 262145]
                } else {
                    serde_json::to_vec(&value).unwrap()
                },
            )
            .unwrap();
            assert!(load_ocr_runtime(root.path()).is_err(), "{change}");
        }
    }
    #[cfg(unix)]
    #[test]
    fn rejects_runtime_symlinks_even_if_they_point_inside_the_runtime_root() {
        let root = fixture();
        let data = root.path().join("tesseract/tessdata/eng.traineddata");
        fs::rename(&data, root.path().join("model")).unwrap();
        std::os::unix::fs::symlink(root.path().join("model"), data).unwrap();
        assert!(load_ocr_runtime(root.path()).is_err());
    }
}
