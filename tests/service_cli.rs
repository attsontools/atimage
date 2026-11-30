use std::ffi::OsString;
use std::path::PathBuf;

use atimage::parse_service_args;

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn accepts_only_an_explicit_endpoint_and_data_directory() {
    let options = parse_service_args(args(&[
        "--endpoint",
        "/new/endpoint.json",
        "--data-directory",
        "/new/service",
    ]))
    .unwrap();
    assert_eq!(options.endpoint_path, PathBuf::from("/new/endpoint.json"));
    assert_eq!(options.data_directory, PathBuf::from("/new/service"));
}

#[test]
fn rejects_implicit_duplicate_unknown_missing_and_empty_arguments() {
    for invalid in [
        vec![],
        vec!["--endpoint", "/new/endpoint"],
        vec!["--endpoint", "", "--data-directory", "/new/service"],
        vec!["--endpoint", "/new/endpoint", "--data-directory"],
        vec![
            "--endpoint",
            "/new/endpoint",
            "--data-directory",
            "/new/service",
            "--legacy",
        ],
        vec![
            "--endpoint",
            "/new/endpoint",
            "--endpoint",
            "/new/other",
            "--data-directory",
            "/new/service",
        ],
    ] {
        let error = parse_service_args(args(&invalid)).unwrap_err();
        assert_eq!(error.code, "IMAGE_SERVICE_ARGUMENT_INVALID");
        assert!(error.message.starts_with("usage: atimage-service "));
    }
}
