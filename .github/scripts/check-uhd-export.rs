#[path = "../../candidate/apps/disccraft-cli/src/uhd.rs"]
mod uhd;

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let source = args.next().ok_or_else(|| "missing source".to_owned())?;
    let output = args.next().ok_or_else(|| "missing ISO".to_owned())?;
    let muxer = args.next().ok_or_else(|| "missing tsMuxeR".to_owned())?;
    let hdr = match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("dolby-vision") => uhd::Hdr::DolbyVision,
        Some("hdr10-plus") => uhd::Hdr::Hdr10Plus,
        _ => return Err("specify dolby-vision or hdr10-plus".to_owned()),
    };
    uhd::export(std::path::Path::new(&source), std::path::Path::new(&output), std::path::Path::new(&muxer), hdr)
}
