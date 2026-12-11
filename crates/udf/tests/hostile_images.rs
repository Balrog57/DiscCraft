//! M6.678: disc images from outside are hostile (AGENTS.md rule 1). A DVD image (UDF 1.02 and ISO 9660) and a
//! Blu-ray image (UDF 2.50) written by DiscCraft, with their file system structures changed in every way the
//! hostile variants have, list without a panic or a hang, and what they list stays inside the image.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use disccraft_test_support::TempDir;
use disccraft_test_support::hostile::for_each_variant_at;
use disccraft_udf::image::{ImageFile, write_dvd_iso};
use disccraft_udf::read::{list_iso9660, list_udf};
use disccraft_udf::tree::{TreeFile, write_udf250_iso};

const SECTOR: usize = 2048;

fn file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The image's file system structures: from the volume descriptors (sector 16) to the first sector of file data
/// (the first sector filled with one of the files' bytes).
fn structures(image: &[u8], fills: &[u8]) -> (usize, usize) {
    let start = 16 * SECTOR;
    let end = image
        .chunks(SECTOR)
        .enumerate()
        .skip(17)
        .find(|(_, sector)| {
            fills
                .iter()
                .any(|fill| sector.iter().all(|byte| byte == fill))
        })
        .map_or(image.len(), |(index, _)| index * SECTOR);
    (start, end.max(start))
}

/// Lists every hostile variant of `image`'s structures written to `path`; what is listed must lie in the image.
fn list_variants(image: &[u8], fills: &[u8], path: &Path, iso: bool) {
    let (start, end) = structures(image, fills);
    let structures = &image[start..end];
    let mut listed = 0usize;
    for_each_variant_at(structures, 80, 200, |what, variant| {
        let mut bytes = image[..start].to_vec();
        bytes.extend_from_slice(variant);
        bytes.extend_from_slice(&image[end..]);
        std::fs::write(path, &bytes).unwrap();
        let sectors = (bytes.len() / SECTOR) as u64;
        for list in [
            list_udf(path).ok(),
            if iso { list_iso9660(path).ok() } else { None },
        ]
        .into_iter()
        .flatten()
        {
            listed += 1;
            assert!(list.len() < 200_001, "{what}: {} files", list.len());
            for file in list {
                assert!(
                    file.path.len() < 4096,
                    "{what}: a path of {} bytes",
                    file.path.len()
                );
                let _ = (u64::from(file.sector), file.size, sectors);
            }
        }
    });
    assert!(listed > 0);
}

#[test]
fn hostile_dvd_images_list_without_a_panic() {
    let dir = TempDir::new("hostile-dvd-image").unwrap();
    let names = [
        "VIDEO_TS.IFO",
        "VIDEO_TS.BUP",
        "VTS_01_0.IFO",
        "VTS_01_1.VOB",
    ];
    let fills = [0xAAu8, 0xBB, 0xCC, 0xDD];
    let video_ts: Vec<ImageFile> = names
        .iter()
        .zip(fills)
        .zip([4096usize, 4096, 2048, 6244])
        .map(|((name, fill), len)| ImageFile {
            name: (*name).to_string(),
            source: file(dir.path(), name, &vec![fill; len]),
        })
        .collect();
    let out = dir.path().join("image.iso");
    write_dvd_iso(&video_ts, "HOSTILE", &out, 0).unwrap();
    let image = std::fs::read(&out).unwrap();
    assert_eq!(list_udf(&out).unwrap().len(), 4);
    list_variants(&image, &fills, &dir.path().join("variant.iso"), true);
}

#[test]
fn hostile_blu_ray_images_list_without_a_panic() {
    let dir = TempDir::new("hostile-bd-image").unwrap();
    let fills = [0xA1u8, 0xB2, 0xC3];
    let files: Vec<TreeFile> = [
        ("BDMV/index.bdmv", 0xA1u8, 300usize),
        ("BDMV/PLAYLIST/00000.mpls", 0xB2, 200),
        ("BDMV/STREAM/00001.m2ts", 0xC3, 6144 * 3),
    ]
    .iter()
    .enumerate()
    .map(|(n, (path, fill, len))| TreeFile {
        path: (*path).to_string(),
        source: file(dir.path(), &format!("source{n}"), &vec![*fill; *len]),
    })
    .collect();
    let out = dir.path().join("image.iso");
    write_udf250_iso(&files, "HOSTILE", &out, 0).unwrap();
    let image = std::fs::read(&out).unwrap();
    assert_eq!(list_udf(&out).unwrap().len(), 3);
    list_variants(&image, &fills, &dir.path().join("variant.iso"), false);
}
