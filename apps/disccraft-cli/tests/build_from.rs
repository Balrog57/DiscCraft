//! M6.754: `disccraft-cli build-from` makes an image from a disc folder and a disc folder from the image, without a
//! project, the files the same.

use std::error::Error;
use std::path::Path;
use std::process::Command;

use disccraft_test_support::TempDir;

fn run(args: &[&Path]) -> Result<String, Box<dyn Error>> {
    let out = Command::new(env!("CARGO_BIN_EXE_disccraft-cli"))
        .arg("build-from")
        .args(args)
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        return Err(format!("{text}{}", String::from_utf8_lossy(&out.stderr)).into());
    }
    Ok(text)
}

#[test]
fn a_folder_becomes_an_image_and_the_image_a_folder() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("cli-build-from")?;
    let video_ts = dir.path().join("made").join("VIDEO_TS");
    std::fs::create_dir_all(&video_ts)?;
    let files = disccraft_test_support::dvd_files();
    for (name, bytes) in &files {
        std::fs::write(video_ts.join(name), bytes)?;
    }
    let image = dir.path().join("copy.iso");
    let said = run(&[&dir.path().join("made"), Path::new("--iso"), &image])?;
    assert!(said.contains("Wrote:"), "{said}");
    let out = dir.path().join("again");
    run(&[&image, Path::new("--out"), &out])?;
    for (name, bytes) in &files {
        assert_eq!(
            &std::fs::read(out.join("VIDEO_TS").join(name))?,
            bytes,
            "{name}"
        );
    }
    // A folder is not made into a folder.
    let refused = run(&[
        &dir.path().join("made"),
        Path::new("--out"),
        &dir.path().join("x"),
    ]);
    assert!(refused.is_err());
    Ok(())
}
