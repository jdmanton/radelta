use radelta_native::{compress_lossy_u16, compress_u16, set_metadata, Dims, LossyOptions, Options};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_radelta"))
        .arg("verify")
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

fn rejected(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    for args in [&["--json"][..], &["--json", "--decode"][..]] {
        let output = run(path, args);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stdout, b"{\"ok\":false}\n");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn reports_counts_and_rejects_corruption() {
    let file = Path::new("tests/fixtures/rdm2_reference_v1.rdlt");
    let output = run(file, &["--json"]);
    assert!(output.status.success());
    let json = String::from_utf8(output.stdout).unwrap();
    assert!(json.contains(r#""volumes":4,"units":4,"blocks":8"#));
    let output = run(file, &["--quiet", "--decode"]);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
    assert_eq!(run(file, &["--unknown"]).status.code(), Some(2));

    let path = std::env::temp_dir().join(format!("verify-{}.rdlt", std::process::id()));
    let mut data = fs::read(file).unwrap();
    *data.last_mut().unwrap() ^= 1;
    rejected(&path, &data);
    let err = run(&path, &["--quiet"]);
    assert!(err.stdout.is_empty());
    assert!(String::from_utf8_lossy(&err.stderr).contains("T=1, C=1, Z=0"));

    let data = fs::read("tests/fixtures/rdl1_reference_v1.rdlt").unwrap();
    rejected(&path, &data[..data.len() - 1]);
    let mut trailing = data.clone();
    trailing.push(0);
    rejected(&path, &trailing);
    let mut header = data.clone();
    header[29] ^= 1;
    rejected(&path, &header);
    let mut metadata = data;
    set_metadata(&mut metadata, b"opaque metadata").unwrap();
    fs::write(&path, &metadata).unwrap();
    assert!(run(&path, &[]).status.success());
    let last_payload = metadata.len() - 17;
    metadata[last_payload] ^= 1;
    rejected(&path, &metadata);
    fs::remove_file(path).unwrap();
}

#[test]
fn verifies_entropy_coded_volumes_and_distinguishes_decode_errors() {
    let path = std::env::temp_dir().join(format!("verify-codec-{}.rdlt", std::process::id()));
    let dims = Dims {
        x: 128,
        y: 64,
        z: 8,
    };
    let pixels = vec![100; dims.voxels().unwrap()];
    for mut data in [
        compress_u16(&pixels, dims, Options::default()).unwrap(),
        compress_lossy_u16(&pixels, dims, LossyOptions::default()).unwrap(),
    ] {
        fs::write(&path, &data).unwrap();
        for args in [&[][..], &["--decode"][..]] {
            let output = run(&path, args);
            assert!(output.status.success());
            assert!(String::from_utf8_lossy(&output.stdout).contains("Integrity:         OK"));
        }
        *data.last_mut().unwrap() ^= 1;
        rejected(&path, &data);
    }

    // A valid checksum cannot establish that decoded symbols are in range.
    let tiny = Dims { x: 3, y: 2, z: 1 };
    let mut raw = compress_lossy_u16(&[7; 6], tiny, LossyOptions::default()).unwrap();
    let start = 66;
    assert_eq!(&raw[start + 8..start + 12], &u32::MAX.to_le_bytes());
    raw[start + 16] = 255;
    let end = raw.len() - 4;
    let crc = crc32fast::hash(&raw[start..end]);
    raw[end..].copy_from_slice(&crc.to_le_bytes());
    fs::write(&path, raw).unwrap();
    assert!(run(&path, &[]).status.success());
    let output = run(&path, &["--decode"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("q maximum"));
    fs::remove_file(path).unwrap();
}
